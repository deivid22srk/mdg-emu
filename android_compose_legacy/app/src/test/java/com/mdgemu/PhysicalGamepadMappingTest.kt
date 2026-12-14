package com.mdgemu

import android.view.KeyEvent
import android.view.MotionEvent
import com.mdgemu.data.PhysicalGamepadMapping
import com.mdgemu.ui.screens.gamepadOverlayVisible
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Mapeamento do controle físico, roteamento por dispositivo e auto-hide do
 * overlay — tudo função pura, testável em unidade (sem framework). A
 * serialização JSON do mapa vive em teste instrumentado
 * ([PhysicalGamepadMappingInstrumentedTest]): `org.json` é stub no
 * `testDebugUnitTest` e só funciona de verdade no aparelho/CI.
 */
class PhysicalGamepadMappingTest {

    // --- Mapeamento padrão = o de hoje --------------------------------------

    @Test
    fun `default mapping is today's mapping`() {
        val mapping = PhysicalGamepadMapping.default()
        assertEquals(EmuInput.BUTTON_A, mapping.controlFor(KeyEvent.KEYCODE_BUTTON_A))
        assertEquals(EmuInput.BUTTON_B, mapping.controlFor(KeyEvent.KEYCODE_BUTTON_B))
        assertEquals(EmuInput.BUTTON_X, mapping.controlFor(KeyEvent.KEYCODE_BUTTON_X))
        assertEquals(EmuInput.BUTTON_Y, mapping.controlFor(KeyEvent.KEYCODE_BUTTON_Y))
        assertEquals(EmuInput.DPAD_UP, mapping.controlFor(KeyEvent.KEYCODE_DPAD_UP))
        assertEquals(EmuInput.DPAD_DOWN, mapping.controlFor(KeyEvent.KEYCODE_DPAD_DOWN))
        assertEquals(EmuInput.DPAD_LEFT, mapping.controlFor(KeyEvent.KEYCODE_DPAD_LEFT))
        assertEquals(EmuInput.DPAD_RIGHT, mapping.controlFor(KeyEvent.KEYCODE_DPAD_RIGHT))
        assertEquals(EmuInput.START, mapping.controlFor(KeyEvent.KEYCODE_BUTTON_START))
        assertEquals(EmuInput.SELECT, mapping.controlFor(KeyEvent.KEYCODE_BUTTON_SELECT))
        assertEquals(EmuInput.SHOULDER_L, mapping.controlFor(KeyEvent.KEYCODE_BUTTON_L1))
        assertEquals(EmuInput.SHOULDER_R, mapping.controlFor(KeyEvent.KEYCODE_BUTTON_R1))
        assertNull(mapping.controlFor(KeyEvent.KEYCODE_BUTTON_L2))
        assertNull(mapping.controlFor(KeyEvent.KEYCODE_ENTER))
    }

    @Test
    fun `default sticks are X-Y and Z-RZ`() {
        val mapping = PhysicalGamepadMapping.default()
        assertEquals(
            MotionEvent.AXIS_X to MotionEvent.AXIS_Y,
            mapping.stickAxes(EmuInput.STICK_LEFT),
        )
        assertEquals(
            MotionEvent.AXIS_Z to MotionEvent.AXIS_RZ,
            mapping.stickAxes(EmuInput.STICK_RIGHT),
        )
    }

    @Test
    fun `GamepadInput controlFor without a map keeps the old behavior`() {
        assertEquals(EmuInput.BUTTON_A, GamepadInput.controlFor(KeyEvent.KEYCODE_BUTTON_A))
        assertNull(GamepadInput.controlFor(KeyEvent.KEYCODE_BUTTON_L2))
    }

    // --- Captura de botão -----------------------------------------------------

    @Test
    fun `binding a button moves it to the new action`() {
        // Trocar A/B (layout invertido): X físico vira A, A físico vira B.
        val mapping = PhysicalGamepadMapping.default()
            .withButton(EmuInput.BUTTON_A, KeyEvent.KEYCODE_BUTTON_X)
        assertEquals(EmuInput.BUTTON_A, mapping.controlFor(KeyEvent.KEYCODE_BUTTON_X))
        // O X antigo perdeu o vínculo — o mesmo botão não dispara duas ações.
        assertNull(mapping.controlFor(KeyEvent.KEYCODE_BUTTON_A))
        assertFalse(mapping.isDefault)
    }

    @Test
    fun `binding an unmapped key adds it without touching the rest`() {
        val mapping = PhysicalGamepadMapping.default()
            .withButton(EmuInput.SHOULDER_L, KeyEvent.KEYCODE_BUTTON_L2)
        assertEquals(EmuInput.SHOULDER_L, mapping.controlFor(KeyEvent.KEYCODE_BUTTON_L2))
        assertNull(mapping.controlFor(KeyEvent.KEYCODE_BUTTON_L1))
        assertEquals(EmuInput.BUTTON_A, mapping.controlFor(KeyEvent.KEYCODE_BUTTON_A))
    }

    @Test
    fun `default mapping reports itself as default`() {
        assertTrue(PhysicalGamepadMapping.default().isDefault)
    }

    // --- Captura de eixo -------------------------------------------------------

    @Test
    fun `binding one stick axis leaves the other of the pair alone`() {
        val mapping = PhysicalGamepadMapping.default()
            .withStickAxis(EmuInput.STICK_LEFT, 0, MotionEvent.AXIS_Z)
        assertEquals(
            MotionEvent.AXIS_Z to MotionEvent.AXIS_Y,
            mapping.stickAxes(EmuInput.STICK_LEFT),
        )
        assertEquals(
            MotionEvent.AXIS_Z to MotionEvent.AXIS_RZ,
            mapping.stickAxes(EmuInput.STICK_RIGHT),
        )
        assertFalse(mapping.isDefault)
    }

