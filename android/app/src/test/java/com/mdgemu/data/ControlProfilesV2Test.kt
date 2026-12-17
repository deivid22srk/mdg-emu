package com.mdgemu.data

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ControlProfilesV2Test {
    /** Golden: perfil v1 REAL do formato anterior (sem ver/ic/hd/hp/op). */
    private val goldenV1 = """
        {"id":"migrado","name":"Antigo","mode":"GAMEPAD","cursor":1.0,
         "elements":[
           {"id":"e1","t":"button","s":"circle","x":0.2,"y":0.8,"sc":1.5,"o":0.9,"v":true,"l":"A",
            "b":[{"t":"pad","c":5,"l":"A"},{"t":"key","c":30,"l":"1"}]},
           {"id":"e2","t":"dpad","s":"round_rect","x":0.4,"y":0.8,"sc":1.0,"o":1.0,"v":false,"l":"",
            "b":[{"t":"key","c":200,"l":"UP"},{"t":"key","c":208,"l":"DOWN"},
                 {"t":"key","c":203,"l":"LEFT"},{"t":"key","c":205,"l":"RIGHT"}]},
           {"id":"e3","t":"stick","s":"circle","x":0.6,"y":0.8,"sc":1.0,"o":1.0,"v":true,"l":"L","b":[]}
         ]}
    """.trimIndent()

    @Test
    fun migra_v1_para_v2_sem_perda_e_idempotente() {
        val v1 = decodeControlProfile(goldenV1)!!
        assertEquals(1, v1.version)
        val v2 = migrateProfileV1toV2(v1)
        assertEquals(2, v2.version)
        // Nada perdido:
        assertEquals(v1.id, v2.id); assertEquals(v1.name, v2.name)
        assertEquals(v1.elements.size, v2.elements.size)
        assertEquals(v1.elements[0].bindings, v2.elements[0].bindings)
        assertEquals(0.2f, v2.elements[0].x, 1e-6f)
        assertEquals(0.9f, v2.elements[0].opacity, 1e-6f)
        // Defaults novos:
        assertFalse(v2.elements[2].options.floating)
        // Idempotente:
        assertEquals(v2, migrateProfileV1toV2(v2))
        // Round-trip v2 → JSON → decode mantém tudo:
        val again = decodeControlProfile(encodeControlProfile(v2))!!
        assertEquals(v2, again)
        assertEquals(5, again.elements[0].bindings[0].code)
    }

    @Test
    fun sanitizacao_rejeita_oversize_e_degrada_desconhecidos() {
        assertNull(sanitizeImportedProfile(null))
        assertNull(sanitizeImportedProfile("não é json"))
        val big = " ".repeat(IMPORT_MAX_BYTES + 1)
        assertNull(sanitizeImportedProfile("{\"id\":\"a\",\"name\":\"n\",\"mode\":\"GAMEPAD\",\"elements\":[]}$big"))
        val withUnknown = """
            {"ver":2,"id":"imp","name":"Imp","mode":"GAMEPAD","elements":[
              {"id":"x1","t":"tipo_desconhecido","s":"circulo_mal","x":5,"y":-3,"sc":99,"o":0.01,"l":"?",
               "b":[{"t":"pad","c":5,"l":"A"},{"t":"pad","c":6,"l":"B"},{"t":"pad","c":7,"l":"X"},
                    {"t":"pad","c":8,"l":"Y"},{"t":"pad","c":9,"l":"S"},{"t":"pad","c":10,"l":"Bk"},
                    {"t":"pad","c":11,"l":"LB"},{"t":"pad","c":12,"l":"RB"},{"t":"pad","c":13,"l":"L3"}]}
            ]}
        """.trimIndent()
        val p = sanitizeImportedProfile(withUnknown)!!
        val el = p.elements[0]
        assertEquals(ControlElementType.BUTTON, el.type) // degradou sem crash
        assertEquals(ControlElementShape.CIRCLE, el.shape)
        assertEquals(1f, el.x, 1e-6f) // clamp
        assertEquals(0f, el.y, 1e-6f)
        assertEquals(4f, el.scale, 1e-6f)
        assertEquals(IMPORT_MAX_BINDINGS, el.bindings.size) // 9 → 8
    }

    @Test
    fun cinco_modelos_prontos_distintos_e_coerentes() {
        val ids = ProfileTemplateIds.ALL
        assertEquals(5, ids.size)
        val names = listOf("Xbox", "FPS", "RTS", "2D", "DPad")
        val profiles = ids.mapIndexed { i, id -> templateProfile(id, names[i]) }
        profiles.forEach { assertNotNull(it) }
        assertEquals(profiles.map { it!!.id }.toSet().size, 5)
        profiles.forEach { p ->
            p!!.elements.forEach { el ->
                assertTrue("${el.id} fora do range", el.x in 0f..1f && el.y in 0f..1f)
            }
            // Round-trip de exportação/importação:
            val exported = exportProfileJson(p)
            assertEquals(p.elements.size, sanitizeImportedProfile(exported)!!.elements.size)
        }
    }

    @Test
    fun perfil_misto_e_detectado() {
        val misto = ControlProfile(
            id = "m", name = "m", mode = ControlMode.GAMEPAD,
            elements = listOf(
                ControlElement(id = "a", type = ControlElementType.BUTTON, shape = ControlElementShape.CIRCLE, x = 0.5f, y = 0.5f,
                    bindings = listOf(ControlBinding(BindingTarget.GAMEPAD, 5, "A"))),
                ControlElement(id = "b", type = ControlElementType.BUTTON, shape = ControlElementShape.CIRCLE, x = 0.6f, y = 0.5f,
                    bindings = listOf(ControlBinding(BindingTarget.KEYBOARD, 0x11, "W"))),
            ),
        )
        assertTrue(misto.isMixedTargets())
        val soPad = misto.copy(elements = misto.elements.take(1))
        assertFalse(soPad.isMixedTargets())
    }

    @Test
    fun binding_target_mouse_decodifica_e_codifica() {
        val p = ControlProfile(
            id = "m1", name = "mouse", mode = ControlMode.KEYBOARD,
            elements = listOf(
                ControlElement(id = "lmb", type = ControlElementType.BUTTON, shape = ControlElementShape.CIRCLE, x = 0.8f, y = 0.8f,
                    bindings = listOf(ControlBinding(BindingTarget.MOUSE, 0, "LMB"))),
            ),
        )
        val json = JSONObject(encodeControlProfile(p))
        val rawBinding = json.getJSONArray("elements").getJSONObject(0).getJSONArray("b").getJSONObject(0)
        assertEquals("mouse", rawBinding.optString("t"))
        assertEquals(p, decodeControlProfile(encodeControlProfile(p)))
    }
}
