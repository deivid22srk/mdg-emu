package com.mdgemu

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Testes de unidade do resultado estruturado de save state (Kotlin puro). */
class SaveSlotsTest {

    @Test
    fun `parseNativeSaveResult separa os cinco campos`() {
        val raw = "7\u001fok\u001fload\u001f/data/saves/game-slot2.mgst\u001f"
        val result = parseNativeSaveResult(raw)
        assertNotNull(result)
        assertEquals(7L, result!!.seq)
        assertEquals("ok", result.state)
        assertEquals("load", result.op)
        assertEquals("/data/saves/game-slot2.mgst", result.path)
        assertEquals("", result.detail)
        assertTrue(result.isOk)
        assertTrue(result.isTerminal)
    }

    @Test
    fun `parseNativeSaveResult aceita detalhe de erro`() {
        val result = parseNativeSaveResult("9\u001ferror\u001fsave\u001f/x.mgst\u001fdisco cheio")
        assertNotNull(result)
        assertEquals("disco cheio", result!!.detail)
        assertFalse(result.isOk)
        assertTrue(result.isTerminal)
    }

    @Test
    fun `parseNativeSaveResult pending nao e terminal`() {
        val result = parseNativeSaveResult("1\u001fpending\u001fsave\u001f/x.mgst\u001f")
        assertNotNull(result)
        assertFalse(result!!.isTerminal)
    }

    @Test
    fun `parseNativeSaveResult ignora vazio ou malformado`() {
        assertNull(parseNativeSaveResult(""))
        assertNull(parseNativeSaveResult("sem separadores"))
        assertNull(parseNativeSaveResult("abc\u001fok\u001fsave\u001f/x"))
    }
}
