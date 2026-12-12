package com.mdgemu

import android.view.InputDevice
import android.view.KeyEvent
import com.mdgemu.data.BindingTarget
import com.mdgemu.data.ControlBinding
import com.mdgemu.data.ControlElement
import com.mdgemu.data.ControlElementShape
import com.mdgemu.data.ControlElementType
import com.mdgemu.data.ControlMode
import com.mdgemu.data.ControlProfile
import com.mdgemu.ui.screens.ControlBindingCapture
import com.mdgemu.ui.screens.clampPosition
import com.mdgemu.ui.screens.defaultControlElements
import com.mdgemu.ui.screens.movedBy
import com.mdgemu.ui.screens.newControlElement
import com.mdgemu.ui.screens.snapToGrid
import com.mdgemu.ui.screens.snapped
import com.mdgemu.ui.screens.withAddedElement
import com.mdgemu.ui.screens.withDefaultElements
import com.mdgemu.ui.screens.withElement
import com.mdgemu.ui.screens.withoutElement
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Lógica pura do editor de perfis (frente 3): grade, movimento, padrão e
 * captura de ligação. Roda na JVM (src/test); o comportamento no APK é o
 * mesmo — as telas só chamam estas funções.
 */
class ControlEditorLogicTest {

    private fun element(
        id: String = "el-1",
        x: Float = 0.5f,
        y: Float = 0.5f,
    ): ControlElement = ControlElement(
        id = id,
        type = ControlElementType.BUTTON,
        shape = ControlElementShape.CIRCLE,
        x = x,
        y = y,
        scale = 1f,
        opacity = 1f,
        bindings = emptyList(),
        label = "W",
        toggle = false,
        visible = true,
    )

    private fun profile(elements: List<ControlElement> = listOf(element())): ControlProfile =
        ControlProfile(
            id = "p1",
            name = "Teste",
            mode = ControlMode.KEYBOARD,
            elements = elements,
            cursorSpeed = 1f,
        )

    // --- Grade ---------------------------------------------------------------

    @Test
    fun `snap rounds to the nearest 2 percent step`() {
        assertEquals(0.34f, snapToGrid(0.333f), 0.001f)
        assertEquals(0.32f, snapToGrid(0.325f), 0.001f)
        assertEquals(0.5f, snapToGrid(0.5f), 0.001f)
        assertEquals(0.02f, snapToGrid(0.011f), 0.001f)
    }

    @Test
    fun `snap clamps to the 0 to 1 range`() {
        assertEquals(0f, snapToGrid(0f), 0.001f)
        assertEquals(1f, snapToGrid(1f), 0.001f)
        assertEquals(0f, snapToGrid(-0.05f), 0.001f)
        assertEquals(1f, snapToGrid(1.05f), 0.001f)
    }

    @Test
    fun `clampPosition keeps values inside 0 to 1`() {
        assertEquals(0f, clampPosition(-0.1f), 0.001f)
        assertEquals(1f, clampPosition(1.2f), 0.001f)
        assertEquals(0.5f, clampPosition(0.5f), 0.001f)
    }

    @Test
    fun `movedBy shifts and clamps at the edges`() {
        val moved = element().movedBy(0.02f, -0.02f)
        assertEquals(0.52f, moved.x, 0.001f)
        assertEquals(0.48f, moved.y, 0.001f)
        assertEquals(1f, element(x = 0.99f).movedBy(0.05f, 0f).x, 0.001f)
        assertEquals(0f, element(y = 0.01f).movedBy(0f, -0.05f).y, 0.001f)
    }

    @Test
    fun `snapped puts the element on the grid`() {
        val result = element(x = 0.333f, y = 0.327f).snapped()
        assertEquals(0.34f, result.x, 0.001f)
        assertEquals(0.32f, result.y, 0.001f)
    }

    // --- Criação e helpers de perfil -----------------------------------------

    @Test
    fun `new element starts at the center with neutral values`() {
        val created = newControlElement(ControlElementType.STICK, "Analógico", id = "el-x")
        assertEquals("el-x", created.id)
        assertEquals(ControlElementType.STICK, created.type)
        assertEquals(0.5f, created.x, 0.001f)
        assertEquals(0.5f, created.y, 0.001f)
        assertEquals(1f, created.scale, 0.001f)
        assertEquals(1f, created.opacity, 0.001f)
        assertTrue(created.bindings.isEmpty())
        assertFalse(created.toggle)
        assertTrue(created.visible)
    }

