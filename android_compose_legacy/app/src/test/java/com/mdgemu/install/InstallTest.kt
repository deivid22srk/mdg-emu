package com.mdgemu.install

import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/**
 * Testes de unidade da instalação de jogos (Kotlin puro, roda na JVM).
 *
 * As imagens de CD são sintéticas, montadas aqui mesmo: um ISO9660 mínimo
 * (PVD + diretório raiz + arquivos) e o mesmo ISO embrulhado em setores
 * MODE2/2352 (o formato do BIN do Antz) — o mesmo layout que os leitores
 * esperam encontrar nas imagens reais. O CAB InstallShield não tem fixture
 * sintética (montar um CAB válido à mão é pesado); o parse dele foi
 * validado contra o CAB real do Antz com um protótipo Python que reproduziu
 * a extração do `unshield x` byte a byte (ver InstallShieldCab).
 */
class InstallTest {

    @get:Rule
    val tmp = TemporaryFolder()

    // ------------------------------------------------------------------
    // CueFile
    // ------------------------------------------------------------------

    @Test
    fun `cue do Antz tem uma trilha de dados MODE2`() {
        val cue = CueFile.parse(
            "FILE \"cfn-ANTZ.BIN\" BINARY\n" +
                "  TRACK 01 MODE2/2352\n" +
                "    INDEX 01 00:00:00\n",
        )
        assertEquals(1, cue.tracks.size)
        val track = cue.dataTrack!!
        assertEquals("MODE2/2352", track.mode)
        assertEquals("cfn-ANTZ.BIN", track.file)
        assertEquals(0L, track.startFrames)
    }

    @Test
    fun `cue multi-trilha ignora o audio e usa a trilha de dados`() {
        val cue = CueFile.parse(
            "FILE \"game.bin\" BINARY\n" +
                "  TRACK 01 MODE1/2352\n" +
                "    INDEX 01 00:00:00\n" +
                "  TRACK 02 AUDIO\n" +
                "    INDEX 01 10:00:00\n",
        )
        assertEquals(2, cue.tracks.size)
        assertEquals("MODE1/2352", cue.dataTrack!!.mode)
        // 10:00:00 = 10 min * 60 s * 75 frames.
        assertEquals(45_000L, cue.tracks[1].startFrames)
    }

    @Test
    fun `cue sem trilha falha`() {
        try {
            CueFile.parse("REM só um comentário\n")
            throw AssertionError("devia ter falhado")
        } catch (_: IllegalStateException) {
            // Esperado.
        }
    }

    // ------------------------------------------------------------------
    // InstallableDetector
    // ------------------------------------------------------------------

    @Test
    fun `detect casa BIN com CUE e ignora BIN solto`() {
        val files = listOf(
            InstallableDetector.ScannedFile("Antz.zip", "Antz.zip", 100),
            InstallableDetector.ScannedFile("game.iso", "game.iso", 200),
            InstallableDetector.ScannedFile("cfn-antz.bin", "CD/cfn-antz.bin", 300),
            InstallableDetector.ScannedFile("cfn-antz.cue", "CD/cfn-antz.cue", 74),
            InstallableDetector.ScannedFile("lonely.bin", "lonely.bin", 400),
            InstallableDetector.ScannedFile("lonely.cue", "other.cue", 10),
        )
        val found = InstallableDetector.detect(files)
        assertEquals(3, found.size)
        assertEquals(InstallKind.ZIP, found[0].kind)
        assertEquals("Antz", found[0].name)
        assertEquals(InstallKind.BIN_CUE, found[1].kind)
        assertEquals("Cfn Antz", found[1].name)
        assertEquals("CD/cfn-antz.bin", found[1].relativePath)
        assertEquals(InstallKind.ISO, found[2].kind)
        assertEquals("Game", found[2].name)
    }

    @Test
    fun `detect casa BIN com CUE de caixa diferente`() {
        val files = listOf(
            InstallableDetector.ScannedFile("CFN-ANTZ.BIN", "CFN-ANTZ.BIN", 300),
            InstallableDetector.ScannedFile("cfn-antz.cue", "cfn-antz.cue", 74),
        )
        val found = InstallableDetector.detect(files)
        assertEquals(1, found.size)
        assertEquals(InstallKind.BIN_CUE, found[0].kind)
    }

