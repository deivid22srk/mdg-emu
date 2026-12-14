package com.mdgemu

/**
 * Extrai nome e ícone de um executável Windows (PE32/PE32+) a partir dos
 * recursos embutidos — sem depender do nome do arquivo nem de imagens soltas
 * na pasta do jogo.
 *
 * Fontes, em ordem de preferência:
 *  - nome: `RT_VERSION` → `FileDescription`, `ProductName`, `InternalName`;
 *  - ícone: `RT_GROUP_ICON`/`RT_ICON` — o maior (maior área, depois maior
 *    profundidade de cor); imagens DIB são decodificadas para ARGB e imagens
 *    PNG (ícones Vista+) passam intactas.
 *
 * Tudo aqui é Kotlin puro (sem APIs Android) para poder ser testado na JVM.
 * Nenhuma função lança: entrada malformada devolve metadados vazios.
 */
object PeMetadata {

    /** Ícone extraído: pixels ARGB decodificados ou bytes PNG prontos. */
    sealed interface PeIconImage {
        data class Argb(val width: Int, val height: Int, val argb: IntArray) : PeIconImage {
            override fun equals(other: Any?): Boolean {
                if (this === other) return true
                if (other !is Argb) return false
                return width == other.width && height == other.height &&
                    argb.contentEquals(other.argb)
            }

            override fun hashCode(): Int {
                var result = width
                result = 31 * result + height
                result = 31 * result + argb.contentHashCode()
                return result
            }
        }

        data class Png(val bytes: ByteArray) : PeIconImage {
            override fun equals(other: Any?): Boolean {
                if (this === other) return true
                if (other !is Png) return false
                return bytes.contentEquals(other.bytes)
            }

            override fun hashCode(): Int = bytes.contentHashCode()
        }
    }

    data class Metadata(val displayName: String?, val icon: PeIconImage?)

    /** Pastas que não dizem nada sobre o jogo ("Game", "Data", "Game Files"...). */
    private val GENERIC_FOLDERS = setOf(
        "game", "games", "bin", "binaries", "data", "files", "game files",
        "gamefiles", "program files", "program files (x86)", "system",
        "system32", "windows", "content", "install", "installer", "setup",
        "build", "release", "debug", "x86", "x64", "win32", "win64",
        "common", "common files", "documents", "downloads", "temp", "tmp",
        "assets", "resources", "drive_c", "c",
    )

    private const val RT_ICON = 3
    private const val RT_GROUP_ICON = 14
    private const val RT_VERSION = 16

    private val PNG_SIGNATURE = byteArrayOf(
        0x89.toByte(), 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A,
    )

    /** Extrai nome e ícone dos recursos do PE. Nunca lança. */
    fun extract(bytes: ByteArray): Metadata {
        return try {
            extractOrNull(bytes) ?: Metadata(null, null)
        } catch (_: Exception) {
            Metadata(null, null)
        }
    }

    private fun extractOrNull(bytes: ByteArray): Metadata? {
        val resources = collectResources(bytes) ?: return null
        val versionStrings = resources.firstOrNull { it.type == RT_VERSION }
            ?.let { parseVersionStrings(it.data) }.orEmpty()
        val displayName = listOf("FileDescription", "ProductName", "InternalName")
            .firstNotNullOfOrNull { key -> cleanVersionName(versionStrings[key]) }
        val icon = bestIcon(resources)
        return Metadata(displayName, icon)
    }

    /**
     * Nome de exibição do jogo.
     *
     * 1. nome da versão do PE (quando existe);
     * 2. a pasta significativa mais próxima do `.exe`, ignorando pastas
     *    genéricas ("Game", "Game Files", "Data"...) até o nome da pasta raiz
     *    escolhida pelo usuário;
     * 3. o nome do arquivo já "embelezado" pelo scanner.
     */
    fun resolveDisplayName(
        versionName: String?,
        folderSegments: List<String>,
        treeRootName: String?,
        fileFallback: String,
    ): String {
        cleanVersionName(versionName)?.takeIf { it.isNotBlank() }?.let { return it }
        val candidates = folderSegments.asReversed() + listOfNotNull(treeRootName)
        for (segment in candidates) {
            if (isMeaningfulFolder(segment)) return prettyFolderName(segment)
        }
        return fileFallback
    }

    private fun cleanVersionName(raw: String?): String? {
        var name = raw?.trim() ?: return null
        if (name.endsWith(".exe", ignoreCase = true)) {
            name = name.dropLast(4).trim()
        }
        return name.takeIf { it.isNotBlank() }
    }

