package com.mdgemu.install

import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/**
 * Testes de unidade da conversão CUE/BIN → ISO (Kotlin puro, roda na JVM).
 *
 * O escritor ISO9660 é validado em roundtrip: escreve um ISO e o leitor
 * ([Iso9660Reader], PVD + Joliet) lê de volta — nomes longos, conteúdos e
 * os metadados `MDG-EMU.JSON`/`COVER.JPG`. O conversor é validado com um
 * BIN/CUE sintético (MODE2/2352) montado aqui mesmo.
 */
class IsoConvertTest {

    @get:Rule
    val tmp = TemporaryFolder()

    // ------------------------------------------------------------------
    // Iso9660Writer (roundtrip)
    // ------------------------------------------------------------------

    @Test
    fun `writer gera ISO legivel com nomes longos via Joliet`() {
        val files = listOf(
            Iso9660Writer.SourceFile("antzextremeracing.exe", 5) { it.write("EXE!!".toByteArray()) },
            Iso9660Writer.SourceFile("Audio/sfx/pc/collide_1.wav", 4) { it.write("WAV1".toByteArray()) },
            Iso9660Writer.SourceFile("Audio/sfx/pc/collide_4.wav", 4) { it.write("WAV4".toByteArray()) },
            Iso9660Writer.SourceFile("controller.ini", 3) { it.write("INI".toByteArray()) },
        )
        val isoBytes = writeIso("Antz Extreme Racing", files)
        val reader = Iso9660Reader(ByteArrayInput(isoBytes))
        assertTrue(reader.hasJoliet)
        // Joliet: o rótulo é no máximo 16 caracteres UCS-2 (campo de 32
        // bytes) — "Antz Extreme Racing" (19) é truncado para 16.
        assertEquals("Antz Extreme Rac", reader.volumeLabelJoliet())
        // No PVD (32 chars ASCII) o rótulo cabe inteiro.
        assertEquals("ANTZ EXTREME RACING", reader.volumeLabel())
        // Joliet: nomes longos preservados. A lista vem ordenada por
        // caminho em minúsculas (listFilesJoliet ordena por
        // it.path.lowercase()), então "antz..." vem antes de "Audio...".
        val joliet = reader.listFilesJoliet()
        assertEquals(
            listOf(
                "antzextremeracing.exe",
                "Audio/sfx/pc/collide_1.wav",
                "Audio/sfx/pc/collide_4.wav",
                "controller.ini",
            ),
            joliet.map { it.path },
        )
        // PVD: 8.3, com desambiguação (~N) nos collides.
        val pvd = reader.listFiles()
        assertEquals(4, pvd.size)
        val pvdNames = pvd.map { it.path.substringAfterLast('/') }.toSet()
        assertTrue("ANTZEXTREMERACING.EXE" !in pvdNames) // truncado
        assertTrue(pvdNames.any { it.startsWith("ANTZEX") && it.endsWith(".EXE") })
        assertEquals(2, pvdNames.count { it.endsWith(".WAV") })
        assertTrue(pvdNames.any { it == "COLLIDE_.WAV" || it.startsWith("COLLID~") })
        // Conteúdos batem (via Joliet e via PVD).
        val exe = reader.readBytes(joliet.first { it.path == "antzextremeracing.exe" })
        assertEquals("EXE!!", exe.toString(Charsets.US_ASCII))
        val wav1 = reader.readBytes(joliet.first { it.path == "Audio/sfx/pc/collide_1.wav" })
        assertEquals("WAV1", wav1.toString(Charsets.US_ASCII))
        val wav4 = reader.readBytes(joliet.first { it.path == "Audio/sfx/pc/collide_4.wav" })
        assertEquals("WAV4", wav4.toString(Charsets.US_ASCII))
    }

    @Test
    fun `writer aceita arquivo vazio e diretorio vazio implicito`() {
        val files = listOf(
            Iso9660Writer.SourceFile("empty.txt", 0) { },
            Iso9660Writer.SourceFile("sub/nested/deep.bin", 1) { it.write(byteArrayOf(7)) },
        )
        val isoBytes = writeIso("Test", files)
        val reader = Iso9660Reader(ByteArrayInput(isoBytes))
        val joliet = reader.listFilesJoliet()
        assertEquals(listOf("empty.txt", "sub/nested/deep.bin"), joliet.map { it.path })
        assertEquals(0, reader.readBytes(joliet[0]).size)
        // Comparar Byte com Byte: assertEquals(7, byte) resolve para o
        // overload (Object, Object) e Integer(7) != Byte(7) — o Kotlin não
        // converte Byte para Long implicitamente.
        assertEquals(7.toByte(), reader.readBytes(joliet[1])[0])
    }

