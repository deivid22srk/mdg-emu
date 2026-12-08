package com.mdgemu.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SettingsTest {

    @Test
    fun `defaults are safe and expressive`() {
        val settings = AppSettings()
        assertEquals(ThemeMode.SYSTEM, settings.themeMode)
        assertTrue(settings.dynamicColor)
        assertEquals(CpuMode.JIT, settings.cpuMode)
        assertEquals(60, settings.fpsLimit)
        assertEquals(Resolution.NATIVE, settings.resolution)
        assertTrue(settings.touchControlsEnabled)
    }

    @Test
    fun `per-game override wins only for its key`() {
        val settings = AppSettings(
            cpuMode = CpuMode.JIT,
            fpsLimit = 60,
            resolution = Resolution.NATIVE,
            gameOverrides = mapOf(
                "Game/Game.exe" to GameOverrides(
                    cpuMode = CpuMode.INTERPRETER,
                    fpsLimit = 30,
                    resolution = Resolution.P480,
                ),
            ),
        )

        val overridden = settings.effectiveFor("Game/Game.exe")
        assertEquals(CpuMode.INTERPRETER, overridden.cpuMode)
        assertEquals(30, overridden.fpsLimit)
        assertEquals(Resolution.P480, overridden.resolution)

        val other = settings.effectiveFor("Other/Game.exe")
        assertEquals(CpuMode.JIT, other.cpuMode)
        assertEquals(60, other.fpsLimit)
        assertEquals(Resolution.NATIVE, other.resolution)
    }

    @Test
    fun `empty override is empty`() {
        assertTrue(GameOverrides().isEmpty)
        assertFalse(GameOverrides(cpuMode = CpuMode.JIT).isEmpty)
        assertTrue(GameOverrides(cmdlineArgs = "  ").isEmpty)
        assertFalse(GameOverrides(cmdlineArgs = "-C2").isEmpty)
    }

    @Test
    fun `cmdline override wins only for its key`() {
        val settings = AppSettings(
            gameOverrides = mapOf(
                "Antz/antzextremeracing.exe" to GameOverrides(cmdlineArgs = "-C2"),
            ),
        )

        val antz = settings.effectiveFor("Antz/antzextremeracing.exe")
        assertEquals("-C2", antz.cmdlineArgs)

        // Outro jogo (ex.: Madagascar) não herda os args: vazio = sem args.
        val other = settings.effectiveFor("Game/Game.exe")
        assertEquals("", other.cmdlineArgs)

        // Sem override, o Antz usa o padrão -C2 (sem ele sai sozinho);
        // outro jogo continua sem args.
        assertEquals("-C2", AppSettings().effectiveFor("Antz/antzextremeracing.exe").cmdlineArgs)
        assertEquals("", AppSettings().effectiveFor("Game/Game.exe").cmdlineArgs)
    }

    @Test
    fun `default de args por jogo conhecido`() {
        assertEquals("-C2", AppSettings.defaultCmdlineArgs("Cfn Antz/antzextremeracing.exe"))
        assertEquals("-C2", AppSettings.defaultCmdlineArgs("Antz/antzextremeracing.exe"))
        assertEquals("", AppSettings.defaultCmdlineArgs("Game Files/Game/Game.exe"))
        assertEquals("", AppSettings.defaultCmdlineArgs(null))
        // A chave agora é a pasta do jogo ("Cfn Antz") — o padrão -C2
        // continua valendo, porque "antz" está no nome da pasta.
        assertEquals("-C2", AppSettings.defaultCmdlineArgs("Cfn Antz"))
        assertEquals("", AppSettings.defaultCmdlineArgs("Game Files"))
    }

    @Test
    fun `migrateToGroupKeys reescreve chaves exe para pasta do jogo`() {
        val settings = AppSettings(
            favorites = setOf("BATMAN/batman.exe", "Cfn Antz/antzextremeracing.exe"),
            recentGames = listOf("BATMAN/DATA/batman.exe", "Cfn Antz/antzextremeracing.exe"),
            gameOverrides = mapOf(
                "Cfn Antz/antzextremeracing.exe" to GameOverrides(cmdlineArgs = "-C2"),
            ),
            exeOverrides = mapOf("BATMAN/batman.exe" to "BATMAN/DATA/batman.exe"),
            lastExe = "Cfn Antz/antzextremeracing.exe",
        )

        val migrated = AppSettings.migrateToGroupKeys(settings)

        assertEquals(setOf("BATMAN", "Cfn Antz"), migrated.favorites)
        assertEquals(listOf("BATMAN", "Cfn Antz"), migrated.recentGames)
        assertEquals("-C2", migrated.gameOverrides["Cfn Antz"]?.cmdlineArgs)
        assertEquals("BATMAN/DATA/batman.exe", migrated.exeOverrides["BATMAN"])
        assertEquals("Cfn Antz", migrated.lastExe)
        // Idempotente: rodar de novo não muda nada.
        assertEquals(migrated, AppSettings.migrateToGroupKeys(migrated))
    }

    @Test
    fun `migrateToGroupKeys mantem primeira entrada em colisao`() {
        val settings = AppSettings(
            gameOverrides = mapOf(
                "BATMAN/batman.exe" to GameOverrides(fpsLimit = 30),
                "BATMAN/DATA/batman.exe" to GameOverrides(fpsLimit = 60),
            ),
        )
        val migrated = AppSettings.migrateToGroupKeys(settings)
        assertEquals(1, migrated.gameOverrides.size)
        assertEquals(30, migrated.gameOverrides["BATMAN"]?.fpsLimit)
    }

    @Test
    fun `native resolution follows surface and fixed resolutions do not`() {
        assertEquals(1080 to 2400, Resolution.NATIVE.toPixelSize(1080, 2400))
        assertEquals(1280 to 720, Resolution.P720.toPixelSize(1080, 2400))
        assertEquals(854 to 480, Resolution.P480.toPixelSize(0, 0))
    }

    @Test
    fun `cpu wire format is stable`() {
        assertEquals(0, CpuMode.INTERPRETER.wire)
        assertEquals(1, CpuMode.JIT.wire)
        assertEquals(CpuMode.JIT, CpuMode.fromWire(1))
        assertEquals(CpuMode.INTERPRETER, CpuMode.fromWire(0))
        assertEquals(CpuMode.JIT, CpuMode.fromId("jit"))
        assertEquals(CpuMode.INTERPRETER, CpuMode.fromId("interpreter"))
    }

    @Test
    fun `theme and resolution ids round-trip`() {
        ThemeMode.entries.forEach { assertEquals(it, ThemeMode.fromId(it.id)) }
        Resolution.entries.forEach { assertEquals(it, Resolution.fromId(it.id)) }
        assertEquals(ThemeMode.SYSTEM, ThemeMode.fromId("unknown"))
        assertEquals(Resolution.NATIVE, Resolution.fromId("unknown"))
    }
}
