package com.mdgemu

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Test

/**
 * Testes de unidade da chave estável do [GameEntry] (Kotlin puro, roda na
 * JVM). Cobre o caso real: uma pasta com um jogo de `.exe` e um ISO jogável
 * (ou dois discos) gerava duas entradas com a mesma chave — favoritos e
 * recentes se confundiam e o LazyVerticalGrid recebia chaves duplicadas.
 */
class GameEntryKeyTest {

    @Test
    fun `jogo de exe usa a pasta como chave (compatível com favoritos salvos)`() {
        val entry = GameEntry(
            name = "Madagascar",
            relativeExe = "Game Files/Game/Game.exe",
        )
        assertEquals("Game Files", entry.key)
        assertEquals("Game Files", entry.groupKey)
    }

    @Test
    fun `iso jogável na mesma pasta do jogo de exe tem chave própria`() {
        val exeGame = GameEntry(
            name = "Madagascar",
            relativeExe = "Games/Madagascar/game.exe",
        )
        val isoGame = GameEntry(
            name = "Antz",
            relativeExe = "Games/Antz.iso",
            executables = listOf("Games/Antz.iso"),
            keyOverride = "Games/Antz.iso",
        )
        assertEquals("Games", exeGame.key)
        assertEquals("Games/Antz.iso", isoGame.key)
        assertNotEquals(exeGame.key, isoGame.key)
    }

    @Test
    fun `dois discos jogáveis na mesma pasta têm chaves distintas`() {
        val isoA = GameEntry(
            name = "Disco A",
            relativeExe = "Games/A.iso",
            keyOverride = "Games/A.iso",
        )
        val isoB = GameEntry(
            name = "Disco B",
            relativeExe = "Games/B.iso",
            keyOverride = "Games/B.iso",
        )
        assertNotEquals(isoA.key, isoB.key)
    }

    @Test
    fun `trocar o exe mantém a chave (favoritos e overrides não se perdem)`() {
        val entry = GameEntry(
            name = "Batman",
            relativeExe = "BATMAN/batman.exe",
            executables = listOf("BATMAN/batman.exe", "BATMAN/DATA/batman.exe"),
        )
        assertEquals("BATMAN", entry.withExecutable("BATMAN/DATA/batman.exe").key)
        val iso = GameEntry(
            name = "Antz",
            relativeExe = "Games/Antz.iso",
            keyOverride = "Games/Antz.iso",
        )
        assertEquals("Games/Antz.iso", iso.copy(name = "Antz 2").key)
    }
}
