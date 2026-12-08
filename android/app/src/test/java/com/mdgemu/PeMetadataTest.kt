package com.mdgemu

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.Random

/**
 * Testes de unidade do extrator de metadados PE (Kotlin puro, roda na JVM).
 *
 * Os PEs de teste são montados aqui mesmo: um PE32 mínimo com seção `.rsrc`
 * contendo versão e ícones — o mesmo layout que o parser espera encontrar
 * nos `.exe` reais. Os algoritmos de decodificação DIB e de parse da versão
 * foram validados antes contra o `Game.exe`/`Launcher.exe` reais (ícones
 * pixel-exatos vs. Pillow, versão com as 8 strings do Launcher).
 */
class PeMetadataTest {

    private val red = 0xFFFF0000.toInt()
    private val green = 0xFF00FF00.toInt()
    private val blue = 0xFF0000FF.toInt()
    private val white = 0xFFFFFFFF.toInt()
    private val halfWhite = 0x80FFFFFF.toInt()

    @Test
    fun `extract finds version name and best icon`() {
        val version = buildVersionInfo(
            mapOf("FileDescription" to "Test Game", "ProductName" to "Test Product"),
        )
        val icon8 = dib8(2, 2, intArrayOf(0xFF0000), intArrayOf(0, 0, 0, 0))
        val icon32 = dib32(2, 2, intArrayOf(red, green, blue, halfWhite))
        val group = groupIcon(
            listOf(IconEntry(2, 2, 8, 1), IconEntry(2, 2, 32, 2)),
        )
        val pe = buildPe(
            RsrcBuilder()
                .add(16, 1, version)
                .add(14, 1, group)
                .add(3, 1, icon8)
                .add(3, 2, icon32)
                .build(),
        )

        val meta = PeMetadata.extract(pe)

        assertEquals("Test Game", meta.displayName)
        val icon = meta.icon as PeMetadata.PeIconImage.Argb
        assertEquals(2, icon.width)
        assertEquals(2, icon.height)
        assertArrayEquals(intArrayOf(red, green, blue, halfWhite), icon.argb)
    }

    @Test
    fun `extract handles a collapsed language level (real Game exe layout)`() {
        // O Game.exe real (e PEs antigos em geral) colapsa o nível de
        // idioma: a entrada do diretório de id aponta direto para a entrada
        // de dados, em vez de passar por um diretório de idioma.
        val version = buildVersionInfo(
            mapOf("FileDescription" to "Collapsed Game"),
        )
        val icon32 = dib32(2, 2, intArrayOf(red, green, blue, halfWhite))
        val group = groupIcon(listOf(IconEntry(2, 2, 32, 1)))
        val pe = buildPe(
            RsrcBuilder(collapsed = true)
                .add(16, 1, version)
                .add(14, 1, group)
                .add(3, 1, icon32)
                .build(),
        )

        val meta = PeMetadata.extract(pe)

        assertEquals("Collapsed Game", meta.displayName)
        val icon = meta.icon as PeMetadata.PeIconImage.Argb
        assertArrayEquals(intArrayOf(red, green, blue, halfWhite), icon.argb)
    }

    @Test
    fun `extract prefers larger area over higher bit depth`() {
        val icon8 = dib8(4, 4, intArrayOf(0xFF0000), IntArray(16) { 0 })
        val icon32 = dib32(2, 2, intArrayOf(red, red, red, red))
        val group = groupIcon(
            listOf(IconEntry(4, 4, 8, 1), IconEntry(2, 2, 32, 2)),
        )
        val pe = buildPe(
            RsrcBuilder()
                .add(14, 1, group)
                .add(3, 1, icon8)
                .add(3, 2, icon32)
                .build(),
        )

        // O maior (4x4 8bpp) vence o menor (2x2 32bpp): na biblioteca o
        // ícone é ampliado, e área importa mais que profundidade de cor.
        val icon = PeMetadata.extract(pe).icon as PeMetadata.PeIconImage.Argb
        assertEquals(4, icon.width)
        assertEquals(4, icon.height)
    }

