package com.mdgemu.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/**
 * Paridade Kotlin ↔ catálogo canônico (E-18): o [BindingCatalog] gerado é
 * exatamente o TSV `crates/emu-input/bindings-catalog.tsv` — o MESMO
 * arquivo que o teste Rust `bindings_catalog.rs` verifica. Divergência
 * entre espelhos quebra o CI.
 */
class BindingCatalogParityTest {
    private fun catalogTsv(): File {
        var dir = File(System.getProperty("user.dir") ?: ".").absoluteFile
        repeat(6) {
            val f = File(dir, "crates/emu-input/bindings-catalog.tsv")
            if (f.isFile) return f
            dir = dir.parentFile ?: return@repeat
        }
        throw IllegalStateException("bindings-catalog.tsv não achado a partir de ${System.getProperty("user.dir")}")
    }

    private data class Row(val kind: String, val code: Int, val vk: Int, val scan: Int, val ext: Boolean, val label: String)

    private fun rows(): List<Row> = catalogTsv().readLines().filter { it.isNotBlank() }.map { line ->
        val f = line.split('\t')
        Row(
            kind = f[0],
            code = f[1].toInt(),
            vk = f[2].takeIf { it.isNotBlank() }?.toInt() ?: 0,
            scan = f[3].takeIf { it.isNotBlank() }?.toInt() ?: 0,
            ext = f.getOrNull(4) == "1",
            label = f.getOrNull(5)?.trim() ?: "",
        )
    }

    @Test
    fun teclado_kotlin_e_igual_ao_tsv() {
        val keys = rows().filter { it.kind == "key" }
        assertTrue("E-14: ≥94 teclas", keys.size >= 94)
        assertEquals(keys.size, BindingCatalog.KEYBOARD.size)
        keys.forEachIndexed { i, r ->
            val k = BindingCatalog.KEYBOARD[i]
            assertEquals("linha $i divergiu", Triple(r.code, r.vk, r.scan), Triple(k.dik, k.vk, k.scan))
            assertEquals(r.ext, k.ext)
            assertEquals(r.label, k.label)
        }
    }

    @Test
    fun mouse_kotlin_e_igual_ao_tsv() {
        val mice = rows().filter { it.kind == "mouse" }
        assertTrue("E-15: ≥9 mouse", mice.size >= 9)
        assertEquals(mice.size, BindingCatalog.MOUSE.size)
        mice.forEachIndexed { i, r ->
            assertEquals(r.code, BindingCatalog.MOUSE[i].code)
            assertEquals(r.label, BindingCatalog.MOUSE[i].label)
        }
    }

    @Test
    fun gamepad_kotlin_e_igual_ao_tsv_e_json_tem_regua() {
        val pads = rows().filter { it.kind == "pad" }
        assertTrue("≥17 botões", pads.size >= 17)
        assertEquals(pads.size, BindingCatalog.GAMEPAD_BUTTONS.size)
        pads.forEachIndexed { i, r ->
            assertEquals(r.code, BindingCatalog.GAMEPAD_BUTTONS[i].code)
            assertEquals(r.label, BindingCatalog.GAMEPAD_BUTTONS[i].label)
        }
        // Régua do Winlator no JSON (24 gamepad, contando thumb/dpad eixo):
        val json = catalogTsv().resolveSibling("bindings-catalog.json").readText()
        val padJson = Regex("\"gamepad\"").find(json)
        assertTrue(padJson != null)
        val count = Regex("\"label\"").findAll(json.substring(json.indexOf("\"gamepad\""))).count()
        assertTrue("JSON gamepad deve ter ≥24 entradas (thumb/dpad incluídos), teve $count", count >= 24)
    }
}