    @Test
    fun `writer rejeita arquivo que escreve menos bytes que o declarado`() {
        val files = listOf(
            Iso9660Writer.SourceFile("bad.bin", 10) { it.write("só 5".toByteArray()) },
        )
        try {
            writeIso("Test", files)
            throw AssertionError("devia ter falhado")
        } catch (_: IllegalArgumentException) {
            // Esperado: o writer valida o contrato do SourceFile com
            // `require` (escrever menos bytes que o declarado é um
            // argumento inválido), e `require` lança IllegalArgumentException.
        }
    }

    @Test
    fun `mangle83 trunca e desambigua`() {
        assertEquals("COLLIDE_.WAV", Iso9660Writer.DirTree.mangle83("collide_1.wav", false))
        assertEquals("ANTZEXTR.EXE", Iso9660Writer.DirTree.mangle83("antzextremeracing.exe", false))
        // O '-' vira '_' no 8.3 (ISO9660 nível 1: só A-Z, 0-9 e '_').
        assertEquals("MDG_EMU.JSO", Iso9660Writer.DirTree.mangle83("MDG-EMU.JSON", false))
        assertEquals("COVER.JPG", Iso9660Writer.DirTree.mangle83("COVER.JPG", false))
        assertEquals("AUDIO", Iso9660Writer.DirTree.mangle83("Audio", true))
    }

    // ------------------------------------------------------------------
    // IsoMetadata (JSON)
    // ------------------------------------------------------------------

    @Test
    fun `metadata json roundtrip com escape`() {
        val json = IsoMetadata.buildJson("Antz \"Extreme\" Racing\n2", "COVER.JPG")
        val parsed = IsoMetadata.parseJson(json)
        assertNotNull(parsed)
        assertEquals("Antz \"Extreme\" Racing\n2", parsed!!.name)
        assertEquals("COVER.JPG", parsed.cover)
        assertEquals(1, parsed.version)
    }

    @Test
    fun `metadata json sem capa parseia`() {
        val parsed = IsoMetadata.parseJson(
            IsoMetadata.buildJson("Doom", null),
        )
        assertNotNull(parsed)
        assertEquals("Doom", parsed!!.name)
        assertNull(parsed.cover)
    }

    @Test
    fun `metadata json invalido devolve null`() {
        assertNull(IsoMetadata.parseJson("{}".toByteArray()))
        assertNull(IsoMetadata.parseJson("não é json".toByteArray()))
        assertNull(IsoMetadata.parseJson("{\"name\":}".toByteArray()))
    }