    @Test
    fun `extract prefers 256 over 48 over 32`() {
        // Largura 0 no GRPICONDIR = 256 (convenção do formato).
        val icon256 = dib8(16, 16, intArrayOf(0xFF0000), IntArray(256) { 0 })
        val icon48 = dib32(4, 4, IntArray(16) { green })
        val icon32 = dib32(2, 2, IntArray(4) { blue })
        val group = groupIcon(
            listOf(
                IconEntry(0, 0, 8, 1),
                IconEntry(4, 4, 32, 2),
                IconEntry(2, 2, 32, 3),
            ),
        )
        val pe = buildPe(
            RsrcBuilder()
                .add(14, 1, group)
                .add(3, 1, icon256)
                .add(3, 2, icon48)
                .add(3, 3, icon32)
                .build(),
        )

        val icon = PeMetadata.extract(pe).icon as PeMetadata.PeIconImage.Argb
        assertEquals(16, icon.width)
        assertEquals(16, icon.height)
    }

    @Test
    fun `extract uses ProductName when FileDescription is absent`() {
        val version = buildVersionInfo(mapOf("ProductName" to "Test Product"))
        val pe = buildPe(RsrcBuilder().add(16, 1, version).build())
        assertEquals("Test Product", PeMetadata.extract(pe).displayName)
    }

    @Test
    fun `png-compressed icon passes through untouched`() {
        val pngBytes = byteArrayOf(
            0x89.toByte(), 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3,
        )
        val group = groupIcon(listOf(IconEntry(16, 16, 32, 1)))
        val pe = buildPe(
            RsrcBuilder()
                .add(14, 1, group)
                .add(3, 1, pngBytes)
                .build(),
        )
        val icon = PeMetadata.extract(pe).icon as PeMetadata.PeIconImage.Png
        assertArrayEquals(pngBytes, icon.bytes)
    }

    @Test
    fun `decodeDibIcon applies palette and AND mask`() {
        val dib = dib8(
            2, 2,
            palette = intArrayOf(0xFF0000, 0x0000FF),
            indices = intArrayOf(0, 1, 1, 0),
            andMask = booleanArrayOf(false, false, false, true),
        )
        val icon = PeMetadata.decodeDibIcon(dib)!!
        assertArrayEquals(intArrayOf(red, blue, blue, 0), icon.argb)
    }

    @Test
    fun `decodeDibIcon unpacks 4bpp nibbles`() {
        val dib = dib4(
            2, 2,
            palette = intArrayOf(0xFFFFFF, 0x000000),
            indices = intArrayOf(0, 1, 1, 0),
        )
        val icon = PeMetadata.decodeDibIcon(dib)!!
        assertArrayEquals(intArrayOf(white, 0xFF000000.toInt(), 0xFF000000.toInt(), white), icon.argb)
    }

    @Test
    fun `decodeDibIcon uses AND mask when alpha channel is unused`() {
        // Alfa todo zero: a transparência vem da máscara AND (comportamento
        // do Windows; o Pillow devolve tudo transparente nesse caso).
        val dib = dib32(
            2, 2,
            pixels = intArrayOf(
                0x00FF0000, 0x0000FF00, 0x000000FF, 0x00FFFFFF,
            ),
            andMask = booleanArrayOf(false, true, false, false),
        )
        val icon = PeMetadata.decodeDibIcon(dib)!!
        assertArrayEquals(intArrayOf(red, 0, blue, white), icon.argb)
    }

    @Test
    fun `decodeDibIcon rejects bad input`() {
        assertNull(PeMetadata.decodeDibIcon(ByteArray(0)))
        assertNull(PeMetadata.decodeDibIcon(ByteArray(40)))
        assertNull(PeMetadata.decodeDibIcon(dib32(2, 2, intArrayOf(red, red, red, red)).copyOf(20)))
    }

    @Test
    fun `resolveDisplayName prefers the version name`() {
        assertEquals(
            "Test Game",
            PeMetadata.resolveDisplayName("Test Game", listOf("Game"), "Madagascar", "Game"),
        )
    }

