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