    @Test
    fun `unknown stick falls back to the left default axes`() {
        assertEquals(
            MotionEvent.AXIS_X to MotionEvent.AXIS_Y,
            PhysicalGamepadMapping.default().stickAxes(99),
        )
    }

    // --- Eixo dominante (captura e teste de entrada) ---------------------------

    @Test
    fun `dominant axis is the largest above threshold`() {
        val values = mapOf(
            MotionEvent.AXIS_X to 0.3f,
            MotionEvent.AXIS_Y to -0.8f,
            MotionEvent.AXIS_Z to 0.6f,
        )
        assertEquals(MotionEvent.AXIS_Y, GamepadInput.dominantAxis(values))
    }

    @Test
    fun `dominant axis is null when nothing passes the threshold`() {
        val values = mapOf(
            MotionEvent.AXIS_X to 0.49f,
            MotionEvent.AXIS_Y to -0.2f,
        )
        assertNull(GamepadInput.dominantAxis(values))
        assertNull(GamepadInput.dominantAxis(emptyMap()))
    }

    @Test
    fun `dominant axis respects a custom threshold`() {
        val values = mapOf(MotionEvent.AXIS_X to 0.3f)
        assertEquals(MotionEvent.AXIS_X, GamepadInput.dominantAxis(values, 0.2f))
        assertNull(GamepadInput.dominantAxis(values, 0.5f))
    }

    // --- Rótulos ---------------------------------------------------------------

    @Test
    fun `key and axis labels are short and human`() {
        assertEquals("Botão A", GamepadInput.keyLabel(KeyEvent.KEYCODE_BUTTON_A))
        assertEquals("D-pad cima", GamepadInput.keyLabel(KeyEvent.KEYCODE_DPAD_UP))
        assertEquals("L1", GamepadInput.keyLabel(KeyEvent.KEYCODE_BUTTON_L1))
        assertEquals("X", GamepadInput.axisLabel(MotionEvent.AXIS_X))
        assertEquals("RZ", GamepadInput.axisLabel(MotionEvent.AXIS_RZ))
        assertEquals("Gatilho L", GamepadInput.axisLabel(MotionEvent.AXIS_LTRIGGER))
        assertEquals("Tecla 12345", GamepadInput.keyLabel(12345))
        assertEquals("Eixo 12345", GamepadInput.axisLabel(12345))
    }

    // --- Controle ativo ---------------------------------------------------------

    @Test
    fun `any device counts when no active device is selected`() {
        assertTrue(GamepadInput.isActiveDevice(7, -1))
        assertTrue(GamepadInput.isActiveDevice(-1, -1))
    }

    @Test
    fun `only the selected device counts when one is selected`() {
        assertTrue(GamepadInput.isActiveDevice(7, 7))
        assertFalse(GamepadInput.isActiveDevice(8, 7))
        // Origem desconhecida (-1) continua valendo: eventos sintéticos
        // não têm tecla de gamepad mapeada e não chegam ao guest por aqui.
        assertTrue(GamepadInput.isActiveDevice(-1, 7))
    }

    @Test
    fun `guest routing ignores events from the non-active gamepad`() {
        assertFalse(
            GamepadInput.routeToGuest(
                gamepadEnabled = true,
                gameRunning = true,
                uiCapture = false,
                deviceId = 8,
                activeDeviceId = 7,
            ),
        )
        assertTrue(
            GamepadInput.routeToGuest(
                gamepadEnabled = true,
                gameRunning = true,
                uiCapture = false,
                deviceId = 7,
                activeDeviceId = 7,
            ),
        )
    }

    // --- Auto-hide do overlay virtual -------------------------------------------

    @Test
    fun `overlay shows with no gamepad and hides with any connected one`() {
        assertTrue(
            gamepadOverlayVisible(
                touchControlsEnabled = true,
                controlMode = com.mdgemu.data.ControlMode.GAMEPAD,
                physicalGamepadConnected = false,
                gamepadEnabled = true,
            ),
        )
        assertFalse(
            gamepadOverlayVisible(
                touchControlsEnabled = true,
                controlMode = com.mdgemu.data.ControlMode.GAMEPAD,
                physicalGamepadConnected = true,
                gamepadEnabled = true,
            ),
        )
    }

    @Test
    fun `overlay stays when the physical gamepad is disabled`() {
        // Com o pad desligado o overlay sumir deixaria o usuário sem
        // nenhuma entrada: o auto-hide só vale com o pad habilitado.
        assertTrue(
            gamepadOverlayVisible(
                touchControlsEnabled = true,
                controlMode = com.mdgemu.data.ControlMode.GAMEPAD,
                physicalGamepadConnected = true,
                gamepadEnabled = false,
            ),
        )
    }

    @Test
    fun `overlay never shows with touch controls off or in keyboard mode`() {
        assertFalse(
            gamepadOverlayVisible(
                touchControlsEnabled = false,
                controlMode = com.mdgemu.data.ControlMode.GAMEPAD,
                physicalGamepadConnected = false,
                gamepadEnabled = true,
            ),
        )
        // Teclado virtual fica sempre: o gamepad físico não digita.
        assertFalse(
            gamepadOverlayVisible(
                touchControlsEnabled = true,
                controlMode = com.mdgemu.data.ControlMode.KEYBOARD,
                physicalGamepadConnected = true,
                gamepadEnabled = true,
            ),
        )
        // Teclado-como-gamepad some com o controle, como o gamepad.
        assertFalse(
            gamepadOverlayVisible(
                touchControlsEnabled = true,
                controlMode = com.mdgemu.data.ControlMode.KEYBOARD_AS_GAMEPAD,
                physicalGamepadConnected = true,
                gamepadEnabled = true,
            ),
        )
    }
}
