package com.mdgemu.controls

import com.mdgemu.data.BindingTarget
import com.mdgemu.data.ControlBinding
import com.mdgemu.data.ControlElement
import com.mdgemu.data.ControlElementType
import com.mdgemu.data.ControlElementShape
import com.mdgemu.data.ElementOptions
import com.mdgemu.ui.controls.ControlsEngine
import com.mdgemu.ui.controls.EngineListener
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Registro de tudo que o engine emitiu, para as asserções. */
private class Recorder(var now: Long = 0L) : EngineListener {
    val pad = mutableListOf<Pair<Int, Boolean>>()
    val keys = mutableListOf<Pair<Int, Boolean>>()
    val mouse = mutableListOf<Pair<Int, Boolean>>()
    val moves = mutableListOf<Pair<Int, Int>>()
    val wheels = mutableListOf<Int>()
    val axes = mutableListOf<Triple<Int, Float, Float>>()

    override fun onPadButton(code: Int, pressed: Boolean) { pad += code to pressed }
    override fun onPadAxis(stick: Int, x: Float, y: Float) { axes += Triple(stick, x, y) }
    override fun onKey(dik: Int, pressed: Boolean) { keys += dik to pressed }
    override fun onMouseButton(code: Int, pressed: Boolean) { mouse += code to pressed }
    override fun onMouseMove(dx: Int, dy: Int) { moves += dx to dy }
    override fun onMouseWheel(notches: Int) { wheels += notches }
}

private fun btn(
    id: String,
    target: BindingTarget,
    code: Int,
    x: Float = 0.5f,
    y: Float = 0.5f,
    toggle: Boolean = false,
    holdMs: Int = 0,
    bindings: List<ControlBinding>? = null,
    options: ElementOptions = ElementOptions(),
    type: ControlElementType = ControlElementType.BUTTON,
    scale: Float = 1f,
) = ControlElement(
    id = id, type = type, shape = ControlElementShape.CIRCLE,
    x = x, y = y, scale = scale, opacity = 1f,
    bindings = bindings ?: listOf(ControlBinding(target, code, "K")),
    toggle = toggle, holdMs = holdMs, options = options,
)

class ControlsEngineTest {
    // ---- E-11: botão, combo ≥4, toggle, hold ----
    @Test
    fun botao_pressa_e_solta_no_canal_certo() {
        val rec = Recorder()
        val e = ControlsEngine(listOf(btn("a", BindingTarget.GAMEPAD, 5)), rec)
        e.onDown(1, 0.5f, 0.5f)
        assertEquals(listOf(5 to true), rec.pad)
        e.onUp(1)
        assertEquals(listOf(5 to true, 5 to false), rec.pad)
        assertTrue(rec.keys.isEmpty()) // A7 estrutural
    }

    @Test
    fun combo_de_quatro_bindings_simultaneos() {
        val rec = Recorder()
        val bindings = listOf(
            ControlBinding(BindingTarget.KEYBOARD, 0x11, "W"),
            ControlBinding(BindingTarget.KEYBOARD, 0x1F, "S"),
            ControlBinding(BindingTarget.MOUSE, 0, "LMB"),
            ControlBinding(BindingTarget.GAMEPAD, 5, "A"),
        )
        val e = ControlsEngine(listOf(btn("c", BindingTarget.KEYBOARD, 0, bindings = bindings)), rec)
        e.onDown(1, 0.5f, 0.5f)
        assertEquals(4, rec.keys.size + rec.mouse.size + rec.pad.size)
        e.onUp(1)
        assertEquals(8, rec.keys.size + rec.mouse.size + rec.pad.size)
    }

    @Test
    fun toggle_liga_e_desliga_com_o_mesmo_conjunto() {
        val rec = Recorder()
        val e = ControlsEngine(listOf(btn("t", BindingTarget.KEYBOARD, 0x39, toggle = true)), rec)
        e.onDown(1, 0.5f, 0.5f); e.onUp(1)
        assertEquals(listOf(0x39 to true), rec.keys)
        e.onDown(2, 0.5f, 0.5f); e.onUp(2)
        assertEquals(listOf(0x39 to true, 0x39 to false), rec.keys)
    }

    @Test
    fun hold_mantem_apos_soltar_ate_o_prazo() {
        val rec = Recorder()
        val e = ControlsEngine(listOf(btn("h", BindingTarget.KEYBOARD, 0x11, holdMs = 200)), rec, nowMs = { rec.now })
        e.onDown(1, 0.5f, 0.5f)
        rec.now = 150; e.onUp(1); e.tick()
        assertEquals(1, rec.keys.size) // ainda segurando
        rec.now = 210; e.tick()
        assertEquals(listOf(0x11 to true, 0x11 to false), rec.keys)
    }

