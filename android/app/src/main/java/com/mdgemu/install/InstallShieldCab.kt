package com.mdgemu.install

import java.io.File
import java.io.OutputStream
import java.security.MessageDigest
import java.util.zip.Inflater

/**
 * Leitor de CAB InstallShield (versão 6 — a do Antz; o layout 6..13 é o
 * mesmo no libunshield).
 *
 * Formato (port do libunshield 1.5.1, validado contra o CAB real do Antz
 * com um protótipo Python que reproduziu a extração do `unshield x` byte a
 * byte — 3228 arquivos, MD5 conferido):
 *
 * - `.hdr`: CommonHeader (20 bytes: "ISc(", versão, ..., offset e tamanho
 *   do descritor) → CabDescriptor (offset da tabela de arquivos, nº de
 *   diretórios e arquivos, offsets dos grupos e componentes) → tabela de
 *   arquivos (offsets) → diretórios (nomes) → descritores de arquivo
 *   (0x57 bytes cada, versão 6) → grupos (nome + first/last) → componentes
 *   (nome + grupos).
 * - `.cab` (volumes): CommonHeader (20) + VolumeHeader v6 (64) + dados.
 *   Cada arquivo tem `data_offset` (absoluto no volume), tamanhos
 *   comprimido/expandido, flags, MD5 e volume. Arquivo comprimido = uma
 *   sequência de chunks: u16 tamanho + dados raw-deflate (inflate sem
 *   cabeçalho zlib). Arquivo pode ser link (LINK_PREV) de outro arquivo.
 * - Caminho de instalação: `grupo/diretório/nome` (o grupo vira o diretório
 *   de nível superior, com espaços e `< > [ ]` virando `_` e `\` virando
 *   `/`, igual ao CLI do unshield). Exceção: o grupo padrão do InstallShield
 *   para os arquivos principais ("Program Executable Files") vai para a
 *   RAIZ da instalação — é o que o instalador faz (o exe vira `C:\` no
 *   guest) e o que a reconstrução do antz-game fez.
 * - Só os componentes `<Data>` são o jogo; `<Support>`/`<Engine>` são
 *   arquivos do instalador (iKernel, string tables, DirectX) e não são
 *   extraídos por padrão (ver [isGameFile]).
 *
 * Limitações: só versão major 6..13 (layout 0x57); versão 5 ou anterior
 * falha com mensagem clara. Arquivos SPLIT (que atravessam volumes) são
 * suportados via o cabeçalho do volume, como no libunshield.
 */