    @Test
    fun `resolveDisplayName skips generic folders up to the tree root`() {
        assertEquals(
            "Madagascar",
            PeMetadata.resolveDisplayName(
                null, listOf("Game Files", "Game"), "Madagascar", "Game",
            ),
        )
    }

    @Test
    fun `resolveDisplayName falls back to the file name`() {
        assertEquals(
            "Game",
            PeMetadata.resolveDisplayName(null, listOf("Game"), "Games", "Game"),
        )
        assertEquals(
            "My Game",
            PeMetadata.resolveDisplayName("My Game.exe", emptyList(), null, "My Game"),
        )
        assertEquals(
            "Madagascar",
            PeMetadata.resolveDisplayName("   ", emptyList(), "Madagascar", "Game"),
        )
        assertEquals(
            "MD",
            PeMetadata.resolveDisplayName(null, listOf("MD"), null, "Game"),
        )
    }

    @Test
    fun `extract tolerates garbage without throwing`() {
        assertEquals(PeMetadata.Metadata(null, null), PeMetadata.extract(ByteArray(0)))
        val random = ByteArray(512).also { Random(42).nextBytes(it) }
        assertEquals(PeMetadata.Metadata(null, null), PeMetadata.extract(random))
        val pe = buildPe(
            RsrcBuilder()
                .add(16, 1, buildVersionInfo(mapOf("FileDescription" to "X")))
                .build(),
        )
        assertEquals(
            PeMetadata.Metadata(null, null),
            PeMetadata.extract(pe.copyOf(pe.size / 2)),
        )
    }

    @Test
    fun `missing icon id is skipped but the name still parses`() {
        val version = buildVersionInfo(mapOf("FileDescription" to "Test Game"))
        val group = groupIcon(listOf(IconEntry(32, 32, 32, 99)))
        val pe = buildPe(
            RsrcBuilder()
                .add(16, 1, version)
                .add(14, 1, group)
                .build(),
        )
        val meta = PeMetadata.extract(pe)
        assertEquals("Test Game", meta.displayName)
        assertNull(meta.icon)
    }

    @Test
    fun `version info with multiple string tables uses the first`() {
        // Duas tabelas (dois idiomas): a primeira vence.
        val tableUs = versionNode(
            "040904b0", 1, ByteArray(0),
            listOf(stringNode("FileDescription", "English Name")),
        )
        val tableBr = versionNode(
            "041604b0", 1, ByteArray(0),
            listOf(stringNode("FileDescription", "Nome Brasileiro")),
        )
        val fileInfo = versionNode("StringFileInfo", 1, ByteArray(0), listOf(tableUs, tableBr))
        val fixed = ByteBuffer.allocate(52).order(ByteOrder.LITTLE_ENDIAN)
        fixed.putInt(0, 0xFEEF04BD.toInt())
        val version = versionNode("VS_VERSION_INFO", 0, fixed.array(), listOf(fileInfo))
        val pe = buildPe(RsrcBuilder().add(16, 1, version).build())
        assertEquals("English Name", PeMetadata.extract(pe).displayName)
    }

    // ------------------------------------------------------------------
    // Construtores de PE sintético (espelham o layout que o parser lê).
    // ------------------------------------------------------------------

    private data class IconEntry(val width: Int, val height: Int, val bitCount: Int, val id: Int)

    private fun align4(n: Int): Int = (n + 3) and 3.inv()

    private fun stringNode(key: String, value: String): ByteArray =
        versionNode(key, 1, (value + "\u0000").toByteArray(Charsets.UTF_16LE), emptyList())

    private fun versionNode(key: String, type: Int, value: ByteArray, children: List<ByteArray>): ByteArray {
        val keyBytes = (key + "\u0000").toByteArray(Charsets.UTF_16LE)
        val valuePad = align4(6 + keyBytes.size)
        val childrenOff = align4(valuePad + value.size)
        val total = childrenOff + children.sumOf { it.size }
        val buf = ByteBuffer.allocate(total).order(ByteOrder.LITTLE_ENDIAN)
        buf.putShort(0, total.toShort())
        buf.putShort(2, (if (type == 1) value.size / 2 else value.size).toShort())
        buf.putShort(4, type.toShort())
        buf.position(6)
        buf.put(keyBytes)
        buf.position(valuePad)
        buf.put(value)
        buf.position(childrenOff)
        children.forEach { buf.put(it) }
        return buf.array()
    }