    @Test
    fun `prettyName normaliza o nome do arquivo`() {
        assertEquals("Antz Extreme Racing", InstallableDetector.prettyName("Antz_Extreme_Racing.zip"))
        assertEquals("Cfn Antz", InstallableDetector.prettyName("cfn-antz.bin"))
        assertEquals("Game", InstallableDetector.prettyName("game.iso"))
    }

    // ------------------------------------------------------------------
    // ISO9660 + CdImage (sintéticos)
    // ------------------------------------------------------------------

    @Test
    fun `iso sintetico lista e extrai os arquivos`() {
        val iso = buildIso(mapOf("GAME.EXE" to "HELLO".toByteArray(), "DATA.TXT" to "WORLD!".toByteArray()))
        val reader = Iso9660Reader(ByteArrayInput(iso))
        assertEquals("TESTVOL", reader.volumeLabel())
        val files = reader.listFiles()
        assertEquals(listOf("DATA.TXT", "GAME.EXE"), files.map { it.path })
        assertEquals(11L, reader.totalFileBytes())
        val out = java.io.ByteArrayOutputStream()
        reader.extractFile(files.first { it.path == "GAME.EXE" }, out)
        assertEquals("HELLO", out.toString(Charsets.US_ASCII))
    }

    @Test
    fun `bin MODE2 com cue le o mesmo ISO`() {
        val iso = buildIso(mapOf("GAME.EXE" to "HELLO".toByteArray()))
        val raw = wrapMode2(iso)
        val cue = CueFile.parse(
            "FILE \"test.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n",
        )
        val image = CdImage.fromCue(
            writeFile("test.bin", raw),
            cue,
        )
        // CdImage.fromCue usa RandomAccessFileInput; o teste acima usa o
        // arquivo real escrito no tmp. O leitor ISO9660 por cima dele:
        val reader = Iso9660Reader(image)
        assertEquals(listOf("GAME.EXE"), reader.listFiles().map { it.path })
        val out = java.io.ByteArrayOutputStream()
        reader.extractFile(reader.listFiles()[0], out)
        assertEquals("HELLO", out.toString(Charsets.US_ASCII))
    }

    @Test
    fun `iso solto abre direto`() {
        val isoFile = writeFile("game.iso", buildIso(mapOf("GAME.EXE" to "HELLO".toByteArray())))
        val reader = IsoImage.openIso(isoFile)
        assertEquals(listOf("GAME.EXE"), reader.listFiles().map { it.path })
    }

    // ------------------------------------------------------------------
    // ZipExtractor
    // ------------------------------------------------------------------

    @Test
    fun `zip extrai e remove a pasta de nivel superior`() {
        val zipFile = writeZip(
            "game.zip",
            mapOf(
                "Antz_Extreme_Racing_Win_ROM_EN/Game Files/game.exe" to "EXE".toByteArray(),
                "Antz_Extreme_Racing_Win_ROM_EN/readme.txt" to "README".toByteArray(),
            ),
        )
        val dest = tmp.newFolder("out")
        val extracted = ZipExtractor.extract(zipFile, dest)
        assertEquals(listOf("Game Files/game.exe", "readme.txt"), extracted.sorted())
        assertEquals("EXE", File(dest, "Game Files/game.exe").readText())
        assertEquals("README", File(dest, "readme.txt").readText())
    }

    @Test
    fun `zip sem pasta comum nao remove nada`() {
        val zipFile = writeZip(
            "flat.zip",
            mapOf("game.exe" to "EXE".toByteArray(), "data.bin" to "BIN".toByteArray()),
        )
        val dest = tmp.newFolder("flat-out")
        val extracted = ZipExtractor.extract(zipFile, dest)
        assertEquals(listOf("data.bin", "game.exe"), extracted.sorted())
    }

    @Test
    fun `zip com Zip Slip falha`() {
        val zipFile = writeZip(
            "evil.zip",
            mapOf("../evil.txt" to "EVIL".toByteArray()),
        )
        try {
            ZipExtractor.extract(zipFile, tmp.newFolder("evil-out"))
            throw AssertionError("devia ter falhado")
        } catch (_: IllegalStateException) {
            // Esperado.
        }
    }