    private fun isMeaningfulFolder(segment: String): Boolean {
        val normalized = segment.trim().lowercase()
        if (normalized.length < 2) return false
        if (normalized.startsWith(".")) return false
        if (normalized.all { it.isDigit() }) return false
        if (normalized in GENERIC_FOLDERS) return false
        return normalized.any { it.isLetter() }
    }

    private fun prettyFolderName(segment: String): String {
        return segment.trim()
            .replace('_', ' ')
            .replace('-', ' ')
            .split(Regex("\\s+"))
            .filter { it.isNotBlank() }
            .joinToString(" ") { word ->
                word.replaceFirstChar { it.uppercaseChar() }
            }
    }

    // ------------------------------------------------------------------
    // Leitura do PE e do diretório de recursos.
    // ------------------------------------------------------------------

    private data class Resource(val type: Int, val id: Int, val data: ByteArray)

    private fun collectResources(bytes: ByteArray): List<Resource>? {
        val rsrcOff = resourceSectionOffset(bytes) ?: return null
        val out = ArrayList<Resource>()
        walkResourceDir(bytes, rsrcOff, rsrcOff, 0, emptyList(), out)
        return out
    }

    /**
     * Offset do início da seção de recursos (`.rsrc`), ou `null` se o arquivo
     * não for um PE válido ou não tiver recursos.
     */
    private fun resourceSectionOffset(bytes: ByteArray): Int? {
        if (bytes.size < 64) return null
        if (bytes[0] != 'M'.code.toByte() || bytes[1] != 'Z'.code.toByte()) return null
        val pe = u32(bytes, 0x3C).toInt()
        if (pe < 0 || pe + 24 > bytes.size) return null
        if (!(bytes[pe] == 'P'.code.toByte() && bytes[pe + 1] == 'E'.code.toByte() &&
                bytes[pe + 2] == 0.toByte() && bytes[pe + 3] == 0.toByte())
        ) return null
        val coff = pe + 4
        val numSections = u16(bytes, coff + 2)
        val optSize = u16(bytes, coff + 16)
        val opt = coff + 20
        if (opt + optSize > bytes.size || numSections <= 0 || numSections > 96) return null
        val magic = u16(bytes, opt)
        // Diretório de dados nº 2 (recursos): PE32 em opt+96, PE32+ em opt+112.
        val dataDirOff = when (magic) {
            0x10B -> opt + 96
            0x20B -> opt + 112
            else -> return null
        }
        val numDirs = u32(bytes, dataDirOff - 4).toInt()
        if (numDirs < 3 || dataDirOff + 24 > bytes.size) return null
        val rsrcRva = u32(bytes, dataDirOff + 16)
        val rsrcSize = u32(bytes, dataDirOff + 20)
        if (rsrcRva == 0L || rsrcSize == 0L) return null
        val sectionTable = opt + optSize
        for (i in 0 until numSections) {
            val entry = sectionTable + i * 40
            if (entry + 40 > bytes.size) return null
            val vsize = u32(bytes, entry + 8)
            val vaddr = u32(bytes, entry + 12)
            val rawSize = u32(bytes, entry + 16)
            val rawPtr = u32(bytes, entry + 20)
            val span = maxOf(vsize, rawSize)
            if (rsrcRva in vaddr until vaddr + span) {
                val off = rawPtr + (rsrcRva - vaddr)
                if (off < 0 || off + rsrcSize > bytes.size.toLong()) return null
                return off.toInt()
            }
        }
        return null
    }