    private fun buildVersionInfo(strings: Map<String, String>): ByteArray {
        val table = versionNode(
            "040904b0", 1, ByteArray(0),
            strings.map { (k, v) -> stringNode(k, v) },
        )
        val fileInfo = versionNode("StringFileInfo", 1, ByteArray(0), listOf(table))
        val fixed = ByteBuffer.allocate(52).order(ByteOrder.LITTLE_ENDIAN)
        fixed.putInt(0, 0xFEEF04BD.toInt())
        return versionNode("VS_VERSION_INFO", 0, fixed.array(), listOf(fileInfo))
    }

    private fun dibHeader(buf: ByteBuffer, width: Int, height: Int, bitCount: Int, colorsUsed: Int) {
        buf.putInt(0, 40)
        buf.putInt(4, width)
        buf.putInt(8, height * 2)
        buf.putShort(12, 1)
        buf.putShort(14, bitCount.toShort())
        buf.putInt(16, 0)
        buf.putInt(32, colorsUsed)
    }

    private fun writeAndMask(
        buf: ByteBuffer,
        andOff: Int,
        andRowBytes: Int,
        width: Int,
        height: Int,
        andMask: BooleanArray?,
    ) {
        if (andMask == null) return
        for (row in 0 until height) {
            val fileRow = height - 1 - row
            for (x in 0 until width) {
                if (andMask[row * width + x]) {
                    val byteOff = andOff + fileRow * andRowBytes + x / 8
                    val cur = buf.get(byteOff).toInt() and 0xFF
                    buf.put(byteOff, (cur or (1 shl (7 - (x % 8)))).toByte())
                }
            }
        }
    }

    /** pixels em ordem top-down; máscara AND: true = transparente. */
    private fun dib32(width: Int, height: Int, pixels: IntArray, andMask: BooleanArray? = null): ByteArray {
        val rowBytes = width * 4
        val andRowBytes = ((width + 31) / 32) * 4
        val buf = ByteBuffer.allocate(40 + rowBytes * height + andRowBytes * height)
            .order(ByteOrder.LITTLE_ENDIAN)
        dibHeader(buf, width, height, 32, 0)
        for (row in 0 until height) {
            val fileRow = height - 1 - row
            for (x in 0 until width) {
                val argb = pixels[row * width + x]
                val o = 40 + fileRow * rowBytes + x * 4
                buf.put(o, (argb and 0xFF).toByte())
                buf.put(o + 1, ((argb shr 8) and 0xFF).toByte())
                buf.put(o + 2, ((argb shr 16) and 0xFF).toByte())
                buf.put(o + 3, ((argb ushr 24) and 0xFF).toByte())
            }
        }
        writeAndMask(buf, 40 + rowBytes * height, andRowBytes, width, height, andMask)
        return buf.array()
    }

    private fun dib8(
        width: Int,
        height: Int,
        palette: IntArray,
        indices: IntArray,
        andMask: BooleanArray? = null,
    ): ByteArray {
        val rowBytes = ((width * 8 + 31) / 32) * 4
        val andRowBytes = ((width + 31) / 32) * 4
        val buf = ByteBuffer.allocate(40 + palette.size * 4 + rowBytes * height + andRowBytes * height)
            .order(ByteOrder.LITTLE_ENDIAN)
        dibHeader(buf, width, height, 8, palette.size)
        for (i in palette.indices) {
            val rgb = palette[i]
            val o = 40 + i * 4
            buf.put(o, (rgb and 0xFF).toByte())
            buf.put(o + 1, ((rgb shr 8) and 0xFF).toByte())
            buf.put(o + 2, ((rgb shr 16) and 0xFF).toByte())
            buf.put(o + 3, 0)
        }
        val xorOff = 40 + palette.size * 4
        for (row in 0 until height) {
            val fileRow = height - 1 - row
            for (x in 0 until width) {
                buf.put(xorOff + fileRow * rowBytes + x, indices[row * width + x].toByte())
            }
        }
        writeAndMask(buf, xorOff + rowBytes * height, andRowBytes, width, height, andMask)
        return buf.array()
    }