    @Test
    fun `withElement replaces only the element with the same id`() {
        val updated = profile().withElement(element().copy(scale = 2f))
        assertEquals(1, updated.elements.size)
        assertEquals(2f, updated.elements.single().scale, 0.001f)
        assertEquals("p1", updated.id)
        assertEquals("Teste", updated.name)
    }

    @Test
    fun `withoutElement removes by id and keeps the rest`() {
        val two = profile(listOf(element("a"), element("b")))
        val result = two.withoutElement("a")
        assertEquals(listOf("b"), result.elements.map { it.id })
    }

    @Test
    fun `withAddedElement appends`() {
        val result = profile().withAddedElement(element("b"))
        assertEquals(listOf("el-1", "b"), result.elements.map { it.id })
    }

    // --- Padrão --------------------------------------------------------------

    @Test
    fun `keyboard default mirrors the old 20-key layout`() {
        val defaults = defaultControlElements(ControlMode.KEYBOARD)
        assertEquals(20, defaults.size)
        val w = defaults.single { it.label == "W" }
        assertEquals(0.635f, w.x, 0.001f)
        assertEquals(0.289f, w.y, 0.001f)
        assertEquals(
            listOf(ControlBinding(BindingTarget.KEYBOARD, 0x11, "W")),
            w.bindings,
        )
        val one = defaults.single { it.label == "1" }
        assertEquals(0x02, one.bindings.single().code)
    }

    @Test
    fun `gamepad default has d-pad, face buttons, sticks, shoulders and system`() {
        val defaults = defaultControlElements(ControlMode.GAMEPAD)
        assertEquals(11, defaults.size)
        val dpad = defaults.single { it.type == ControlElementType.D_PAD }
        assertEquals(4, dpad.bindings.size)
        assertTrue(
            dpad.bindings.all { it.target == BindingTarget.GAMEPAD },
        )
        val a = defaults.single { it.label == "A" }
        assertEquals(
            listOf(ControlBinding(BindingTarget.GAMEPAD, EmuInput.BUTTON_A, "A")),
            a.bindings,
        )
        val sticks = defaults.filter { it.type == ControlElementType.STICK }
        assertEquals(2, sticks.size)
        // O padrão canônico (frente 1) liga cada analógico ao seu eixo.
        assertEquals(
            listOf(ControlBinding(BindingTarget.GAMEPAD, EmuInput.STICK_LEFT, "L")),
            sticks.single { it.id == "stick-left" }.bindings,
        )
        assertEquals(
            listOf(ControlBinding(BindingTarget.GAMEPAD, EmuInput.STICK_RIGHT, "R")),
            sticks.single { it.id == "stick-right" }.bindings,
        )
    }

    @Test
    fun `withDefaultElements resets the list and keeps profile identity`() {
        val custom = profile(listOf(element("only")))
        val reset = custom.withDefaultElements()
        assertEquals(20, reset.elements.size)
        assertEquals("p1", reset.id)
        assertEquals("Teste", reset.name)
        assertEquals(ControlMode.KEYBOARD, reset.mode)
        assertEquals(1f, reset.cursorSpeed, 0.001f)
    }

    // --- Captura de ligação --------------------------------------------------

    @Test
    fun `keyboard letter captures as a keyboard binding`() {
        assertEquals(
            ControlBinding(BindingTarget.KEYBOARD, 0x1E, "A"),
            ControlBindingCapture.capture(KeyEvent.KEYCODE_A, InputDevice.SOURCE_KEYBOARD),
        )
    }

    @Test
    fun `space and arrows capture with the catalog labels`() {
        assertEquals(
            ControlBinding(BindingTarget.KEYBOARD, 0x39, "SPACE"),
            ControlBindingCapture.capture(KeyEvent.KEYCODE_SPACE, InputDevice.SOURCE_KEYBOARD),
        )
        assertEquals(
            ControlBinding(BindingTarget.KEYBOARD, 0xC8, "↑"),
            ControlBindingCapture.capture(KeyEvent.KEYCODE_DPAD_UP, InputDevice.SOURCE_KEYBOARD),
        )
        assertEquals(
            ControlBinding(BindingTarget.KEYBOARD, 0x3B, "F1"),
            ControlBindingCapture.capture(KeyEvent.KEYCODE_F1, InputDevice.SOURCE_KEYBOARD),
        )
        assertEquals(
            ControlBinding(BindingTarget.KEYBOARD, 0x2A, "Shift"),
            ControlBindingCapture.capture(KeyEvent.KEYCODE_SHIFT_LEFT, InputDevice.SOURCE_KEYBOARD),
        )
    }