    /**
     * Percorre o diretório de recursos: raiz (tipo) → id → idioma → entrada
     * de dados. Coleta as folhas em [out]. Limitado a 3 níveis e 1024
     * entradas por diretório para não travar com arquivos malformados.
     */
    private fun walkResourceDir(
        bytes: ByteArray,
        rsrcOff: Int,
        dirOff: Int,
        depth: Int,
        path: List<Int>,
        out: MutableList<Resource>,
    ) {
        if (depth > 3) return
        if (dirOff < rsrcOff || dirOff + 16 > bytes.size) return
        val named = u16(bytes, dirOff + 12)
        val ids = u16(bytes, dirOff + 14)
        val total = named + ids
        if (total > 1024) return
        for (i in 0 until total) {
            val entryOff = dirOff + 16 + i * 8
            if (entryOff + 8 > bytes.size) return
            val name = u32(bytes, entryOff).toInt() and 0x7FFFFFFF
            val target = u32(bytes, entryOff + 4)
            val isDir = target and 0x80000000L != 0L
            val targetOff = rsrcOff + (target and 0x7FFFFFFFL).toInt()
            if (isDir) {
                walkResourceDir(bytes, rsrcOff, targetOff, depth + 1, path + name, out)
            } else if (path.size >= 2) {
                // Folha: entrada de dados (RVA, tamanho, codepage, reservado).
                // path = [tipo, id, idioma] no layout padrão (4 níveis). PEs
                // reais como o Game.exe colapsam o nível de idioma: a entrada
                // do diretório de id aponta direto para a entrada de dados
                // (o idioma é o nome da entrada) — path = [tipo, id]. O
                // primeiro idioma vence.
                if (targetOff + 16 > bytes.size) continue
                val dataRva = u32(bytes, targetOff)
                val dataSize = u32(bytes, targetOff + 4)
                val dataOff = rvaToFileOffset(bytes, dataRva) ?: continue
                if (dataSize < 0 || dataSize > (bytes.size - dataOff).toLong()) continue
                val data = bytes.copyOfRange(dataOff, dataOff + dataSize.toInt())
                out.add(Resource(type = path[0], id = path[1], data = data))
            }
        }
    }

    private fun rvaToFileOffset(bytes: ByteArray, rva: Long): Int? {
        if (bytes.size < 64) return null
        val pe = u32(bytes, 0x3C).toInt()
        val coff = pe + 4
        val numSections = u16(bytes, coff + 2)
        val optSize = u16(bytes, coff + 16)
        val sectionTable = coff + 20 + optSize
        for (i in 0 until numSections) {
            val entry = sectionTable + i * 40
            if (entry + 40 > bytes.size) return null
            val vsize = u32(bytes, entry + 8)
            val vaddr = u32(bytes, entry + 12)
            val rawSize = u32(bytes, entry + 16)
            val rawPtr = u32(bytes, entry + 20)
            val span = maxOf(vsize, rawSize)
            if (rva in vaddr until vaddr + span) {
                val off = rawPtr + (rva - vaddr)
                if (off < 0 || off > bytes.size.toLong()) return null
                return off.toInt()
            }
        }
        return null
    }

    // ------------------------------------------------------------------
    // RT_VERSION (VS_VERSIONINFO).
    // ------------------------------------------------------------------

    private class VersionNode(
        val key: String,
        val value: ByteArray,
        val childrenOff: Int,
        val end: Int,
    )

    private fun parseVersionStrings(blob: ByteArray): Map<String, String> {
        val out = LinkedHashMap<String, String>()
        val root = readVersionNode(blob, 0) ?: return out
        if (root.key != "VS_VERSION_INFO") return out
        for (child in versionChildren(blob, root.childrenOff, root.end)) {
            if (child.key != "StringFileInfo") continue
            for (table in versionChildren(blob, child.childrenOff, child.end)) {
                for (entry in versionChildren(blob, table.childrenOff, table.end)) {
                    val text = entry.value
                        .toString(Charsets.UTF_16LE)
                        .trimEnd('\u0000')
                    // A primeira tabela (primeiro idioma) vence.
                    out.putIfAbsent(entry.key, text)
                }
            }
        }
        return out
    }

    private fun versionChildren(
        blob: ByteArray,
        base: Int,
        end: Int,
    ): List<VersionNode> {
        val out = ArrayList<VersionNode>()
        var off = base
        while (off + 6 <= end) {
            val node = readVersionNode(blob, off) ?: break
            out.add(node)
            val next = align4(node.end)
            if (next <= off) break
            off = next
        }
        return out
    }

    private fun readVersionNode(blob: ByteArray, off: Int): VersionNode? {
        if (off < 0 || off + 6 > blob.size) return null
        val length = u16(blob, off)
        if (length < 6 || off + length > blob.size) return null
        val valueLen = u16(blob, off + 2)
        val type = u16(blob, off + 4)
        // Chave UTF-16LE terminada em NUL.
        var keyEnd = off + 6
        while (keyEnd + 1 < blob.size && u16(blob, keyEnd) != 0) keyEnd += 2
        if (keyEnd + 1 >= blob.size) return null
        val keyChars = (keyEnd - (off + 6)) / 2
        val key = blob.copyOfRange(off + 6, keyEnd).toString(Charsets.UTF_16LE)
        val valueOff = align4(off + 6 + (keyChars + 1) * 2)
        val valueBytes = if (type == 1) valueLen * 2 else valueLen
        if (valueOff < 0 || valueOff + valueBytes > off + length) return null
        val value = blob.copyOfRange(valueOff, valueOff + valueBytes)
        return VersionNode(key, value, align4(valueOff + valueBytes), off + length)
    }