    @Test
    fun `zip lista os tamanhos antes de extrair`() {
        val zipFile = writeZip(
            "sizes.zip",
            mapOf("a.txt" to "12345".toByteArray(), "b.txt" to "12".toByteArray()),
        )
        assertEquals(7L, ZipExtractor.totalUncompressedBytes(zipFile))
        assertEquals(2, ZipExtractor.list(zipFile).size)
    }

    // ------------------------------------------------------------------
    // InstallShieldCab (lógica pura)
    // ------------------------------------------------------------------

    @Test
    fun `installPath hoista o grupo principal para a raiz`() {
        val main = InstallShieldCab.Entry(
            index = 0, name = "antzextremeracing.exe", directory = "",
            group = "Program Executable Files", component = "<Data>",
            expandedSize = 1, compressedSize = 1, flags = 0, dataOffset = 1,
            md5 = ByteArray(16), linkPrevious = 0, linkNext = 0, linkFlags = 0, volume = 1,
        )
        assertEquals("antzextremeracing.exe", main.installPath)
        assertTrue(main.isGameFile)
        val audio = main.copy(
            group = "Audio", directory = "Audio/sfx/pc",
            name = "collide_1.wav", component = "<Data>\\Audio",
        )
        assertEquals("Audio/Audio/sfx/pc/collide_1.wav", audio.installPath)
        val support = main.copy(group = "Support", component = "<Support>")
        assertFalse(support.isGameFile)
    }

    @Test
    fun `sanitizeGroup troca espacos e colchetes por underline`() {
        assertEquals("Program_Executable_Files", InstallShieldCab.sanitizeGroup("Program Executable Files"))
        assertEquals("Audio", InstallShieldCab.sanitizeGroup("Audio"))
        assertEquals("_dx8__DirectX_8.0_", InstallShieldCab.sanitizeGroup("[dx8] DirectX 8.0 "))
        assertEquals("a/b", InstallShieldCab.sanitizeGroup("a\\b"))
    }

    @Test
    fun `deobfuscate recupera o original (inclusive alem do wrap do seed)`() {
        // Inverso do deobfuscate: r = (p + seed%0x47) & 0xFF; b = rol8(r,2) ^ 0xd5.
        val plain = ByteArray(200) { (it * 7 + 3).toByte() }
        val obfuscated = ByteArray(plain.size)
        var seed = 0L
        for (i in plain.indices) {
            val r = ((plain[i].toInt() and 0xFF) + (seed % 0x47).toInt()) and 0xFF
            val rol = ((r shl 2) or (r ushr 6)) and 0xFF
            obfuscated[i] = (rol xor 0xD5).toByte()
            seed++
        }
        val buf = obfuscated.copyOf()
        val endSeed = InstallShieldCab.deobfuscate(buf, 0, buf.size, 0L)
        assertEquals(200L, endSeed)
        assertTrue(plain.contentEquals(buf))
    }

    // ------------------------------------------------------------------
    // GameInstaller (ponta a ponta, sintético)
    // ------------------------------------------------------------------

    @Test
    fun `instala ISO solto e o jogo aparece na pasta`() {
        val root = tmp.newFolder("lib")
        val isoFile = File(root, "game.iso")
        isoFile.writeBytes(buildIso(mapOf("GAME.EXE" to "HELLO".toByteArray())))
        val item = InstallableGame("Game", "game.iso", InstallKind.ISO, isoFile.length())
        val installer = GameInstaller(root)
        val estimate = installer.estimate(item)
        assertEquals(5L, estimate.gameBytes)
        val dirName = installer.install(item, keepSource = true)
        assertEquals("Game", dirName)
        assertEquals("HELLO", File(root, "Game/GAME.EXE").readText())
        assertTrue(isoFile.exists()) // manteve a origem
    }

