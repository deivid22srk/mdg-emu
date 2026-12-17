package com.mdgemu.screens

import com.mdgemu.data.ControlMode
import com.mdgemu.data.ControlProfile
import com.mdgemu.ui.screens.ControlHistory
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ControlHistoryTest {
    private fun profile(name: String) =
        ControlProfile(id = "p", name = name, mode = ControlMode.GAMEPAD, elements = emptyList())

    @Test
    fun desfaz_e_refaz_25_passos() {
        val h = ControlHistory()
        var p = profile("v0")
        repeat(25) { i -> h.record(p); p = p.copy(name = "v${i + 1}") }
        assertEquals("v25", p.name)
        repeat(25) { i ->
            val prev = h.undo(p)!!
            assertEquals("v${24 - i}", prev.name)
            p = prev
        }
        assertFalse(h.canUndo())
        assertTrue(h.canRedo())
        assertNull(h.undo(p))
        repeat(25) { i -> p = h.redo(p)!!; assertEquals("v${i + 1}", p.name) }
        assertFalse(h.canRedo())
        assertNull(h.redo(p))
    }

    @Test
    fun limite_de_50_passos_e_respeitado() {
        val h = ControlHistory(limit = 50)
        var p = profile("v0")
        repeat(60) { h.record(p); p = p.copy(name = p.name + ".") }
        var n = 0
        while (h.canUndo()) { p = h.undo(p)!!; n++ }
        assertEquals(50, n)
    }

    @Test
    fun mutacao_nova_descarta_o_redo() {
        val h = ControlHistory()
        var p = profile("a")
        h.record(p); p = p.copy(name = "b")
        h.record(p); p = p.copy(name = "c")
        p = h.undo(p)!!
        h.record(p); p = p.copy(name = "x")
        assertFalse(h.canRedo())
    }
}