    // ------------------------------------------------------------------
    // RT_GROUP_ICON / RT_ICON.
    // ------------------------------------------------------------------

    private fun bestIcon(resources: List<Resource>): PeIconImage? {
        val groups = resources.filter { it.type == RT_GROUP_ICON }
        val iconsById = resources
            .filter { it.type == RT_ICON }
            .associateBy { it.id }
        for (group in groups) {
            val data = group.data
            if (data.size < 6) continue
            val count = u16(data, 4)
            if (count <= 0 || count > 256) continue
            if (data.size < 6 + count * 14) continue
            var best: GroupIconEntry? = null
            for (i in 0 until count) {
                val off = 6 + i * 14
                val entry = GroupIconEntry(
                    width = data[off].toInt() and 0xFF,
                    height = data[off + 1].toInt() and 0xFF,
                    bitCount = u16(data, off + 6),
                    iconId = u16(data, off + 12),
                )
                if (best == null || entry.score > best.score) best = entry
            }
            val chosen = best ?: continue
            val image = iconsById[chosen.iconId]?.data ?: continue
            if (image.size >= PNG_SIGNATURE.size &&
                image.copyOfRange(0, PNG_SIGNATURE.size)
                    .contentEquals(PNG_SIGNATURE)
            ) {
                return PeIconImage.Png(image)
            }
            decodeDibIcon(image)?.let { return it }
        }
        return null
    }

    private data class GroupIconEntry(
        val width: Int,
        val height: Int,
        val bitCount: Int,
        val iconId: Int,
    ) {
        /**
         * Maior área primeiro, depois maior profundidade de cor: o ícone de
         * 256x256 (Vista+, geralmente PNG) vence o de 48x48, que vence o de
         * 32x32 — mesmo que o menor tenha mais bits por pixel. Antes a
         * profundidade dominava e um 16x16 32bpp vencia um 48x48 8bpp, o que
         * deixava o ícone borrado ao ampliar no card da biblioteca.
         */
        val score: Long
            get() {
                val w = if (width == 0) 256 else width
                val h = if (height == 0) 256 else height
                return ((w * h).toLong() shl 32) + bitCount
            }
    }