    @Test
    fun `instala ZIP com ISO dentro (cadeia ZIP para CD)`() {
        val root = tmp.newFolder("lib2")
        val isoBytes = buildIso(mapOf("GAME.EXE" to "HELLO".toByteArray()))
        val zipFile = writeZipTo(
            File(root, "game.zip"),
            mapOf("Game Files/game.iso" to isoBytes),
        )
        val item = InstallableGame("Game", "game.zip", InstallKind.ZIP, zipFile.length())
        val installer = GameInstaller(root)
        val dirName = installer.install(item, keepSource = false)
        assertEquals("Game", dirName)
        assertEquals("HELLO", File(root, "Game/GAME.EXE").readText())
        assertFalse(zipFile.exists()) // apagou a origem (keepSource=false)
        assertFalse(File(root, ".install-tmp").exists()) // limpou o temporário
    }

    @Test
    fun `instala ZIP direto (o ZIP ja e o jogo)`() {
        val root = tmp.newFolder("lib3")
        val zipFile = writeZipTo(
            File(root, "game.zip"),
            mapOf("game.exe" to "EXE".toByteArray(), "data.dat" to "DATA".toByteArray()),
        )
        val item = InstallableGame("Game", "game.zip", InstallKind.ZIP, zipFile.length())
        val dirName = GameInstaller(root).install(item, keepSource = true)
        assertEquals("Game", dirName)
        assertEquals("EXE", File(root, "Game/game.exe").readText())
        assertEquals("DATA", File(root, "Game/data.dat").readText())
    }

    @Test
    fun `instala BIN-CUE (cadeia MODE2 para ISO)`() {
        val root = tmp.newFolder("lib4")
        val iso = buildIso(mapOf("GAME.EXE" to "HELLO".toByteArray()))
        File(root, "game.bin").writeBytes(wrapMode2(iso))
        File(root, "game.cue").writeText(
            "FILE \"game.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n",
        )
        val item = InstallableGame("Game", "game.bin", InstallKind.BIN_CUE, File(root, "game.bin").length())
        val dirName = GameInstaller(root).install(item, keepSource = true)
        assertEquals("Game", dirName)
        assertEquals("HELLO", File(root, "Game/GAME.EXE").readText())
    }

    @Test
    fun `instala ZIP com BIN-CUE dentro (o caso do Antz)`() {
        val root = tmp.newFolder("lib5")
        val iso = buildIso(mapOf("GAME.EXE" to "HELLO".toByteArray()))
        val binBytes = wrapMode2(iso)
        val cueText = "FILE \"game.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n"
        val zipFile = writeZipTo(
            File(root, "Antz.zip"),
            mapOf(
                "Antz/Game Files/game.bin" to binBytes,
                "Antz/Game Files/game.cue" to cueText.toByteArray(),
                "Antz/readme.txt" to "README".toByteArray(),
            ),
        )
        val item = InstallableGame("Antz", "Antz.zip", InstallKind.ZIP, zipFile.length())
        val progress = ArrayList<com.mdgemu.install.InstallProgress>()
        val dirName = GameInstaller(root).install(
            item, keepSource = true,
            onProgress = { progress.add(it) },
        )
        assertEquals("Antz", dirName)
        assertEquals("HELLO", File(root, "Antz/GAME.EXE").readText())
        // O progresso passou pelas 3 fases e terminou em 100%.
        assertTrue(progress.any { it.phase == InstallPhase.ZIP })
        assertTrue(progress.any { it.phase == InstallPhase.CD })
        val last = progress.last()
        assertEquals(1f, last.fraction, 0.001f)
    }

    @Test
    fun `cancelamento apaga a pasta parcial`() {
        val root = tmp.newFolder("lib6")
        val zipFile = writeZipTo(
            File(root, "big.zip"),
            mapOf("a.txt" to ByteArray(1024 * 1024), "b.txt" to ByteArray(1024 * 1024)),
        )
        val item = InstallableGame("Big", "big.zip", InstallKind.ZIP, zipFile.length())
        try {
            GameInstaller(root).install(item, keepSource = true, isCancelled = { true })
            throw AssertionError("devia ter sido cancelado")
        } catch (_: IllegalStateException) {
            // Esperado.
        }
        assertFalse(File(root, "Big").exists())
    }