    private fun dib4(
        width: Int,
        height: Int,
        palette: IntArray,
        indices: IntArray,
        andMask: BooleanArray? = null,
    ): ByteArray {
        val rowBytes = ((width * 4 + 31) / 32) * 4
        val andRowBytes = ((width + 31) / 32) * 4
        val buf = ByteBuffer.allocate(40 + palette.size * 4 + rowBytes * height + andRowBytes * height)
            .order(ByteOrder.LITTLE_ENDIAN)
        dibHeader(buf, width, height, 4, palette.size)
        for (i in palette.indices) {
            val rgb = palette[i]
            val o = 40 + i * 4
            buf.put(o, (rgb and 0xFF).toByte())
            buf.put(o + 1, ((rgb shr 8) and 0xFF).toByte())
            buf.put(o + 2, ((rgb shr 16) and 0xFF).toByte())
            buf.put(o + 3, 0)
        }
        val xorOff = 40 + palette.size * 4
        for (row in 0 until height) {
            val fileRow = height - 1 - row
            var x = 0
            while (x < width) {
                val hi = indices[row * width + x]
                val lo = if (x + 1 < width) indices[row * width + x + 1] else 0
                buf.put(xorOff + fileRow * rowBytes + x / 2, ((hi shl 4) or lo).toByte())
                x += 2
            }
        }
        writeAndMask(buf, xorOff + rowBytes * height, andRowBytes, width, height, andMask)
        return buf.array()
    }

    private fun groupIcon(entries: List<IconEntry>): ByteArray {
        val buf = ByteBuffer.allocate(6 + entries.size * 14).order(ByteOrder.LITTLE_ENDIAN)
        buf.putShort(0, 0)
        buf.putShort(2, 1)
        buf.putShort(4, entries.size.toShort())
        entries.forEachIndexed { i, e ->
            val o = 6 + i * 14
            buf.put(o, e.width.toByte())
            buf.put(o + 1, e.height.toByte())
            buf.put(o + 2, 0)
            buf.put(o + 3, 0)
            buf.putShort(o + 4, 1)
            buf.putShort(o + 6, e.bitCount.toShort())
            buf.putInt(o + 8, 0)
            buf.putShort(o + 12, e.id.toShort())
        }
        return buf.array()
    }

    private class RsrcBuilder(private val collapsed: Boolean = false) {
        private data class Leaf(val type: Int, val id: Int, val data: ByteArray)
        private val leaves = ArrayList<Leaf>()
        fun add(type: Int, id: Int, data: ByteArray): RsrcBuilder {
            leaves += Leaf(type, id, data)
            return this
        }