    // ---- E-12: stick deadzone/saturação/curva/flutuante/digital ----
    @Test
    fun stick_deadzone_zera_e_satura_na_borda() {
        val rec = Recorder()
        val e = ControlsEngine(
            listOf(btn("s", BindingTarget.GAMEPAD, 0, type = ControlElementType.STICK, options = ElementOptions(deadzone = 0.3f))),
            rec,
        )
        e.onDown(1, 0.5f, 0.5f)
        e.onMove(1, 0.515f, 0.5f) // mag=0.133 < dz(0.3) → nenhum evento emitido
        assertTrue(rec.axes.lastOrNull()?.second == 0f || rec.axes.isEmpty())
        e.onMove(1, 0.5f + 0.1125f, 0.5f) // borda
        val last = rec.axes.last()
        assertEquals(0, last.first)
        assertEquals(1f, last.second, 0.01f)
        e.onUp(1)
        assertEquals(0f, rec.axes.last().second, 0.001f)
    }

    @Test
    fun stick_digital_pressa_WASD_pelo_limiar() {
        val rec = Recorder()
        val bindings = listOf(
            ControlBinding(BindingTarget.KEYBOARD, 0x11, "W"), // cima
            ControlBinding(BindingTarget.KEYBOARD, 0x1F, "S"), // baixo
            ControlBinding(BindingTarget.KEYBOARD, 0x1E, "A"), // esq
            ControlBinding(BindingTarget.KEYBOARD, 0x20, "D"), // dir
        )
        val e = ControlsEngine(
            listOf(btn("wasd", BindingTarget.KEYBOARD, 0, type = ControlElementType.STICK, bindings = bindings, options = ElementOptions(digitalThreshold = 0.5f))),
            rec,
        )
        e.onDown(1, 0.5f, 0.5f)
        e.onMove(1, 0.5f, 0.5f - 0.09f) // quase a borda para cima
        assertEquals(listOf(0x11 to true), rec.keys)
        e.onMove(1, 0.5f, 0.5f)
        assertEquals(listOf(0x11 to true, 0x11 to false), rec.keys)
    }

    // ---- E-09: D-pad 4 e 8 direções ----
    @Test
    fun dpad8_emite_diagonal_e_cardinal() {
        val rec = Recorder()
        val bindings = listOf(
            ControlBinding(BindingTarget.GAMEPAD, 1, "U"),
            ControlBinding(BindingTarget.GAMEPAD, 2, "D"),
            ControlBinding(BindingTarget.GAMEPAD, 3, "L"),
            ControlBinding(BindingTarget.GAMEPAD, 4, "R"),
        )
        val e = ControlsEngine(
            listOf(btn("dp", BindingTarget.GAMEPAD, 0, type = ControlElementType.D_PAD, bindings = bindings, options = ElementOptions(dpad8 = true))),
            rec,
        )
        e.onDown(1, 0.5f + 0.05f, 0.5f - 0.07f) // diagonal ↗ (vertical dominante — sem empate float)
        assertEquals(listOf(1, 4), rec.pad.map { it.first })
        e.onMove(1, 0.5f + 0.08f, 0.5f)
        assertEquals(listOf(1, 4, 1), rec.pad.map { it.first }) // solta cima; direita continua pressionada
        e.onUp(1)
        assertEquals(listOf(1, 4, 1, 4), rec.pad.map { it.first })
    }

    // ---- E-13: trackpad ----
    @Test
    fun trackpad_arrasta_toque_clique_e_2dedos_roda() {
        val rec = Recorder()
        val e = ControlsEngine(
            listOf(btn("tp", BindingTarget.MOUSE, 0, type = ControlElementType.TRACKPAD, scale = 2f)),
            rec,
        )
        e.onDown(1, 0.5f, 0.5f)
        e.onMove(1, 0.55f, 0.5f)
        assertTrue(rec.moves.isNotEmpty())
        e.onUp(1) // arrasto longo: não é tap → sem clique
        assertTrue(rec.mouse.isEmpty())
        // tap curto = clique esquerdo
        e.onDown(2, 0.5f, 0.5f); e.onUp(2)
        assertEquals(listOf(0 to true, 0 to false), rec.mouse)
        // dois dedos: tap = clique direito; arrasto vertical = roda
        e.onDown(3, 0.5f, 0.5f); e.onDown(4, 0.52f, 0.5f)
        e.onUp(3); e.onUp(4)
        assertEquals(listOf(0 to true, 0 to false, 1 to true, 1 to false), rec.mouse)
        e.onDown(5, 0.5f, 0.5f); e.onDown(6, 0.52f, 0.5f)
        e.onMove(5, 0.5f, 0.55f)
        e.onUp(5); e.onUp(6)
        assertTrue(rec.wheels.isNotEmpty())
    }