    @Test
    fun `gamepad d-pad captures as a gamepad binding by source`() {
        assertEquals(
            ControlBinding(BindingTarget.GAMEPAD, EmuInput.DPAD_UP, "↑"),
            ControlBindingCapture.capture(KeyEvent.KEYCODE_DPAD_UP, InputDevice.SOURCE_GAMEPAD),
        )
        assertEquals(
            ControlBinding(BindingTarget.GAMEPAD, EmuInput.BUTTON_A, "A"),
            ControlBindingCapture.capture(KeyEvent.KEYCODE_BUTTON_A, InputDevice.SOURCE_GAMEPAD),
        )
        assertEquals(
            ControlBinding(BindingTarget.GAMEPAD, EmuInput.START, "Start"),
            ControlBindingCapture.capture(KeyEvent.KEYCODE_BUTTON_START, InputDevice.SOURCE_JOYSTICK),
        )
    }

    @Test
    fun `gamepad button on a keyboard source still captures as gamepad`() {
        assertEquals(
            ControlBinding(BindingTarget.GAMEPAD, EmuInput.BUTTON_B, "B"),
            ControlBindingCapture.capture(KeyEvent.KEYCODE_BUTTON_B, InputDevice.SOURCE_KEYBOARD),
        )
    }

    @Test
    fun `unicode char covers keys outside the table`() {
        assertEquals(
            ControlBinding(BindingTarget.KEYBOARD, 0x2D, "X"),
            ControlBindingCapture.capture(
                KeyEvent.KEYCODE_UNKNOWN,
                InputDevice.SOURCE_KEYBOARD,
                'x'.code,
            ),
        )
        assertEquals(
            ControlBinding(BindingTarget.KEYBOARD, 0x0C, "-"),
            ControlBindingCapture.capture(
                KeyEvent.KEYCODE_UNKNOWN,
                InputDevice.SOURCE_KEYBOARD,
                '-'.code,
            ),
        )
    }

    @Test
    fun `system keys and unknown keys capture nothing`() {
        assertNull(
            ControlBindingCapture.capture(KeyEvent.KEYCODE_BACK, InputDevice.SOURCE_KEYBOARD),
        )
        assertNull(
            ControlBindingCapture.capture(KeyEvent.KEYCODE_VOLUME_UP, InputDevice.SOURCE_KEYBOARD),
        )
        assertNull(
            ControlBindingCapture.capture(KeyEvent.KEYCODE_HOME, InputDevice.SOURCE_KEYBOARD),
        )
        assertNull(
            ControlBindingCapture.capture(KeyEvent.KEYCODE_UNKNOWN, InputDevice.SOURCE_KEYBOARD, 0),
        )
        assertNull(
            ControlBindingCapture.capture(KeyEvent.KEYCODE_CAMERA, InputDevice.SOURCE_KEYBOARD),
        )
    }

    @Test
    fun `gamepad labels cover every mapped control`() {
        assertEquals("A", ControlBindingCapture.gamepadBindingLabel(EmuInput.BUTTON_A))
        assertEquals("B", ControlBindingCapture.gamepadBindingLabel(EmuInput.BUTTON_B))
        assertEquals("X", ControlBindingCapture.gamepadBindingLabel(EmuInput.BUTTON_X))
        assertEquals("Y", ControlBindingCapture.gamepadBindingLabel(EmuInput.BUTTON_Y))
        assertEquals("Start", ControlBindingCapture.gamepadBindingLabel(EmuInput.START))
        assertEquals("Select", ControlBindingCapture.gamepadBindingLabel(EmuInput.SELECT))
        assertEquals("L", ControlBindingCapture.gamepadBindingLabel(EmuInput.SHOULDER_L))
        assertEquals("R", ControlBindingCapture.gamepadBindingLabel(EmuInput.SHOULDER_R))
        assertEquals("↑", ControlBindingCapture.gamepadBindingLabel(EmuInput.DPAD_UP))
        assertEquals("↓", ControlBindingCapture.gamepadBindingLabel(EmuInput.DPAD_DOWN))
        assertEquals("←", ControlBindingCapture.gamepadBindingLabel(EmuInput.DPAD_LEFT))
        assertEquals("→", ControlBindingCapture.gamepadBindingLabel(EmuInput.DPAD_RIGHT))
    }
}