class InstallShieldCab(
    hdrFile: File,
    /** Volumes por índice (1-based): 1 -> data1.cab, 2 -> data2.cab, ... */
    private val volumes: Map<Int, File>,
) {
    companion object {
        const val FLAG_SPLIT = 1
        const val FLAG_OBFUSCATED = 2
        const val FLAG_COMPRESSED = 4
        const val FLAG_INVALID = 8
        const val LINK_PREV = 1
        const val LINK_NEXT = 2

        private const val MAX_FILE_GROUP_COUNT = 71
        private const val MAX_COMPONENT_COUNT = 71
        private const val FILE_DESCRIPTOR_SIZE_V6 = 0x57
        private const val COMMON_HEADER_SIZE = 20
        private const val VOLUME_HEADER_SIZE_V6 = 64
        private const val BUFFER_SIZE = 64 * 1024

        /** Nome normalizado do grupo principal (vai para a raiz). */
        const val MAIN_GROUP_NORMALIZED = "programexecutablefiles"
    }

    /** Um arquivo dentro do CAB. */
    data class Entry(
        val index: Int,
        val name: String,
        /** Diretório (tabela de diretórios), com '/' (ex.: "Audio/sfx/pc"). */
        val directory: String,
        /** Nome do grupo de arquivos (ex.: "Audio"). */
        val group: String,
        /** Nome do componente (ex.: "<Data>\\Audio"), ou null. */
        val component: String?,
        val expandedSize: Long,
        val compressedSize: Long,
        val flags: Int,
        val dataOffset: Long,
        val md5: ByteArray,
        val linkPrevious: Int,
        val linkNext: Int,
        val linkFlags: Int,
        val volume: Int,
    ) {
        val isCompressed: Boolean get() = flags and FLAG_COMPRESSED != 0
        val isSplit: Boolean get() = flags and FLAG_SPLIT != 0
        val isObfuscated: Boolean get() = flags and FLAG_OBFUSCATED != 0
        val isValid: Boolean get() = flags and FLAG_INVALID == 0 && dataOffset != 0L

        /** Caminho de instalação relativo à raiz do jogo. */
        val installPath: String
            get() {
                val parts = ArrayList<String>()
                if (normalizeGroup(group) != MAIN_GROUP_NORMALIZED) {
                    parts.add(sanitizeGroup(group))
                }
                if (directory.isNotEmpty()) parts.add(directory)
                parts.add(name)
                return parts.joinToString("/")
            }

        /** Arquivo do jogo (componente `<Data>`); suporte/instalador fica fora. */
        val isGameFile: Boolean get() = component?.startsWith("<Data>") == true

        override fun equals(other: Any?): Boolean {
            if (this === other) return true
            if (other !is Entry) return false
            return index == other.index && installPath == other.installPath
        }

        override fun hashCode(): Int = 31 * index + installPath.hashCode()
    }

    val majorVersion: Int
    val entries: List<Entry>
    private val hdrBytes: ByteArray

    init {
        hdrBytes = hdrFile.readBytes()
        if (hdrBytes.size < COMMON_HEADER_SIZE) error("o .hdr é curto demais")
        if (String(hdrBytes, 0, 4, Charsets.US_ASCII) != "ISc(") {
            error("assinatura InstallShield (ISc() ausente no .hdr")
        }
        val version = Le.u32(hdrBytes, 4).toInt()
        majorVersion = when {
            version ushr 24 == 1 -> (version shr 12) and 0xF
            version ushr 24 == 2 || version ushr 24 == 4 -> {
                val v = version and 0xFFFF
                if (v != 0) v / 100 else 0
            }
            else -> error("versão do CAB não reconhecida: 0x${version.toString(16)}")
        }
        if (majorVersion < 6 || majorVersion > 13) {
            error("versão major do CAB não suportada: $majorVersion (só 6..13)")
        }
        entries = parseHeader()
    }

    /** Soma dos tamanhos expandidos dos arquivos do jogo (para espaço/progresso). */
    fun gameTotalBytes(): Long = entries.filter { it.isGameFile }.sumOf { it.expandedSize }

    /** Todos os arquivos válidos do jogo, ordenados pelo caminho de instalação. */
    fun gameEntries(): List<Entry> =
        entries.filter { it.isValid && it.isGameFile }.sortedBy { it.installPath.lowercase() }

    // ---- Parse do .hdr ----

    private fun cstr(off: Int): String {
        var end = off
        while (end < hdrBytes.size && hdrBytes[end] != 0.toByte()) end++
        return String(hdrBytes, off, end - off, Charsets.UTF_8)
    }

    private fun parseHeader(): List<Entry> {
        val cabDescOff = Le.u32(hdrBytes, 12).toInt()
        // CabDescriptor: +0x0c, file_table_offset, +4, size, size2, dir_count,
        // +8, file_count, file_table_offset2. (offset 0x30 do descritor.)
        var p = cabDescOff + 0x0C
        val fileTableOff = Le.u32(hdrBytes, p).toInt(); p += 4
        p += 4
        val fileTableSize = Le.u32(hdrBytes, p).toInt(); p += 4
        val fileTableSize2 = Le.u32(hdrBytes, p).toInt(); p += 4
        val dirCount = Le.u32(hdrBytes, p).toInt(); p += 4
        p += 8
        val fileCount = Le.u32(hdrBytes, p).toInt(); p += 4
        val fileTableOff2 = Le.u32(hdrBytes, p).toInt(); p += 4
        if (fileTableSize != fileTableSize2) {
            throw IllegalStateException("tamanhos da tabela de arquivos divergem")
        }
        // +0x0e, 71 offsets de grupos, 71 offsets de componentes.
        p += 0x0E
        val groupOffsets = IntArray(MAX_FILE_GROUP_COUNT) { Le.u32(hdrBytes, p + 4 * it).toInt() }
        p += 4 * MAX_FILE_GROUP_COUNT
        val componentOffsets = IntArray(MAX_COMPONENT_COUNT) { Le.u32(hdrBytes, p + 4 * it).toInt() }

        // Tabela de arquivos: (dirCount + fileCount) offsets u32.
        val ftBase = cabDescOff + fileTableOff
        val table = IntArray(dirCount + fileCount) { Le.u32(hdrBytes, ftBase + 4 * it).toInt() }
        val directories = (0 until dirCount).map { cstr(ftBase + table[it]).replace('\\', '/') }

        // Grupos: listas encadeadas (name_offset, descriptor_offset, next_offset).
        val groups = ArrayList<Triple<String, Int, Int>>() // (nome, first, last)
        for (base in groupOffsets) {
            if (base == 0) continue
            var next = base
            while (next != 0) {
                val q = cabDescOff + next
                val nameOff = Le.u32(hdrBytes, q).toInt()
                val descOff = Le.u32(hdrBytes, q + 4).toInt()
                next = Le.u32(hdrBytes, q + 8).toInt()
                val groupName = cstr(cabDescOff + nameOff)
                val dq = cabDescOff + descOff
                val first = Le.i32(hdrBytes, dq + 4 + 0x12)
                val last = Le.i32(hdrBytes, dq + 4 + 0x12 + 4)
                groups.add(Triple(groupName, first, last))
            }
        }
        fun groupOf(index: Int): String {
            for ((name, first, last) in groups) {
                if (index in first..last) return name
            }
            return ""
        }

        // Componentes: listas encadeadas; cada um tem uma tabela de nomes de grupos.
        val groupToComponent = HashMap<String, String>()
        for (base in componentOffsets) {
            if (base == 0) continue
            var next = base
            while (next != 0) {
                val q = cabDescOff + next
                val nameOff = Le.u32(hdrBytes, q).toInt()
                val descOff = Le.u32(hdrBytes, q + 4).toInt()
                next = Le.u32(hdrBytes, q + 8).toInt()
                val compName = cstr(cabDescOff + nameOff)
                val dq = cabDescOff + descOff
                val groupCount = Le.u16(hdrBytes, dq + 4 + 0x6B)
                val groupTableOff = Le.u32(hdrBytes, dq + 4 + 0x6B + 2).toInt()
                val gp = cabDescOff + groupTableOff
                for (i in 0 until groupCount) {
                    val gname = cstr(cabDescOff + Le.u32(hdrBytes, gp + 4 * i).toInt())
                    groupToComponent[gname] = compName
                }
            }
        }

        // Descritores de arquivo (v6, 0x57 bytes cada).
        val fdBase = ftBase + fileTableOff2
        val out = ArrayList<Entry>(fileCount)
        for (i in 0 until fileCount) {
            var q = fdBase + i * FILE_DESCRIPTOR_SIZE_V6
            val flags = Le.u16(hdrBytes, q); q += 2
            val expanded = Le.u64(hdrBytes, q); q += 8
            val compressed = Le.u64(hdrBytes, q); q += 8
            val dataOff = Le.u64(hdrBytes, q); q += 8
            val md5 = hdrBytes.copyOfRange(q, q + 16); q += 16
            q += 16
            val nameOff = Le.u32(hdrBytes, q).toInt(); q += 4
            val dirIdx = Le.u16(hdrBytes, q); q += 2
            q += 12
            val linkPrev = Le.u32(hdrBytes, q).toInt(); q += 4
            val linkNext = Le.u32(hdrBytes, q).toInt(); q += 4
            val linkFlags = hdrBytes[q].toInt() and 0xFF; q += 1
            val volume = Le.u16(hdrBytes, q); q += 2
            val name = cstr(ftBase + nameOff)
            val dir = if (dirIdx < directories.size) directories[dirIdx] else ""
            val group = groupOf(i)
            out.add(
                Entry(
                    index = i,
                    name = name,
                    directory = dir,
                    group = group,
                    component = groupToComponent[group],
                    expandedSize = expanded,
                    compressedSize = compressed,
                    flags = flags,
                    dataOffset = dataOff,
                    md5 = md5,
                    linkPrevious = linkPrev,
                    linkNext = linkNext,
                    linkFlags = linkFlags,
                    volume = volume,
                ),
            )
        }
        return out
    }

    // ---- Extração ----

    /**
     * Extrai [entry] para [out]. [onProgress] recebe os bytes já escritos.
     * Verifica o tamanho expandido e o MD5 (v6+), como o libunshield.
     */
    fun extract(
        entry: Entry,
        out: OutputStream,
        onProgress: (Long) -> Unit = {},
        isCancelled: () -> Boolean = { false },
    ) {
        // Link: extrai o arquivo apontado (cadeia iterativa, com ciclo).
        var target = entry
        val seen = HashSet<Int>()
        while (target.linkFlags and LINK_PREV != 0) {
            if (!seen.add(target.index)) error("ciclo de link no arquivo ${target.index}")
            target = entries[target.linkPrevious]
        }
        val reader = CabReader(target)
        try {
            val md5 = MessageDigest.getInstance("MD5")
            var written = 0L
            if (target.isCompressed) {
                var bytesLeft = target.compressedSize
                val inBuf = ByteArray(BUFFER_SIZE + 1)
                val outBuf = ByteArray(BUFFER_SIZE)
                while (bytesLeft > 0) {
                    if (isCancelled()) error("instalação cancelada")
                    val lenBytes = ByteArray(2)
                    reader.read(lenBytes, 0, 2)
                    bytesLeft -= 2
                    val chunkLen = Le.u16(lenBytes, 0)
                    if (chunkLen == 0) error("chunk vazio no arquivo ${target.name}")
                    if (chunkLen.toLong() > bytesLeft) {
                        error("chunk maior que o resto do arquivo ${target.name}")
                    }
                    reader.read(inBuf, 0, chunkLen)
                    bytesLeft -= chunkLen
                    written += inflateChunk(inBuf, chunkLen, outBuf, out, md5, isCancelled)
                    onProgress(written)
                }
                if (bytesLeft != 0L) error("bytes sobrando no arquivo ${target.name}")
            } else {
                var remaining = target.expandedSize
                val buf = ByteArray(BUFFER_SIZE)
                while (remaining > 0) {
                    if (isCancelled()) error("instalação cancelada")
                    val want = minOf(remaining, BUFFER_SIZE.toLong()).toInt()
                    reader.read(buf, 0, want)
                    out.write(buf, 0, want)
                    md5.update(buf, 0, want)
                    written += want
                    remaining -= want
                    onProgress(written)
                }
            }
            if (written != target.expandedSize) {
                error("tamanho expandido divergente em ${target.name}: $written != ${target.expandedSize}")
            }
            if (!md5.digest().contentEquals(target.md5)) {
                error("MD5 divergente em ${target.name}")
            }
        } finally {
            reader.close()
        }
    }

    /** Infla um chunk raw-deflate para [out] (streaming); devolve os bytes escritos. */
    private fun inflateChunk(
        chunk: ByteArray,
        chunkLen: Int,
        outBuf: ByteArray,
        out: OutputStream,
        md5: MessageDigest,
        isCancelled: () -> Boolean,
    ): Long {
        val inflater = Inflater(true) // raw deflate, sem cabeçalho zlib
        var written = 0L
        try {
            inflater.setInput(chunk, 0, chunkLen)
            while (!inflater.finished()) {
                if (isCancelled()) error("instalação cancelada")
                val n = inflater.inflate(outBuf)
                if (n > 0) {
                    out.write(outBuf, 0, n)
                    md5.update(outBuf, 0, n)
                    written += n
                } else if (inflater.needsInput()) {
                    break
                } else if (n == 0 && inflater.needsDictionary()) {
                    error("deflate pede dicionário (não suportado)")
                }
            }
            if (!inflater.finished()) error("stream deflate incompleto")
        } finally {
            inflater.end()
        }
        return written
    }

    /**
     * Leitor de bytes brutos de um arquivo do CAB, atravessando volumes.
     * Para arquivos SPLIT, usa o cabeçalho do volume (first/last file) como
     * o libunshield; para os demais, lê a partir de `data_offset`.
     */
    private inner class CabReader(private val entry: Entry) {
        private var volume: Int = entry.volume
        private var volumeFile: RandomAccessFileInput? = null
        private var volumeBytesLeft: Long
        private var position: Long = 0
        private var obfuscationSeed = 0L

        init {
            volumeBytesLeft = openVolume(volume)
        }

        private fun openVolume(vol: Int): Long {
            volumeFile?.close()
            val file = volumes[vol] ?: error("volume $vol do CAB não encontrado")
            val input = RandomAccessFileInput(file)
            volumeFile = input
            // CommonHeader (20) + VolumeHeader v6 (64).
            val header = ByteArray(COMMON_HEADER_SIZE + VOLUME_HEADER_SIZE_V6)
            input.readFully(0, header)
            if (String(header, 0, 4, Charsets.US_ASCII) != "ISc(") {
                error("assinatura InstallShield ausente no volume $vol")
            }
            val vh = COMMON_HEADER_SIZE // início do VolumeHeader
            val volDataOff = Le.u32(header, vh).toLong()
            val firstIdx = Le.u32(header, vh + 8).toInt()
            val lastIdx = Le.u32(header, vh + 12).toInt()
            val firstOff = Le.u32(header, vh + 16).toLong()
            val firstExp = Le.u32(header, vh + 24).toLong()
            val firstComp = Le.u32(header, vh + 32).toLong()
            val lastOff = Le.u32(header, vh + 40).toLong()
            val lastExp = Le.u32(header, vh + 48).toLong()
            val lastComp = Le.u32(header, vh + 56).toLong()

            val (dataOff, bytesLeft) = if (entry.isSplit) {
                if (entry.index == lastIdx && lastOff != 0x7FFFFFFFL) {
                    lastOff to if (entry.isCompressed) lastComp else lastExp
                } else if (entry.index == firstIdx) {
                    firstOff to if (entry.isCompressed) firstComp else firstExp
                } else {
                    error("arquivo ${entry.name} dividido no meio do volume $vol (split não suportado)")
                }
            } else if (vol == entry.volume) {
                entry.dataOffset to
                    if (entry.isCompressed) entry.compressedSize else entry.expandedSize
            } else {
                // Arquivo que atravessa volumes sem a flag SPLIT (não deveria
                // acontecer): o resto está no início dos dados deste volume.
                volDataOff to Long.MAX_VALUE
            }
            position = dataOff
            volume = vol
            return bytesLeft
        }

        fun read(buf: ByteArray, off: Int, len: Int) {
            var pos = off
            var remaining = len
            while (remaining > 0) {
                if (volumeBytesLeft <= 0) {
                    // Próximo volume.
                    volumeBytesLeft = openVolume(volume + 1)
                    if (volumeBytesLeft <= 0) error("dados insuficientes no CAB")
                    continue
                }
                val want = minOf(remaining.toLong(), volumeBytesLeft).toInt()
                val input = volumeFile ?: error("volume fechado")
                val got = input.readAt(position, buf, pos, want)
                if (got <= 0) error("fim inesperado do volume $volume")
                if (entry.isObfuscated) {
                    obfuscationSeed = deobfuscate(buf, pos, got, obfuscationSeed)
                }
                position += got
                volumeBytesLeft -= got
                pos += got
                remaining -= got
            }
        }

        fun close() {
            volumeFile?.close()
            volumeFile = null
        }
    }

    companion object {
        /** Normaliza o nome do grupo para comparar (minúsculo, só alfanumérico). */
        fun normalizeGroup(name: String): String =
            name.filter { it.isLetterOrDigit() }.lowercase()

        /** Sanitiza o nome do grupo para caminho (igual ao CLI do unshield). */
        fun sanitizeGroup(name: String): String {
            val out = StringBuilder(name.length)
            for (ch in name) {
                when (ch) {
                    ' ', '<', '>', '[', ']' -> out.append('_')
                    '\\' -> out.append('/')
                    else -> out.append(ch)
                }
            }
            return out.toString()
        }

        /**
         * Deobfuscation InstallShield (libunshield): ror8(b ^ 0xd5, 2) - seed%0x47,
         * com o seed incrementando por byte. Devolve o seed atualizado.
         */
        fun deobfuscate(buf: ByteArray, off: Int, len: Int, seedStart: Long = 0L): Long {
            var seed = seedStart
            for (i in off until off + len) {
                val b = buf[i].toInt() and 0xFF
                val x = b xor 0xD5
                val r = ((x ushr 2) or ((x shl 6) and 0xFF)) and 0xFF
                buf[i] = ((r - (seed % 0x47).toInt()) and 0xFF).toByte()
                seed++
            }
            return seed
        }
    }
}
