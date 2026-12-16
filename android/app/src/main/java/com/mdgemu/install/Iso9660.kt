package com.mdgemu.install

import java.io.File
import java.io.OutputStream

/**
 * Leitor do filesystem ISO9660 (o filesystem dos CDs de jogos).
 *
 * Layout: o Primary Volume Descriptor (PVD) está no setor lógico 16. Ele
 * traz o registro do diretório raiz (LBA + tamanho). Cada diretório é uma
 * sequência de registros de 34+ bytes: tamanho do registro, LBA do arquivo,
 * tamanho, flags (0x02 = diretório), tamanho do nome e o nome (8.3
 * maiúsculo, com sufixo de versão ";1" nos arquivos).
 *
 * Validado contra o BIN real do Antz (MODE2/2352): o PVD está no setor 16,
 * volume "ANTZEXTREMERAC", raiz LBA 23, 35 arquivos (SETUP.EXE, DATA1.CAB,
 * DATA2.CAB, ...). Os nomes 8.3 maiúsculos são os do instalador; os nomes
 * reais do jogo vêm do CAB InstallShield ([InstallShieldCab]).
 *
 * Joliet: se houver um Supplementary Volume Descriptor (SVD, setor 17+)
 * com escape `%/@`, `%/C` ou `%/E`, os nomes longos estão nele (UCS-2BE,
 * sem ";1"). [listFilesJoliet] devolve os nomes longos; [listFiles] mantém
 * os 8.3 do PVD (o instalador depende deles). O Antz já é Joliet
 * (volume "Antz Extreme Racing" no SVD).
 *
 * Os setores lógicos têm 2048 bytes; [input] já é o fluxo de dados de
 * usuário (ver [CdImage]).
 */
class Iso9660Reader(private val input: SeekableInput) {

    companion object {
        const val SECTOR_SIZE = 2048
        const val PVD_SECTOR = 16L
    }

    data class IsoFile(
        /** Caminho relativo, com '/' (ex.: "DIRECTX/DSETUP.DLL"). */
        val path: String,
        val size: Long,
        /** LBA (setor lógico) onde os dados começam. */
        val lba: Long,
    )

    private val rootLba: Long
    private val rootSize: Long

    /** Raiz do Joliet (SVD), ou null se o ISO não tem Joliet. */
    private val jolietRoot: Pair<Long, Long>?

    init {
        val pvd = ByteArray(SECTOR_SIZE)
        input.readFully(PVD_SECTOR * SECTOR_SIZE, pvd)
        if (pvd[0].toInt() != 1) error("o setor 16 não é um Primary Volume Descriptor")
        if (String(pvd, 1, 5, Charsets.US_ASCII) != "CD001") {
            error("assinatura ISO9660 (CD001) ausente no setor 16")
        }
        if (pvd[6].toInt() != 1) error("versão do PVD diferente de 1")
        // Registro do diretório raiz: offset 156 dentro do PVD (34 bytes).
        rootLba = Le.u32(pvd, 156 + 2)
        rootSize = Le.u32(pvd, 156 + 10)
        if (rootSize <= 0 || rootSize > input.size()) {
            error("diretório raiz inválido (LBA=$rootLba, tamanho=$rootSize)")
        }
        jolietRoot = findJolietRoot()
    }

    /** `true` se o ISO tem um SVD Joliet (nomes longos disponíveis). */
    val hasJoliet: Boolean get() = jolietRoot != null

