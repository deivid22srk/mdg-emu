package com.mdgemu

import com.mdgemu.GameGrouping.ExeInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Testes de unidade do agrupamento por jogo (Kotlin puro, roda na JVM).
 * Cobre o caso real do usuário: a pasta BATMAN com vários `.exe`
 * (BATMAN.exe, DATA/batman.exe, DIRECTX8/dx8eng.exe) vira UM jogo.
 */
class GameGroupingTest {

    @Test
    fun `groupKeyOf usa a pasta do jogo`() {
        assertEquals("BATMAN", GameGrouping.groupKeyOf("BATMAN/DATA/batman.exe"))
        assertEquals("Game Files", GameGrouping.groupKeyOf("Game Files/Game/Game.exe"))
        assertEquals("Cfn Antz", GameGrouping.groupKeyOf("Cfn Antz/antzextremeracing.exe"))
        // .exe solto na raiz é um jogo próprio.
        assertEquals("game.exe", GameGrouping.groupKeyOf("game.exe"))
    }

    @Test
    fun `isExcludedExe esconde instaladores por nome`() {
        assertTrue(GameGrouping.isExcludedExe("setup.exe", listOf("BATMAN")))
        assertTrue(GameGrouping.isExcludedExe("dx80eng.exe", listOf("BATMAN", "DIRECTX8")))
        assertTrue(GameGrouping.isExcludedExe("dx8eng.exe", listOf("BATMAN", "DIRECTX8")))
        assertTrue(GameGrouping.isExcludedExe("dxdiag.exe", listOf("BATMAN")))
        assertTrue(GameGrouping.isExcludedExe("uninstall.exe", listOf("BATMAN")))
        assertTrue(GameGrouping.isExcludedExe("launch.exe", listOf("Cfn Antz")))
        assertTrue(GameGrouping.isExcludedExe("cabpack.exe", listOf("BATMAN")))
        assertTrue(GameGrouping.isExcludedExe("vcredist_x86.exe", listOf("BATMAN")))
        // Nomes de jogos não são excluídos — nem "index.exe" (contém "dx",
        // mas não "dx8"/"dx9") nem "update" parcial.
        assertFalse(GameGrouping.isExcludedExe("index.exe", listOf("BATMAN")))
        assertFalse(GameGrouping.isExcludedExe("batman.exe", listOf("BATMAN")))
        assertFalse(GameGrouping.isExcludedExe("game.exe", listOf("Game Files", "Game")))
        assertFalse(GameGrouping.isExcludedExe("antzextremeracing.exe", listOf("Cfn Antz")))
    }

    @Test
    fun `isExcludedExe esconde exes em subpastas de instalador`() {
        // O "DirectX cabpack for eng" do screenshot: qualquer .exe dentro
        // de uma pasta DirectX não é jogo, mesmo que o nome não denuncie.
        assertTrue(GameGrouping.isExcludedExe("engine.exe", listOf("BATMAN", "DIRECTX8")))
        assertTrue(GameGrouping.isExcludedExe("engine.exe", listOf("BATMAN", "DirectX 9")))
        assertTrue(GameGrouping.isExcludedExe("engine.exe", listOf("BATMAN", "redist")))
        assertTrue(GameGrouping.isExcludedExe("engine.exe", listOf("BATMAN", "setup")))
        // A pasta do jogo em si nunca exclui — um jogo pode se chamar "Setup".
        assertFalse(GameGrouping.isExcludedExe("game.exe", listOf("Setup")))
        assertFalse(GameGrouping.isExcludedExe("batman.exe", listOf("BATMAN", "DATA")))
    }

    @Test
    fun `selectDefaultExe prefere o exe com o nome da pasta`() {
        val exes = listOf(
            ExeInfo("BATMAN/DATA/batman2.exe", "batman2.exe", 50_000_000),
            ExeInfo("BATMAN/batman.exe", "batman.exe", 1_000_000),
        )
        assertEquals("BATMAN/batman.exe", GameGrouping.selectDefaultExe(exes).relativePath)
    }

    @Test
    fun `selectDefaultExe casa com a pasta imediata (Madagascar)`() {
        val exes = listOf(
            ExeInfo("Game Files/Data/data.exe", "data.exe", 50_000_000),
            ExeInfo("Game Files/Game/Game.exe", "Game.exe", 1_000_000),
        )
        assertEquals("Game Files/Game/Game.exe", GameGrouping.selectDefaultExe(exes).relativePath)
    }

    @Test
    fun `selectDefaultExe sem nome igual usa o maior exe`() {
        val exes = listOf(
            ExeInfo("Cfn Antz/small.exe", "small.exe", 100_000),
            ExeInfo("Cfn Antz/antzextremeracing.exe", "antzextremeracing.exe", 3_080_192),
        )
        assertEquals(
            "Cfn Antz/antzextremeracing.exe",
            GameGrouping.selectDefaultExe(exes).relativePath,
        )
    }

    @Test
    fun `selectDefaultExe desempata por nome (deterministico)`() {
        val exes = listOf(
            ExeInfo("Game/b.exe", "b.exe", 1000),
            ExeInfo("Game/a.exe", "a.exe", 1000),
        )
        assertEquals("Game/a.exe", GameGrouping.selectDefaultExe(exes).relativePath)
    }

    @Test
    fun `GameEntry key is the group key and survives exe switches`() {
        val entry = GameEntry(
            name = "Batman",
            relativeExe = "BATMAN/batman.exe",
            executables = listOf("BATMAN/batman.exe", "BATMAN/DATA/batman.exe"),
        )
        assertEquals("BATMAN", entry.groupKey)
        assertEquals("BATMAN", entry.key)
        // Trocar o executável não muda a identidade do jogo: favoritos,
        // recentes e overrides continuam valendo.
        val switched = entry.withExecutable("BATMAN/DATA/batman.exe")
        assertEquals("BATMAN/DATA/batman.exe", switched.relativeExe)
        assertEquals("BATMAN", switched.key)
        assertEquals("Batman", switched.name)
    }

    @Test
    fun `GameEntry without executables list has just the selected exe`() {
        val entry = GameEntry(name = "Solo", relativeExe = "solo.exe")
        assertEquals(listOf("solo.exe"), entry.allExecutables)
        assertEquals("solo.exe", entry.key)
    }

    @Test
    fun `groupExecutables agrupa a pasta BATMAN em um jogo`() {
        val exes = listOf(
            ExeInfo("BATMAN/batman.exe", "batman.exe", 1_000_000),
            ExeInfo("BATMAN/DATA/batman.exe", "batman.exe", 2_000_000),
            ExeInfo("Cfn Antz/antzextremeracing.exe", "antzextremeracing.exe", 3_080_192),
            ExeInfo("solo.exe", "solo.exe", 500_000),
        )
        val groups = GameGrouping.groupExecutables(exes)
        assertEquals(3, groups.size)
        val batman = groups.first { it.first().relativePath.startsWith("BATMAN/") }
        assertEquals(2, batman.size)
        // Padrão primeiro: o exe com o nome da pasta.
        assertEquals("BATMAN/batman.exe", batman.first().relativePath)
        assertEquals("BATMAN/DATA/batman.exe", batman[1].relativePath)
        val antz = groups.first { it.first().relativePath.startsWith("Cfn Antz/") }
        assertEquals(1, antz.size)
        val solo = groups.first { it.first().relativePath == "solo.exe" }
        assertEquals(1, solo.size)
    }
}