    // ---- E-19: multitouch stick + 3 botões simultâneos ----
    @Test
    fun multitouch_stick_e_tres_botoes_sem_roubo() {
        val rec = Recorder()
        val els = listOf(
            btn("s", BindingTarget.GAMEPAD, 0, x = 0.15f, y = 0.5f, type = ControlElementType.STICK),
            btn("a", BindingTarget.GAMEPAD, 5, x = 0.8f, y = 0.7f),
            btn("b", BindingTarget.GAMEPAD, 6, x = 0.9f, y = 0.6f),
            btn("x", BindingTarget.GAMEPAD, 7, x = 0.7f, y = 0.6f),
        )
        val e = ControlsEngine(els, rec)
        e.onDown(1, 0.15f, 0.5f)
        e.onDown(2, 0.8f, 0.7f)
        e.onDown(3, 0.9f, 0.6f)
        e.onDown(4, 0.7f, 0.6f)
        assertEquals(3, rec.pad.filter { it.second }.count())
        e.onUp(2)
        assertEquals(2, rec.pad.count { it.first == 5 }) // true+false do A
        e.onUp(1); e.onUp(3); e.onUp(4)
        // estado FINAL: último evento de cada código tem que ser "solto"
        val finais = rec.pad.groupBy({ it.first }, { it.second }).mapValues { it.value.last() }
        assertEquals(emptyMap<Int, Boolean>(), finais.filterValues { it }) // nada preso (E-20)
    }

    // ---- C1-02: stick direito alimenta o eixo 1 ----
    @Test
    fun stick_direito_alimenta_o_eixo_1() {
        val rec = Recorder()
        val e = ControlsEngine(
            listOf(btn("rs", BindingTarget.GAMEPAD, 0, type = ControlElementType.STICK, options = ElementOptions(axis = 1))),
            rec,
        )
        e.onDown(1, 0.5f, 0.5f)
        e.onMove(1, 0.5f + 0.09f, 0.5f)
        assertEquals(1, rec.axes.last().first)
        e.onUp(1)
        assertEquals(1, rec.axes.last().first)
    }

    // ---- C1-04: roda/movimento de mouse não vazam como botão ----
    @Test
    fun mouse_roda_e_movimento_usam_os_canais_certos() {
        val rec = Recorder()
        val bindings = listOf(
            ControlBinding(BindingTarget.MOUSE, 5, "WHEEL+"),
            ControlBinding(BindingTarget.MOUSE, 7, "MOVE+"),
        )
        val e = ControlsEngine(
            listOf(btn("m", BindingTarget.MOUSE, 0, bindings = bindings, holdMs = 0)),
            rec, nowMs = { rec.now },
        )
        e.onDown(1, 0.5f, 0.5f)
        assertEquals(emptyList<Pair<Int, Boolean>>(), rec.mouse.filter { it.second }) // nada como botão
        assertEquals(listOf(1), rec.wheels)
        e.tick()
        assertTrue(rec.moves.any { it.second < 0 }) // movimento "para cima" pelo tick
        val n = rec.moves.size
        e.onUp(1)
        e.tick()
        assertEquals(n, rec.moves.size) // solto: tick não move mais
    }

    // ---- E-20: ciclo de vida ----
    @Test
    fun releaseAll_neutraliza_tudo() {
        val rec = Recorder()
        val els = listOf(
            btn("a", BindingTarget.GAMEPAD, 5, toggle = true),
            btn("b", BindingTarget.KEYBOARD, 0x11, x = 0.62f, holdMs = 10_000),
        )
        val e = ControlsEngine(els, rec, nowMs = { rec.now })
        e.onDown(1, 0.5f, 0.5f)
        e.onDown(2, 0.5f, 0.5f)
        e.releaseAll()
        val padFim = rec.pad.groupBy({ it.first }, { it.second }).mapValues { it.value.last() }
        val keyFim = rec.keys.groupBy({ it.first }, { it.second }).mapValues { it.value.last() }
        assertEquals(emptyMap<Int, Boolean>(), padFim.filterValues { it })
        assertEquals(emptyMap<Int, Boolean>(), keyFim.filterValues { it })
        e.tick()
        assertEquals(emptyMap<Int, Boolean>(), rec.keys.groupBy({ it.first }, { it.second }).mapValues { it.value.last() }.filterValues { it })
    }
}