    /**
     * Procura o SVD Joliet (tipo 2, escape `%/@`, `%/C` ou `%/E`) entre os
     * setores 17..31, até o terminador (tipo 255). Devolve (LBA, tamanho)
     * do diretório raiz Joliet, ou null.
     */
    private fun findJolietRoot(): Pair<Long, Long>? {
        val sector = ByteArray(SECTOR_SIZE)
        for (s in 17L..31L) {
            if (s * SECTOR_SIZE >= input.size()) break
            input.readFully(s * SECTOR_SIZE, sector)
            if (String(sector, 1, 5, Charsets.US_ASCII) != "CD001") break
            when (sector[0].toInt()) {
                255 -> break // terminador
                2 -> {
                    val esc = sector.copyOfRange(88, 91)
                    val isJoliet = esc.contentEquals(byteArrayOf(0x25, 0x2F, 0x40)) || // %/@
                        esc.contentEquals(byteArrayOf(0x25, 0x2F, 0x43)) || // %/C
                        esc.contentEquals(byteArrayOf(0x25, 0x2F, 0x45)) // %/E
                    if (isJoliet) {
                        val lba = Le.u32(sector, 156 + 2)
                        val size = Le.u32(sector, 156 + 10)
                        if (size > 0 && size <= input.size()) return lba to size
                    }
                }
            }
        }
        return null
    }

    /** Rótulo do volume (ex.: "ANTZEXTREMERAC"), ou "" se vazio. */
    fun volumeLabel(): String {
        val pvd = ByteArray(SECTOR_SIZE)
        input.readFully(PVD_SECTOR * SECTOR_SIZE, pvd)
        return String(pvd, 40, 32, Charsets.US_ASCII).trim()
    }

    /** Lista todos os arquivos (recursivo), ordenados por caminho. */
    fun listFiles(): List<IsoFile> {
        val out = ArrayList<IsoFile>()
        val rootData = readSectors(rootLba, rootSize)
        walkDir(rootData, "", out, joliet = false)
        return out.sortedBy { it.path.lowercase() }
    }

    /**
     * Lista todos os arquivos com os nomes LONGOS do Joliet (UCS-2BE).
     * Sem Joliet, devolve o mesmo que [listFiles]. O conversor usa esta
     * lista para preservar os nomes reais ao gerar um novo ISO.
     */
    fun listFilesJoliet(): List<IsoFile> {
        val joliet = jolietRoot ?: return listFiles()
        val out = ArrayList<IsoFile>()
        val rootData = readSectors(joliet.first, joliet.second)
        walkDir(rootData, "", out, joliet = true)
        return out.sortedBy { it.path.lowercase() }
    }

    /** Rótulo do volume Joliet (nomes longos), ou o do PVD se não houver. */
    fun volumeLabelJoliet(): String {
        val sector = ByteArray(SECTOR_SIZE)
        for (s in 17L..31L) {
            if (s * SECTOR_SIZE >= input.size()) break
            input.readFully(s * SECTOR_SIZE, sector)
            if (String(sector, 1, 5, Charsets.US_ASCII) != "CD001") break
            if (sector[0].toInt() == 2) {
                val esc = sector.copyOfRange(88, 91)
                val isJoliet = esc.contentEquals(byteArrayOf(0x25, 0x2F, 0x40)) ||
                    esc.contentEquals(byteArrayOf(0x25, 0x2F, 0x43)) ||
                    esc.contentEquals(byteArrayOf(0x25, 0x2F, 0x45))
                if (isJoliet) {
                    return decodeUcs2(sector, 40, 32).trim()
                }
            }
            if (sector[0].toInt() == 255) break
        }
        return volumeLabel()
    }

    /** Lê os bytes de [file] (inteiro — só use para arquivos pequenos). */
    fun readBytes(file: IsoFile): ByteArray {
        val out = ByteArray(file.size.toInt())
        input.readFully(file.lba * SECTOR_SIZE, out)
        return out
    }

    /**
     * Procura um arquivo pelo caminho (case-insensitive, sem ";1").
     * [joliet] = true procura na árvore Joliet; false, na do PVD.
     */
    fun findFile(path: String, joliet: Boolean = true): IsoFile? {
        val list = if (joliet) listFilesJoliet() else listFiles()
        val want = path.replace('\\', '/').lowercase()
        return list.firstOrNull { it.path.lowercase() == want }
    }

