package com.mdgemu

import com.mdgemu.ui.screens.unsupportedNameChars
import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * Regressão do descarte silencioso no diálogo de nome (GameScreen.kt):
 * caracteres sem tecla no guest (ex.: ã, €) sumiam na digitação e o nome
 * que chegava ao jogo era diferente do que o usuário escreveu, sem nenhum
 * aviso. [unsupportedNameChars] alimenta o supportingText do campo.
 */
class NameEntryUnsupportedCharsTest {

    @Test
    fun `plain ascii names have no unsupported chars`() {
        assertEquals("", unsupportedNameChars("hail"))
        assertEquals("", unsupportedNameChars("HAIL 123"))
        assertEquals("", unsupportedNameChars("a-b_c.d!"))
    }

    @Test
    fun `accented letters are unsupported`() {
        assertEquals("ã", unsupportedNameChars("João"))
        assertEquals("ç, ã", unsupportedNameChars("Coração"))
    }

    @Test
    fun `symbols outside the guest map are unsupported`() {
        assertEquals("€", unsupportedNameChars("a€b"))
        assertEquals("€", unsupportedNameChars("€"))
    }

    @Test
    fun `unsupported chars are distinct and in order of appearance`() {
        assertEquals("ã, €", unsupportedNameChars("ã€ã€"))
        assertEquals("", unsupportedNameChars(""))
    }
}
