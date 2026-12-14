package com.mdgemu

import android.view.KeyEvent
import android.view.MotionEvent
import com.mdgemu.data.PhysicalGamepadMapping
import com.mdgemu.data.decodePhysicalGamepadMapping
import com.mdgemu.data.encodePhysicalGamepadMapping
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Serialização do mapeamento do controle físico (DataStore guarda o JSON).
 * Vive em androidTest porque `org.json` é stub no `testDebugUnitTest` e
 * só funciona de verdade no aparelho/CI. A lógica do mapa em si é
 * unidade ([PhysicalGamepadMappingTest]).
 *
 * Roda no CI (androidTest); não dá para rodar aqui (sem JDK/SDK local).
 */
class PhysicalGamepadMappingInstrumentedTest {

    @Test
    fun roundTripKeepsButtonsAndSticks() {
        val mapping = PhysicalGamepadMapping.default()
            .withButton(EmuInput.BUTTON_A, KeyEvent.KEYCODE_BUTTON_X)
            .withStickAxis(EmuInput.STICK_RIGHT, 1, MotionEvent.AXIS_Y)

        val decoded = decodePhysicalGamepadMapping(encodePhysicalGamepadMapping(mapping))

        assertEquals(mapping, decoded)
        assertEquals(EmuInput.BUTTON_A, decoded.controlFor(KeyEvent.KEYCODE_BUTTON_X))
        assertEquals(
            MotionEvent.AXIS_Z to MotionEvent.AXIS_Y,
            decoded.stickAxes(EmuInput.STICK_RIGHT),
        )
    }

    @Test
    fun defaultMappingRoundTripsToDefault() {
        val decoded = decodePhysicalGamepadMapping(
            encodePhysicalGamepadMapping(PhysicalGamepadMapping.default()),
        )
        assertEquals(PhysicalGamepadMapping.default(), decoded)
        assertTrue(decoded.isDefault)
    }

    @Test
    fun corruptOrEmptyInputFallsBackToDefault() {
        assertEquals(PhysicalGamepadMapping.default(), decodePhysicalGamepadMapping(null))
        assertEquals(PhysicalGamepadMapping.default(), decodePhysicalGamepadMapping(""))
        assertEquals(
            PhysicalGamepadMapping.default(),
            decodePhysicalGamepadMapping("não é json"),
        )
        assertEquals(
            PhysicalGamepadMapping.default(),
            decodePhysicalGamepadMapping("""{"btn":{},"ax":{}}"""),
        )
    }

    @Test
    fun invalidEntriesAreDroppedAndTheRestSurvives() {
        val decoded = decodePhysicalGamepadMapping(
            """{"btn":{"5":96,"99":97,"6":-1,"7":96},"ax":{"0":[0,1],"1":[11,-1],"2":[0,1]}}""",
        )
        // 5→96 vale; 99 não é ação conhecida; 6 tem keyCode inválido;
        // 7 repete o 96 do 5 e é descartado. Eixo 1 inválido volta ao padrão.
        assertEquals(EmuInput.BUTTON_A, decoded.controlFor(KeyEvent.KEYCODE_BUTTON_A))
        assertNull(decoded.controlFor(KeyEvent.KEYCODE_BUTTON_B))
        assertEquals(
            MotionEvent.AXIS_X to MotionEvent.AXIS_Y,
            decoded.stickAxes(EmuInput.STICK_LEFT),
        )
        assertEquals(
            MotionEvent.AXIS_Z to MotionEvent.AXIS_RZ,
            decoded.stickAxes(EmuInput.STICK_RIGHT),
        )
    }
}