    @Test
    fun `formatBytes formata em pt-BR`() {
        assertEquals("512 B", GameInstaller.formatBytes(512))
        assertEquals("1,0 KB", GameInstaller.formatBytes(1024))
        assertEquals("1,5 MB", GameInstaller.formatBytes(1_572_864))
        assertEquals("1,5 GB", GameInstaller.formatBytes(1_610_612_736))
    }

    @Test
    fun `sanitizeDirName remove caracteres invalidos`() {
        assertEquals("Antz Extreme Racing", GameInstaller.sanitizeDirName("Antz Extreme Racing"))
        assertEquals("a_b_c_d", GameInstaller.sanitizeDirName("a/b\\c:d"))
        assertEquals("Jogo", GameInstaller.sanitizeDirName("   "))
    }

    // ------------------------------------------------------------------
    // Já instalado não aparece para instalar
    // ------------------------------------------------------------------

    @Test
    fun `jogo instalado nao aparece como instalavel`() {
        // O caso real do Antz: o instalável é o BIN "cfn-antz.bin" e o
        // jogo instalado fica na pasta "Cfn Antz".
        val antz = InstallableGame("Cfn Antz", "Game Files/cfn-antz.bin", InstallKind.BIN_CUE, 1L)
        assertTrue(InstallableDetector.filterInstalled(listOf(antz), listOf("Cfn Antz")).isEmpty())
        // E o caso do ZIP: pasta criada com o próprio nome do instalável.
        val zip = InstallableGame("Doom", "doom.zip", InstallKind.ZIP, 1L)
        assertTrue(InstallableDetector.filterInstalled(listOf(zip), listOf("Doom")).isEmpty())
    }

    @Test
    fun `instalar esconde o instalavel na proxima varredura`() {
        // Ponta a ponta com o instalador de verdade: a pasta que ele cria
        // é exatamente a que o filtro usa para esconder o instalável.
        val root = tmp.newFolder("lib-filter-e2e")
        val zipFile = writeZipTo(
            File(root, "game.zip"),
            mapOf("game.exe" to "EXE".toByteArray()),
        )
        val item = InstallableGame("Game", "game.zip", InstallKind.ZIP, zipFile.length())
        val dirName = GameInstaller(root).install(item, keepSource = true)
        assertEquals("Game", dirName)
        assertTrue(InstallableDetector.filterInstalled(listOf(item), listOf(dirName)).isEmpty())
        // A origem foi mantida (keepSource) e mesmo assim o jogo não
        // reaparece para instalar: o filtro usa a pasta instalada, não
        // a presença do arquivo de origem.
        assertTrue(File(root, "game.zip").isFile)
    }

    @Test
    fun `pasta com sufixo de reinstalacao tambem esconde o instalavel`() {
        val item = InstallableGame("Cfn Antz", "cfn-antz.bin", InstallKind.BIN_CUE, 1L)
        assertTrue(InstallableDetector.filterInstalled(listOf(item), listOf("Cfn Antz (2)")).isEmpty())
        assertTrue(InstallableDetector.filterInstalled(listOf(item), listOf("Cfn Antz (12)")).isEmpty())
    }

    @Test
    fun `comparacao de pasta instalada ignora caixa`() {
        val item = InstallableGame("Cfn Antz", "cfn-antz.bin", InstallKind.BIN_CUE, 1L)
        assertTrue(InstallableDetector.filterInstalled(listOf(item), listOf("cfn antz")).isEmpty())
        assertTrue(InstallableDetector.filterInstalled(listOf(item), listOf("CFN ANTZ")).isEmpty())
    }

    @Test
    fun `jogo nao instalado continua aparecendo`() {
        val antz = InstallableGame("Cfn Antz", "cfn-antz.bin", InstallKind.BIN_CUE, 1L)
        val doom = InstallableGame("Doom", "doom.zip", InstallKind.ZIP, 1L)
        val items = listOf(antz, doom)
        // Outro jogo instalado não esconde nada.
        assertEquals(items, InstallableDetector.filterInstalled(items, listOf("Outro Jogo")))
        // Sem nenhum jogo instalado, tudo continua aparecendo.
        assertEquals(items, InstallableDetector.filterInstalled(items, emptyList()))
        // Só o instalado some; o outro continua.
        assertEquals(listOf(doom), InstallableDetector.filterInstalled(items, listOf("Cfn Antz")))
    }

