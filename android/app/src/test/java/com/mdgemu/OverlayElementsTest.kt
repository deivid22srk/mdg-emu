package com.mdgemu

import com.mdgemu.data.BindingTarget
import com.mdgemu.data.ControlBinding
import com.mdgemu.data.ControlElement
import com.mdgemu.data.ControlElementShape
import com.mdgemu.data.ControlElementType
import com.mdgemu.data.defaultGamepadProfile
import com.mdgemu.ui.controls.elementSizeDp
import com.mdgemu.ui.screens.profileOverlayElements
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Regressão do overlay gigante pós-merge DirectInput/redesign: a
 * camada de elementos desenhava SELECT/START como quadrados (rótulo
 * em duas linhas), ignorava opacidade/tamanho do touch e os toggles
 * de analógicos/canhoto que o overlay legado respeitava.
 */
class OverlayElementsTest {

    private fun byId(id: String): ControlElement =
        defaultGamepadProfile().elements.first { it.id == id }

    @Test
    fun `select and start are pills wider than tall`() {
        for (id in listOf("pad-select", "pad-start")) {
            val (width, height) = elementSizeDp(byId(id))
            assertEquals(54f * 0.78f, height.value, 0.01f)
            assertEquals(height.value * 1.55f, width.value, 0.01f)
            assertTrue(width > height)
        }
    }

    @Test
    fun `stick and dpad keep legacy sizes and touch scale clamps`() {
        val (stickW, stickH) = elementSizeDp(byId("stick-left"))
        assertEquals(54f * 2.16f, stickW.value, 0.01f)
        assertEquals(stickW.value, stickH.value, 0.01f)
        val (dpadW, _) = elementSizeDp(byId("cluster-dpad"))
        assertEquals(54f * 3f, dpadW.value, 0.01f)
        // touchScale fora do slider (0,75..1,5) é limitado.
        val (scaled, _) = elementSizeDp(byId("pad-a"), touchScale = 3f)
        assertEquals(54f * 1.5f, scaled.value, 0.01f)
    }

    @Test
    fun `analog toggle hides sticks and empty profile falls back`() {
        val elements = defaultGamepadProfile().elements
        val noSticks = profileOverlayElements(elements, analogSticks = false, leftHanded = false)
        assertTrue(noSticks!!.none { it.type == ControlElementType.STICK })
        assertTrue(noSticks.any { it.id == "cluster-dpad" })
        assertNull(
            profileOverlayElements(
                elements.filter { it.type == ControlElementType.STICK },
                analogSticks = false,
                leftHanded = false,
            ),
        )
        assertNull(profileOverlayElements(emptyList(), analogSticks = true, leftHanded = false))
    }

    @Test
    fun `left handed mirrors clusters but keeps shoulders and system`() {
        val elements = defaultGamepadProfile().elements + ControlElement(
            id = "extra-key",
            type = ControlElementType.BUTTON,
            shape = ControlElementShape.ROUND_RECT,
            x = 0.2f,
            y = 0.5f,
            bindings = listOf(ControlBinding(BindingTarget.KEYBOARD, 0x11, "W")),
            label = "W",
        )
        val mirrored = profileOverlayElements(elements, analogSticks = true, leftHanded = true)!!
            .associateBy { it.id }
        val original = elements.associateBy { it.id }
        // Clusters trocam de lado.
        assertEquals(1f - original.getValue("cluster-dpad").x, mirrored.getValue("cluster-dpad").x, 0.001f)
        assertEquals(1f - original.getValue("pad-a").x, mirrored.getValue("pad-a").x, 0.001f)
        assertEquals(1f - original.getValue("stick-left").x, mirrored.getValue("stick-left").x, 0.001f)
        // Ombros, SELECT/START e tecla extra ficam.
        for (id in listOf("pad-l", "pad-r", "pad-select", "pad-start", "extra-key")) {
            assertEquals(original.getValue(id).x, mirrored.getValue(id).x, 0.001f)
        }
    }

    @Test
    fun `right stick of default profile feeds right axis`() {
        assertEquals(1, byId("stick-right").options.axis)
        assertEquals(0, byId("stick-left").options.axis)
    }
}