    /**
     * Decodifica uma imagem de ícone DIB (BITMAPINFOHEADER + XOR + máscara AND)
     * para pixels ARGB. Suporta 1/4/8bpp (paleta) e 24/32bpp. Retorna `null`
     * se o formato não for suportado.
     */
    internal fun decodeDibIcon(img: ByteArray): PeIconImage.Argb? {
        if (img.size < 40) return null
        val headerSize = u32(img, 0).toInt()
        if (headerSize < 40) return null
        val width = u32(img, 4).toInt()
        val height2 = s32(img, 8)
        val bitCount = u16(img, 14)
        val compression = u32(img, 16)
        if (compression != 0L) return null
        if (width <= 0 || width > 512) return null
        val topDown = height2 < 0
        // Em ícones, biHeight é o dobro da altura da imagem (bitmap XOR +
        // máscara AND); sem dividir por 2 o decoder lê linhas além dos
        // dados e devolve null (ou pixels errados).
        val height = if (topDown) (-height2) / 2 else height2 / 2
        if (height <= 0 || height > 512) return null
        if (bitCount != 1 && bitCount != 4 && bitCount != 8 &&
            bitCount != 24 && bitCount != 32
        ) return null

        val colorsUsed = u32(img, 32).toInt()
        val paletteCount = when {
            colorsUsed > 0 -> {
                // Uma paleta real tem no máximo 256 entradas.
                if (colorsUsed > 256) return null
                colorsUsed
            }
            bitCount <= 8 -> 1 shl bitCount
            else -> 0
        }
        val paletteOff = 40
        if (paletteOff + paletteCount * 4 > img.size) return null
        val rowBytes = ((width * bitCount + 31) / 32) * 4
        val xorOff = paletteOff + paletteCount * 4
        if (xorOff + rowBytes * height > img.size) return null
        val andRowBytes = ((width + 31) / 32) * 4
        val andOff = xorOff + rowBytes * height
        val hasAndMask = andOff + andRowBytes * height <= img.size

        val argb = IntArray(width * height)
        var alphaAllZero = bitCount == 32
        for (y in 0 until height) {
            val srcY = if (topDown) y else height - 1 - y
            for (x in 0 until width) {
                val pixel = when (bitCount) {
                    32 -> {
                        val o = srcY * rowBytes + x * 4
                        val b = img[xorOff + o].toInt() and 0xFF
                        val g = img[xorOff + o + 1].toInt() and 0xFF
                        val r = img[xorOff + o + 2].toInt() and 0xFF
                        val a = img[xorOff + o + 3].toInt() and 0xFF
                        if (a != 0) alphaAllZero = false
                        (a shl 24) or (r shl 16) or (g shl 8) or b
                    }
                    24 -> {
                        val o = srcY * rowBytes + x * 3
                        val b = img[xorOff + o].toInt() and 0xFF
                        val g = img[xorOff + o + 1].toInt() and 0xFF
                        val r = img[xorOff + o + 2].toInt() and 0xFF
                        (0xFF shl 24) or (r shl 16) or (g shl 8) or b
                    }
                    8, 4, 1 -> {
                        val index = when (bitCount) {
                            8 -> img[xorOff + srcY * rowBytes + x].toInt() and 0xFF
                            4 -> {
                                val byte = img[xorOff + srcY * rowBytes + x / 2]
                                    .toInt() and 0xFF
                                if (x % 2 == 0) byte shr 4 else byte and 0x0F
                            }
                            else -> {
                                val byte = img[xorOff + srcY * rowBytes + x / 8]
                                    .toInt() and 0xFF
                                (byte shr (7 - (x % 8))) and 1
                            }
                        }
                        if (index >= paletteCount) return null
                        val p = paletteOff + index * 4
                        val b = img[p].toInt() and 0xFF
                        val g = img[p + 1].toInt() and 0xFF
                        val r = img[p + 2].toInt() and 0xFF
                        (0xFF shl 24) or (r shl 16) or (g shl 8) or b
                    }
                    else -> return null
                }
                argb[y * width + x] = pixel
            }
        }

        // Máscara AND (1 = transparente): única fonte de transparência para
        // 1/4/8/24bpp. Para 32bpp só vale quando o canal alfa não é usado —
        // aí o alfa vem da máscara: 0 → opaco, 1 → transparente.
        if (hasAndMask && ((bitCount == 32 && alphaAllZero) || bitCount < 32)) {
            for (y in 0 until height) {
                val srcY = if (topDown) y else height - 1 - y
                for (x in 0 until width) {
                    val byte = img[andOff + srcY * andRowBytes + x / 8]
                        .toInt() and 0xFF
                    val dst = y * width + x
                    if (((byte shr (7 - (x % 8))) and 1) == 1) {
                        argb[dst] = 0
                    } else if (bitCount == 32 && alphaAllZero) {
                        argb[dst] = argb[dst] or (0xFF shl 24)
                    }
                }
            }
        }
        return PeIconImage.Argb(width, height, argb)
    }

    // ------------------------------------------------------------------
    // Utilitários.
    // ------------------------------------------------------------------

    private fun align4(value: Int): Int = (value + 3) and 3.inv()

    private fun u16(bytes: ByteArray, off: Int): Int {
        if (off < 0 || off + 2 > bytes.size) return 0
        return (bytes[off].toInt() and 0xFF) or
            ((bytes[off + 1].toInt() and 0xFF) shl 8)
    }

    private fun s32(bytes: ByteArray, off: Int): Int {
        if (off < 0 || off + 4 > bytes.size) return 0
        return (bytes[off].toInt() and 0xFF) or
            ((bytes[off + 1].toInt() and 0xFF) shl 8) or
            ((bytes[off + 2].toInt() and 0xFF) shl 16) or
            (bytes[off + 3].toInt() shl 24)
    }

    private fun u32(bytes: ByteArray, off: Int): Long {
        if (off < 0 || off + 4 > bytes.size) return 0
        return (bytes[off].toLong() and 0xFF) or
            ((bytes[off + 1].toLong() and 0xFF) shl 8) or
            ((bytes[off + 2].toLong() and 0xFF) shl 16) or
            ((bytes[off + 3].toLong() and 0xFF) shl 24)
    }
}