    @Test
    fun `jogo instalado some e reaparece se a pasta instalada for apagada`() {
        // Decisão: reinstalar = apagar a pasta do jogo instalado (o app
        // não tem botão de excluir jogo). Apagada a pasta, o instalável
        // volta a aparecer na próxima varredura.
        val item = InstallableGame("Cfn Antz", "cfn-antz.bin", InstallKind.BIN_CUE, 1L)
        assertTrue(InstallableDetector.filterInstalled(listOf(item), listOf("Cfn Antz")).isEmpty())
        assertEquals(listOf(item), InstallableDetector.filterInstalled(listOf(item), emptyList()))
    }

    @Test
    fun `nome diferente da pasta instalada nao esconde o instalavel`() {
        // Limite conhecido: o vínculo é a pasta de destino do instalador.
        // Se o mesmo jogo existir como outra fonte com outro nome (ex.: o
        // ZIP "Antz Extreme Racing Win ROM EN" e o BIN "Cfn Antz"), instalar
        // por uma fonte não esconde a outra — ela instalaria uma segunda
        // cópia. Renomear a pasta instalada à mão tem o mesmo efeito.
        val zip = InstallableGame(
            "Antz Extreme Racing Win ROM EN",
            "Antz_Extreme_Racing_Win_ROM_EN.zip",
            InstallKind.ZIP, 1L,
        )
        assertEquals(listOf(zip), InstallableDetector.filterInstalled(listOf(zip), listOf("Cfn Antz")))
    }

    @Test
    fun `baseDirName tira o sufixo de reinstalacao`() {
        assertEquals("Cfn Antz", InstallableDetector.baseDirName("Cfn Antz"))
        assertEquals("Cfn Antz", InstallableDetector.baseDirName("Cfn Antz (2)"))
        assertEquals("Cfn Antz", InstallableDetector.baseDirName("Cfn Antz (12)"))
        assertEquals("Jogo (final)", InstallableDetector.baseDirName("Jogo (final)"))
    }

    // ------------------------------------------------------------------
    // Antz: controller.ini de topo com Video=1
    // ------------------------------------------------------------------

    @Test
    fun `patchControllerVideoMode1 troca Video 6 por 1 e valida o layout`() {
        val ini6 = buildControllerIni(6)
        val patched = GameInstaller.patchControllerVideoMode1(ini6)
        assertNotNull(patched)
        assertEquals(1, patched!![704].toInt() and 0xFF)
        // O resto do arquivo não muda.
        assertEquals(ini6[0], patched[0])
        assertEquals(ini6[708], patched[708])
        // Já em 1: devolve os mesmos bytes.
        val ini1 = buildControllerIni(1)
        assertTrue(GameInstaller.patchControllerVideoMode1(ini1)!!.contentEquals(ini1))
        // Modo 8 também vira 1.
        assertEquals(1, GameInstaller.patchControllerVideoMode1(buildControllerIni(8))!![704].toInt() and 0xFF)
        // Layout inválido: sem "Video", modo fora de 1..8, sem '#'.
        assertNull(GameInstaller.patchControllerVideoMode1(ByteArray(712)))
        assertNull(GameInstaller.patchControllerVideoMode1(buildControllerIni(0)))
        assertNull(GameInstaller.patchControllerVideoMode1(buildControllerIni(9)))
        val noHash = buildControllerIni(6).also { it[708] = 0 }
        assertNull(GameInstaller.patchControllerVideoMode1(noHash))
    }

