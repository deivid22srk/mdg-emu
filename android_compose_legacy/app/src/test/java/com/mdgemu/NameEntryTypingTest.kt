package com.mdgemu

import com.mdgemu.data.Dik
import com.mdgemu.ui.screens.NAME_KEY_HOLD_MS
import com.mdgemu.ui.screens.NameTypeStep
import com.mdgemu.ui.screens.nameTypeSteps
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Regressão do bug "hail" → "A"/"AH" no diálogo de nome do Batman.
 * Medido headless (tela "PLEASE ENTER NAME"): a tecla só é registrada se ficar
 * pressionada por ~4 frames — hold de ~2 frames registrou 0 de 4 letras, ~3
 * frames registrou 1 de 4, ~4 frames registrou 4 de 4 ("HAIL"). Os 60 ms antigos
 * (~2 frames a 35 FPS) perdiam a maioria das teclas.
 */
class NameEntryTypingTest {

    @Test
    fun `each key is held long enough for the name screen to register it`() {
        // Limiar medido: ~4 frames; a 30 FPS, 4 frames = 133 ms. 180 ms dá folga.
        assertTrue(NAME_KEY_HOLD_MS >= 150)
        val steps = nameTypeSteps("hail", false)
        val downs = steps.filter { it.pressed && it.dik != Dik.LSHIFT }
        assertEquals(listOf(0x23, 0x1E, 0x17, 0x26), downs.map { it.dik })
        assertTrue(downs.all { it.delayAfterMs >= 150 })
    }

    @Test
    fun `typing hail produces down-up pairs in order with a gap between keys`() {
        assertEquals(
            listOf(
                NameTypeStep(0x23, true, 180),
                NameTypeStep(0x23, false, 60),
                NameTypeStep(0x1E, true, 180),
                NameTypeStep(0x1E, false, 60),
                NameTypeStep(0x17, true, 180),
                NameTypeStep(0x17, false, 60),
                NameTypeStep(0x26, true, 180),
                NameTypeStep(0x26, false, 60),
            ),
            nameTypeSteps("hail", false),
        )
    }

    @Test
    fun `uppercase uses shift around the key only`() {
        assertEquals(
            listOf(
                NameTypeStep(Dik.LSHIFT, true, 0),
                NameTypeStep(0x23, true, 180),
                NameTypeStep(0x23, false, 0),
                NameTypeStep(Dik.LSHIFT, false, 60),
            ),
            nameTypeSteps("H", false),
        )
    }

    @Test
    fun `confirmEnter appends a held RETURN at the end`() {
        assertEquals(
            listOf(
                NameTypeStep(0x1E, true, 180),
                NameTypeStep(0x1E, false, 60),
                NameTypeStep(Dik.RETURN, true, 180),
                NameTypeStep(Dik.RETURN, false, 0),
            ),
            nameTypeSteps("a", true),
        )
    }

    @Test
    fun `unknown chars are skipped`() {
        assertEquals(emptyList<NameTypeStep>(), nameTypeSteps("€", false))
        assertEquals(4, nameTypeSteps("a€b", false).size)
    }
}