    @Test
    fun `metadata lida de um ISO gerado pelo writer`() {
        val cover = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xE0.toByte(), 1, 2, 3)
        val files = listOf(
            Iso9660Writer.SourceFile("game.exe", 3) { it.write("EXE".toByteArray()) },
            Iso9660Writer.SourceFile(
                IsoMetadata.JSON_NAME,
                IsoMetadata.buildJson("Meu Jogo", IsoMetadata.DEFAULT_COVER_NAME).size.toLong(),
            ) { it.write(IsoMetadata.buildJson("Meu Jogo", IsoMetadata.DEFAULT_COVER_NAME)) },
            Iso9660Writer.SourceFile(IsoMetadata.DEFAULT_COVER_NAME, cover.size.toLong()) { it.write(cover) },
        )
        val isoBytes = writeIso("Meu Jogo", files)
        val reader = Iso9660Reader(ByteArrayInput(isoBytes))
        val result = IsoMetadata.read(reader)
        assertNotNull(result)
        assertEquals("Meu Jogo", result!!.metadata.name)
        assertEquals("COVER.JPG", result.metadata.cover)
        assertTrue(cover.contentEquals(result.coverBytes!!))
    }

    @Test
    fun `metadata ausente devolve null`() {
        val files = listOf(
            Iso9660Writer.SourceFile("game.exe", 3) { it.write("EXE".toByteArray()) },
        )
        val reader = Iso9660Reader(ByteArrayInput(writeIso("Game", files)))
        assertNull(IsoMetadata.read(reader))
    }

    // ------------------------------------------------------------------
    // IsoConverter (BIN/CUE sintético)
    // ------------------------------------------------------------------

    @Test
    fun `converte BIN-CUE sem CAB para ISO com metadados`() {
        val root = tmp.newFolder("conv1")
        // CD sintético: um ISO com GAME.EXE + DATA.TXT, embrulhado em MODE2.
        val iso = buildIso(mapOf("GAME.EXE" to "HELLO".toByteArray(), "DATA.TXT" to "WORLD!".toByteArray()))
        val binFile = File(root, "game.bin").apply { writeBytes(wrapMode2(iso)) }
        val cueFile = File(root, "game.cue").apply {
            writeText("FILE \"game.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n")
        }
        val outIso = File(root, "Game.iso")
        val converter = IsoConverter(root)
        val result = converter.convert(
            IsoConverter.ConvertRequest(
                sourceFile = binFile,
                cueFile = cueFile,
                gameName = "Game",
                coverJpeg = null,
                outputIso = outIso,
            ),
        )
        assertTrue(outIso.isFile)
        // 2 arquivos de jogo (GAME.EXE + DATA.TXT) + MDG-EMU.JSON.
        assertEquals(2, result.gameFiles)
        // O ISO gerado abre e tem os arquivos + metadados.
        val reader = IsoImage.openIso(outIso)
        assertEquals(
            listOf("DATA.TXT", "GAME.EXE", "MDG-EMU.JSON"),
            reader.listFilesJoliet().map { it.path },
        )
        val meta = IsoMetadata.read(reader)
        assertNotNull(meta)
        assertEquals("Game", meta!!.metadata.name)
        assertNull(meta.metadata.cover)
        val exe = reader.readBytes(reader.listFilesJoliet().first { it.path == "GAME.EXE" })
        assertEquals("HELLO", exe.toString(Charsets.US_ASCII))
    }

    @Test
    fun `converte com capa embute o JPEG e o nome`() {
        val root = tmp.newFolder("conv2")
        val iso = buildIso(mapOf("GAME.EXE" to "HELLO".toByteArray()))
        val binFile = File(root, "game.bin").apply { writeBytes(wrapMode2(iso)) }
        val cueFile = File(root, "game.cue").apply {
            writeText("FILE \"game.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n")
        }
        val cover = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xE0.toByte(), 9, 9, 9)
        val outIso = File(root, "Game.iso")
        IsoConverter(root).convert(
            IsoConverter.ConvertRequest(
                sourceFile = binFile,
                cueFile = cueFile,
                gameName = "Game Com Capa",
                coverJpeg = cover,
                outputIso = outIso,
            ),
        )
        val reader = IsoImage.openIso(outIso)
        val meta = IsoMetadata.read(reader)
        assertNotNull(meta)
        assertEquals("Game Com Capa", meta!!.metadata.name)
        assertEquals("COVER.JPG", meta.metadata.cover)
        assertTrue(cover.contentEquals(meta.coverBytes!!))
    }

    @Test
    fun `converte ISO solto (sem cue) tambem funciona`() {
        val root = tmp.newFolder("conv3")
        val isoFile = File(root, "orig.iso").apply {
            writeBytes(buildIso(mapOf("GAME.EXE" to "HELLO".toByteArray())))
        }
        val outIso = File(root, "Game.iso")
        IsoConverter(root).convert(
            IsoConverter.ConvertRequest(
                sourceFile = isoFile,
                cueFile = null,
                gameName = "Game",
                coverJpeg = null,
                outputIso = outIso,
            ),
        )
        val reader = IsoImage.openIso(outIso)
        assertEquals("HELLO", reader.readBytes(reader.listFilesJoliet()[0]).toString(Charsets.US_ASCII))
    }

    @Test
    fun `cueFileFor e binFileFor resolvem o par`() {
        val root = tmp.newFolder("conv4")
        val bin = File(root, "CFN-ANTZ.BIN").apply { writeBytes(ByteArray(10)) }
        val cue = File(root, "cfn-antz.cue").apply {
            writeText("FILE \"cfn-ANTZ.BIN\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n")
        }
        assertEquals(cue, IsoConverter.cueFileFor(bin))
        assertEquals(bin, IsoConverter.binFileFor(cue))
    }

    @Test
    fun `uniqueOutputFile evita sobrescrever`() {
        val root = tmp.newFolder("conv5")
        File(root, "Game.iso").writeBytes(ByteArray(1))
        assertEquals("Game (2).iso", IsoConverter.uniqueOutputFile(root, "Game").name)
        File(root, "Game (2).iso").writeBytes(ByteArray(1))
        assertEquals("Game (3).iso", IsoConverter.uniqueOutputFile(root, "Game").name)
    }

    // ------------------------------------------------------------------
    // Helpers
    // ------------------------------------------------------------------

    private fun writeIso(label: String, files: List<Iso9660Writer.SourceFile>): ByteArray {
        val out = ByteArrayOutputStream()
        Iso9660Writer.write(label, files, out)
        return out.toByteArray()
    }

    /**
     * ISO9660 mínimo: PVD no setor 16 (rótulo "TESTVOL"), raiz no setor 17
     * e os arquivos no setor 18 em diante (só arquivos na raiz).
     */
    private fun buildIso(files: Map<String, ByteArray>): ByteArray {
        val names = files.keys.sorted()
        val totalSectors = 18 + names.size
        val buf = ByteBuffer.allocate(totalSectors * 2048).order(ByteOrder.LITTLE_ENDIAN)
        val pvd = 16 * 2048
        buf.put(pvd, 1)
        buf.position(pvd + 1)
        buf.put("CD001".toByteArray(Charsets.US_ASCII))
        buf.put(pvd + 6, 1)
        buf.position(pvd + 40)
        buf.put("TESTVOL".padEnd(32).toByteArray(Charsets.US_ASCII))
        dirRecord(buf, pvd + 156, lba = 17, size = 2048, flags = 0x02, name = byteArrayOf(0))
        var pos = 17 * 2048
        pos += dirRecord(buf, pos, lba = 17, size = 2048, flags = 0x02, name = byteArrayOf(0))
        pos += dirRecord(buf, pos, lba = 17, size = 2048, flags = 0x02, name = byteArrayOf(1))
        names.forEachIndexed { i, name ->
            val bytes = files.getValue(name)
            val recName = "$name;1".toByteArray(Charsets.US_ASCII)
            pos += dirRecord(buf, pos, lba = (18 + i).toLong(), size = bytes.size.toLong(), flags = 0, name = recName)
        }
        names.forEachIndexed { i, name ->
            val bytes = files.getValue(name)
            buf.position((18 + i) * 2048)
            buf.put(bytes)
        }
        return buf.array()
    }

    private fun dirRecord(buf: ByteBuffer, off: Int, lba: Long, size: Long, flags: Int, name: ByteArray): Int {
        val len = 33 + name.size + if ((33 + name.size) % 2 == 1) 1 else 0
        buf.put(off, len.toByte())
        buf.put(off + 1, 0)
        buf.putInt(off + 2, lba.toInt())
        buf.putInt(off + 6, Integer.reverseBytes(lba.toInt()))
        buf.putInt(off + 10, size.toInt())
        buf.putInt(off + 14, Integer.reverseBytes(size.toInt()))
        buf.put(off + 25, flags.toByte())
        buf.put(off + 26, 0)
        buf.put(off + 27, 0)
        buf.putShort(off + 28, 1)
        buf.putShort(off + 30, java.lang.Short.reverseBytes(1))
        buf.put(off + 32, name.size.toByte())
        buf.position(off + 33)
        buf.put(name)
        return len
    }

    /** Embrulha setores lógicos de 2048 em setores crus MODE2/2352. */
    private fun wrapMode2(iso: ByteArray): ByteArray {
        val sectors = iso.size / 2048
        val out = ByteBuffer.allocate(sectors * 2352)
        val sync = byteArrayOf(
            0, 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte(),
            0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte(),
            0xFF.toByte(), 0xFF.toByte(), 0,
        )
        for (s in 0 until sectors) {
            out.put(sync)
            out.put(byteArrayOf(0, 0, 0, 2))
            out.put(ByteArray(8))
            out.put(iso, s * 2048, 2048)
            out.put(ByteArray(280))
        }
        return out.array()
    }
}