    @Test
    fun `decodeBase64 decodifica e o controller embutido do Antz e valido`() {
        // Roundtrip básico.
        val raw = byteArrayOf(0, 1, 2, 3, 0xFF.toByte(), 0xFE.toByte())
        val encoded = java.util.Base64.getEncoder().encodeToString(raw)
        assertTrue(GameInstaller.decodeBase64(encoded).contentEquals(raw))
        assertTrue(GameInstaller.decodeBase64("").isEmpty())
        // O controller.ini embutido decodifica para 712 bytes, Video=1 e
        // Mouse 0x03ea..0x03f1 (o que faz o jogo não falhar ao carregar).
        val ini = GameInstaller.decodeBase64(GameInstaller.ANTZ_CONTROLLER_INI_BASE64)
        assertEquals(712, ini.size)
        assertEquals(1, ini[704].toInt() and 0xFF)
        assertEquals(0xEA, ini[288].toInt() and 0xFF)
        assertEquals(0x03, ini[289].toInt() and 0xFF)
        assertEquals(0xF1, ini[316].toInt() and 0xFF)
        assertEquals('#'.code.toByte(), ini[708])
        // E o patch o aceita como já-correto.
        assertTrue(GameInstaller.patchControllerVideoMode1(ini)!!.contentEquals(ini))
    }

    @Test
    fun `instala Antz sem controller ini no topo grava o embutido com Video=1`() {
        val root = tmp.newFolder("lib-antz1")
        val zipFile = writeZipTo(
            File(root, "antz.zip"),
            mapOf(
                "antzextremeracing.exe" to "EXE".toByteArray(),
                "Graphics/antztexdic/controller.ini" to buildControllerIni(6),
            ),
        )
        val item = InstallableGame("Antz", "antz.zip", InstallKind.ZIP, zipFile.length())
        val dirName = GameInstaller(root).install(item, keepSource = true)
        assertEquals("Antz", dirName)
        // O topo ganhou o controller.ini correto (Video=1, Mouse 0x03ea..)
        // — NÃO é uma cópia do aninhado (a cópia de Graphics falha).
        val top = File(root, "Antz/controller.ini")
        assertTrue(top.isFile)
        val topBytes = top.readBytes()
        assertEquals(712, topBytes.size)
        assertEquals(1, topBytes[704].toInt() and 0xFF)
        assertEquals(0xEA, topBytes[288].toInt() and 0xFF)
        assertEquals(0x03, topBytes[289].toInt() and 0xFF)
        assertTrue(topBytes.contentEquals(GameInstaller.decodeBase64(GameInstaller.ANTZ_CONTROLLER_INI_BASE64)))
        // ...e o aninhado continua com Video=6 (não é tocado).
        val nested = File(root, "Antz/Graphics/antztexdic/controller.ini")
        assertEquals(6, nested.readBytes()[704].toInt() and 0xFF)
    }

    @Test
    fun `instala Antz com controller ini no topo Video=6 patcha para 1`() {
        val root = tmp.newFolder("lib-antz2")
        val zipFile = writeZipTo(
            File(root, "antz.zip"),
            mapOf(
                "antzextremeracing.exe" to "EXE".toByteArray(),
                "controller.ini" to buildControllerIni(6),
            ),
        )
        val item = InstallableGame("Antz", "antz.zip", InstallKind.ZIP, zipFile.length())
        GameInstaller(root).install(item, keepSource = true)
        assertEquals(1, File(root, "Antz/controller.ini").readBytes()[704].toInt() and 0xFF)
    }

    @Test
    fun `instala jogo sem antz nao cria controller ini no topo`() {
        val root = tmp.newFolder("lib-antz3")
        val zipFile = writeZipTo(
            File(root, "game.zip"),
            mapOf(
                "game.exe" to "EXE".toByteArray(),
                "Graphics/antztexdic/controller.ini" to buildControllerIni(6),
            ),
        )
        val item = InstallableGame("Game", "game.zip", InstallKind.ZIP, zipFile.length())
        GameInstaller(root).install(item, keepSource = true)
        assertFalse(File(root, "Game/controller.ini").exists())
    }

    /**
     * controller.ini sintético no layout real (712 bytes): seções nos
     * offsets reais ("Video" em 672, modo em 704, '#' em 708).
     */
    private fun buildControllerIni(videoMode: Int): ByteArray {
        val bytes = ByteArray(712)
        fun put(off: Int, s: String) {
            s.toByteArray(Charsets.US_ASCII).copyInto(bytes, off)
        }
        put(0, "Player1")
        put(36, "Player2")
        put(72, "Player3")
        put(108, "Player4")
        put(144, "Keyboard")
        put(232, "Mouse")
        put(320, "Joy1")
        put(408, "Joy2")
        put(496, "Joy3")
        put(584, "Joy4")
        put(672, "Video")
        bytes[704] = videoMode.toByte()
        bytes[708] = '#'.code.toByte()
        return bytes
    }