    /** Soma dos tamanhos de todos os arquivos (para o cálculo de espaço). */
    fun totalFileBytes(): Long = listFiles().sumOf { it.size }

    /**
     * Extrai [file] para [out], com progresso em bytes escritos.
     * [onProgress] recebe os bytes já escritos (0..size); [isCancelled]
     * aborta a extração.
     */
    fun extractFile(
        file: IsoFile,
        out: OutputStream,
        onProgress: (Long) -> Unit = {},
        isCancelled: () -> Boolean = { false },
    ) {
        var remaining = file.size
        var sector = file.lba
        val buf = ByteArray(SECTOR_SIZE)
        var written = 0L
        while (remaining > 0) {
            if (isCancelled()) error("instalação cancelada")
            val want = minOf(remaining, SECTOR_SIZE.toLong()).toInt()
            input.readFully(sector * SECTOR_SIZE, buf, 0, want)
            out.write(buf, 0, want)
            written += want
            remaining -= want
            sector++
            onProgress(written)
        }
    }

    /** Lê [size] bytes a partir do setor [lba] (atravessa setores). */
    private fun readSectors(lba: Long, size: Long): ByteArray {
        val out = ByteArray(size.toInt())
        input.readFully(lba * SECTOR_SIZE, out)
        return out
    }

    /** Caminha um diretório (dados já lidos) e coleta os arquivos. */
    private fun walkDir(data: ByteArray, prefix: String, out: MutableList<IsoFile>, joliet: Boolean) {
        var pos = 0
        while (pos < data.size) {
            val recLen = data[pos].toInt() and 0xFF
            if (recLen == 0) {
                // Fim dos registros neste setor: pula para o próximo.
                pos = ((pos / SECTOR_SIZE) + 1) * SECTOR_SIZE
                continue
            }
            if (pos + recLen > data.size) break
            val lba = Le.u32(data, pos + 2)
            val size = Le.u32(data, pos + 10)
            val flags = data[pos + 25].toInt() and 0xFF
            val nameLen = data[pos + 32].toInt() and 0xFF
            val rawName = data.copyOfRange(pos + 33, pos + 33 + nameLen)
            val isDir = (flags and 0x02) != 0
            if (rawName.size == 1 && (rawName[0] == 0.toByte() || rawName[0] == 1.toByte())) {
                // "." e ".." — ignora.
            } else {
                val name = if (joliet) {
                    // Joliet: UCS-2BE, sem sufixo de versão.
                    decodeUcs2(rawName, 0, rawName.size)
                } else {
                    String(rawName, Charsets.US_ASCII).substringBefore(';')
                }
                val path = if (prefix.isEmpty()) name else "$prefix/$name"
                if (isDir) {
                    walkDir(readSectors(lba, size), path, out, joliet)
                } else {
                    out.add(IsoFile(path, size, lba))
                }
            }
            pos += recLen
        }
    }

    /** Decodifica UCS-2BE ([len] bytes a partir de [off]) para String. */
    private fun decodeUcs2(bytes: ByteArray, off: Int, len: Int): String {
        val chars = CharArray(len / 2)
        for (i in chars.indices) {
            val hi = bytes[off + i * 2].toInt() and 0xFF
            val lo = bytes[off + i * 2 + 1].toInt() and 0xFF
            chars[i] = ((hi shl 8) or lo).toChar()
        }
        return String(chars)
    }
}

/** Abre um `.iso` ou um `.bin`+`.cue` como [Iso9660Reader]. */
object IsoImage {
    fun openIso(isoFile: File): Iso9660Reader =
        Iso9660Reader(CdImage.fromIso(isoFile))

    fun openBinCue(binFile: File, cueFile: File): Iso9660Reader {
        val cue = CueFile.parse(cueFile.readText(Charsets.UTF_8))
        return Iso9660Reader(CdImage.fromCue(binFile, cue))
    }
}
