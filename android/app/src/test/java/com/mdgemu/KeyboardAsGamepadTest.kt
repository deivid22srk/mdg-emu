package com.mdgemu

import com.mdgemu.data.ControlMode
import com.mdgemu.data.StickDirection
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.sqrt

class KeyboardAsGamepadTest {

    @Test
    fun `mode id round-trips`() {
        assertEquals(
            ControlMode.KEYBOARD_AS_GAMEPAD,
            ControlMode.fromId("keyboard_as_gamepad"),
        )
        assertEquals("keyboard_as_gamepad", ControlMode.KEYBOARD_AS_GAMEPAD.id)
    }

    @Test
    fun `keys have unique DIKs inside the screen`() {
        val diks = KEYBOARD_AS_GAMEPAD_KEYS.map { it.dik }
        assertEquals(diks.size, diks.toSet().size)
        assertTrue(KEYBOARD_AS_GAMEPAD_KEYS.all { it.x in 0f..1f && it.y in 0f..1f })
        assertEquals(KEYBOARD_AS_GAMEPAD_KEYS.size, KEYBOARD_AS_GAMEPAD_KEYS_BY_DIK.size)
    }

    @Test
    fun `axis is digital per direction`() {
        assertEquals(0f to 0f, keyboardAsGamepadAxis(emptySet()))
        assertEquals(0f to -1f, keyboardAsGamepadAxis(setOf(StickDirection.UP)))
        assertEquals(-1f to 0f, keyboardAsGamepadAxis(setOf(StickDirection.LEFT)))
        assertEquals(1f to 0f, keyboardAsGamepadAxis(setOf(StickDirection.RIGHT)))
        assertEquals(0f to 1f, keyboardAsGamepadAxis(setOf(StickDirection.DOWN)))
    }

    @Test
    fun `axis diagonals are normalized and opposites cancel`() {
        val (x, y) = keyboardAsGamepadAxis(setOf(StickDirection.UP, StickDirection.RIGHT))
        assertEquals(1f / sqrt(2f), x, 0.0001f)
        assertEquals(-1f / sqrt(2f), y, 0.0001f)
        assertEquals(
            0f to 0f,
            keyboardAsGamepadAxis(setOf(StickDirection.UP, StickDirection.DOWN)),
        )
    }
}