    // ------------------------------------------------------------------
    // Fixtures: ISO9660 mínimo + setores MODE2/2352
    // ------------------------------------------------------------------

    private fun writeFile(name: String, bytes: ByteArray): File {
        val f = File(tmp.root, name)
        f.writeBytes(bytes)
        return f
    }

    private fun writeZip(name: String, entries: Map<String, ByteArray>): File =
        writeZipTo(File(tmp.root, name), entries)

    private fun writeZipTo(file: File, entries: Map<String, ByteArray>): File {
        ZipOutputStream(file.outputStream()).use { zip ->
            for ((name, bytes) in entries) {
                zip.putNextEntry(ZipEntry(name))
                zip.write(bytes)
                zip.closeEntry()
            }
        }
        return file
    }

    /**
     * ISO9660 mínimo: PVD no setor 16 (rótulo "TESTVOL"), raiz no setor 17
     * e os arquivos no setor 18 em diante (só arquivos na raiz).
     */
    private fun buildIso(files: Map<String, ByteArray>): ByteArray {
        val names = files.keys.sorted()
        val totalSectors = 18 + names.size
        val buf = ByteBuffer.allocate(totalSectors * 2048).order(ByteOrder.LITTLE_ENDIAN)
        // PVD (setor 16).
        val pvd = 16 * 2048
        buf.put(pvd, 1)
        buf.position(pvd + 1)
        buf.put("CD001".toByteArray(Charsets.US_ASCII))
        buf.put(pvd + 6, 1)
        buf.position(pvd + 40)
        buf.put("TESTVOL".padEnd(32).toByteArray(Charsets.US_ASCII))
        // Registro do diretório raiz em 156 (34 bytes).
        dirRecord(buf, pvd + 156, lba = 17, size = 2048, flags = 0x02, name = byteArrayOf(0))
        // Diretório raiz (setor 17): ".", ".." e um registro por arquivo.
        var pos = 17 * 2048
        pos += dirRecord(buf, pos, lba = 17, size = 2048, flags = 0x02, name = byteArrayOf(0))
        pos += dirRecord(buf, pos, lba = 17, size = 2048, flags = 0x02, name = byteArrayOf(1))
        names.forEachIndexed { i, name ->
            val bytes = files.getValue(name)
            val recName = "$name;1".toByteArray(Charsets.US_ASCII)
            pos += dirRecord(buf, pos, lba = (18 + i).toLong(), size = bytes.size.toLong(), flags = 0, name = recName)
        }
        // Dados dos arquivos (setor 18+).
        names.forEachIndexed { i, name ->
            val bytes = files.getValue(name)
            buf.position((18 + i) * 2048)
            buf.put(bytes)
        }
        return buf.array()
    }

    /** Escreve um registro de diretório ISO9660; devolve o tamanho dele. */
    private fun dirRecord(buf: ByteBuffer, off: Int, lba: Long, size: Long, flags: Int, name: ByteArray): Int {
        val len = 33 + name.size + if ((33 + name.size) % 2 == 1) 1 else 0
        buf.put(off, len.toByte())
        buf.put(off + 1, 0)
        buf.putInt(off + 2, lba.toInt())
        buf.putInt(off + 6, Integer.reverseBytes(lba.toInt()))
        buf.putInt(off + 10, size.toInt())
        buf.putInt(off + 14, Integer.reverseBytes(size.toInt()))
        // Data de gravação (7 bytes): zeros.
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
            out.put(byteArrayOf(0, 0, 0, 2)) // MSF + modo 2
            out.put(ByteArray(8)) // sub-cabeçalho (não lido pelo CdImage)
            out.put(iso, s * 2048, 2048)
            out.put(ByteArray(280)) // EDC/ECC (não lido)
        }
        return out.array()
    }
}