        fun build(): ByteArray {
            val byType = leaves.groupBy { it.type }
            var cursor = 0
            val rootOff = cursor
            cursor += 16 + 8 * byType.size
            val typeDirOff = LinkedHashMap<Int, Int>()
            for ((type, items) in byType) {
                typeDirOff[type] = cursor
                cursor += 16 + 8 * items.size
            }
            val idDirOff = HashMap<Pair<Int, Int>, Int>()
            val langDirOff = HashMap<Pair<Int, Int>, Int>()
            val dataEntryOff = HashMap<Pair<Int, Int>, Int>()
            val blobOff = HashMap<Pair<Int, Int>, Int>()
            for (leaf in leaves) {
                idDirOff[leaf.type to leaf.id] = cursor
                cursor += 16 + 8
            }
            if (!collapsed) {
                for (leaf in leaves) {
                    langDirOff[leaf.type to leaf.id] = cursor
                    cursor += 16 + 8
                }
            }
            for (leaf in leaves) {
                dataEntryOff[leaf.type to leaf.id] = cursor
                cursor += 16
            }
            val sectionVa = 0x3000
            for (leaf in leaves) {
                blobOff[leaf.type to leaf.id] = cursor
                cursor += leaf.data.size
            }
            val buf = ByteBuffer.allocate(cursor).order(ByteOrder.LITTLE_ENDIAN)
            writeDirHeader(buf, rootOff, byType.size)
            var i = 0
            for ((type, _) in byType) {
                writeDirEntry(buf, rootOff + 16 + i * 8, type, typeDirOff.getValue(type), true)
                i++
            }
            for ((type, items) in byType) {
                val off = typeDirOff.getValue(type)
                writeDirHeader(buf, off, items.size)
                var j = 0
                for (leaf in items) {
                    writeDirEntry(buf, off + 16 + j * 8, leaf.id, idDirOff.getValue(leaf.type to leaf.id), true)
                    j++
                }
            }
            for (leaf in leaves) {
                val key = leaf.type to leaf.id
                val off = idDirOff.getValue(key)
                writeDirHeader(buf, off, 1)
                if (collapsed) {
                    // Sem nível de idioma: a entrada aponta direto para a
                    // entrada de dados (layout do Game.exe real).
                    writeDirEntry(buf, off + 16, 0x409, dataEntryOff.getValue(key), false)
                } else {
                    writeDirEntry(buf, off + 16, 0x409, langDirOff.getValue(key), true)
                }
            }
            if (!collapsed) {
                for (leaf in leaves) {
                    val key = leaf.type to leaf.id
                    val off = langDirOff.getValue(key)
                    writeDirHeader(buf, off, 1)
                    writeDirEntry(buf, off + 16, 0x409, dataEntryOff.getValue(key), false)
                }
            }
            for (leaf in leaves) {
                val key = leaf.type to leaf.id
                val off = dataEntryOff.getValue(key)
                buf.putInt(off, sectionVa + blobOff.getValue(key))
                buf.putInt(off + 4, leaf.data.size)
                buf.putInt(off + 8, 0)
                buf.putInt(off + 12, 0)
            }
            for (leaf in leaves) {
                val key = leaf.type to leaf.id
                buf.position(blobOff.getValue(key))
                buf.put(leaf.data)
            }
            return buf.array()
        }

        private fun writeDirHeader(buf: ByteBuffer, off: Int, idEntries: Int) {
            buf.putInt(off, 0)
            buf.putInt(off + 4, 0)
            buf.putShort(off + 8, 0)
            buf.putShort(off + 10, 0)
            buf.putShort(off + 12, 0)
            buf.putShort(off + 14, idEntries.toShort())
        }

        private fun writeDirEntry(buf: ByteBuffer, off: Int, name: Int, target: Int, isDir: Boolean) {
            buf.putInt(off, name)
            buf.putInt(off + 4, if (isDir) target or Int.MIN_VALUE else target)
        }
    }

    private fun buildPe(rsrc: ByteArray): ByteArray {
        val rsrcRawPtr = 0x200
        val buf = ByteBuffer.allocate(rsrcRawPtr + rsrc.size).order(ByteOrder.LITTLE_ENDIAN)
        buf.put(0, 'M'.code.toByte())
        buf.put(1, 'Z'.code.toByte())
        buf.putInt(0x3C, 0x80)
        buf.put(0x80, 'P'.code.toByte())
        buf.put(0x81, 'E'.code.toByte())
        buf.put(0x82, 0)
        buf.put(0x83, 0)
        buf.putShort(0x84, 0x14C)
        buf.putShort(0x86, 1)
        buf.putShort(0x94, 224)
        buf.putShort(0x98, 0x10B)
        buf.putInt(0x98 + 92, 16)
        buf.putInt(0x98 + 96 + 16, 0x3000)
        buf.putInt(0x98 + 96 + 20, rsrc.size)
        val sh = 0x98 + 224
        buf.position(sh)
        buf.put(".rsrc".toByteArray(Charsets.US_ASCII))
        buf.put(0)
        buf.put(0)
        buf.put(0)
        buf.putInt(sh + 8, rsrc.size)
        buf.putInt(sh + 12, 0x3000)
        buf.putInt(sh + 16, rsrc.size)
        buf.putInt(sh + 20, rsrcRawPtr)
        buf.position(rsrcRawPtr)
        buf.put(rsrc)
        return buf.array()
    }
}
