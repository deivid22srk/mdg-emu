package com.mdgemu

import com.mdgemu.data.TouchMouseMode
import com.mdgemu.ui.components.TouchMouseEngine
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Testes JVM da máquina de gestos do mouse por toque (lógica pura — sem
 * `android.view`). Cada teste usa um engine novo com gravação das chamadas
 * de saída (os mesmos caminhos que a ponte JNI expõe).
 */
class TouchMouseEngineTest {

    /** Grava tudo o que o engine mandou, na ordem. */
    private class RecordingOutput : TouchMouseEngine.Output {
        val moves = mutableListOf<Pair<Int, Int>>()
        val abs = mutableListOf<Pair<Int, Int>>()
        val buttons = mutableListOf<Pair<Int, Boolean>>()
        val wheels = mutableListOf<Int>()

        override fun onMouseMove(dx: Int, dy: Int) {
            moves.add(dx to dy)
        }

        override fun onMouseAbs(x: Int, y: Int) {
            abs.add(x to y)
        }

        override fun onMouseButton(index: Int, pressed: Boolean) {
            buttons.add(index to pressed)
        }

        override fun onMouseWheel(notches: Int) {
            wheels.add(notches)
        }

        fun reset() {
            moves.clear(); abs.clear(); buttons.clear(); wheels.clear()
        }
    }

    /** Superfície 1000×500, jogo 640×480 (letterbox de altura). */
    private fun engine(
        output: RecordingOutput,
        mode: TouchMouseMode = TouchMouseMode.TRACKPAD,
        sensitivity: Float = 1f,
        acceleration: Float = 0f,
        surfaceW: Int = 1000,
        surfaceH: Int = 500,
        gameW: Int = 640,
        gameH: Int = 480,
    ): TouchMouseEngine = TouchMouseEngine(
        TouchMouseEngine.Config(
            mode = mode,
            sensitivity = sensitivity,
            acceleration = acceleration,
            tapSlopPx = 8f,
            doubleTapSlopPx = 16f,
            tapTimeoutMs = 400,
            doubleTapTimeoutMs = 300,
            scrollNotchPx = 64f,
            surfaceWidth = surfaceW,
            surfaceHeight = surfaceH,
            gameWidth = gameW,
            gameHeight = gameH,
        ),
        output,
    )

    private fun p(id: Int, x: Float, y: Float) = TouchMouseEngine.Pointer(id, x, y)

    // --- Movimento relativo (trackpad) ---

    @Test
    fun trackpad_move_emite_delta_com_escala_do_jogo() {
        val out = RecordingOutput()
        val e = engine(out) // escala 640/1000 = 0.64
        e.process(TouchMouseEngine.Action.DOWN, 0, listOf(p(1, 500f, 250f)))
        e.process(TouchMouseEngine.Action.MOVE, 10, listOf(p(1, 600f, 250f)))
        // 100 px de dedo × 0.64 = 64 micks no eixo x; y parado.
        assertEquals(listOf(64 to 0), out.moves)
    }

    @Test
    fun movimentos_lentos_acumulam_sub_pixel() {
        val out = RecordingOutput()
        val e = engine(out)
        e.process(TouchMouseEngine.Action.DOWN, 0, listOf(p(1, 500f, 250f)))
        // 5 passos de 1 px = 5 × 0.64 = 3.2 micks: cada evento arredonda
        // o acumulado (0.64→1, 0.28→0, 0.92→1, ...) e o total chega a 3.
        var t = 10L
        for (i in 1..5) {
            e.process(TouchMouseEngine.Action.MOVE, t, listOf(p(1, 500f + i, 250f)))
            t += 10
        }
        val totalX = out.moves.sumOf { it.first }
        // 5 × 0.64 = 3.2 → 3 micks emitidos no total, resto carregado.
        assertEquals(3, totalX)
    }

    @Test
    fun sensibilidade_multiplica_o_delta() {
        val out = RecordingOutput()
        val e = engine(out, sensitivity = 2f)
        e.process(TouchMouseEngine.Action.DOWN, 0, listOf(p(1, 500f, 250f)))
        e.process(TouchMouseEngine.Action.MOVE, 10, listOf(p(1, 600f, 250f)))
        // 100 × 0.64 × 2.0 = 128.
        assertEquals(128, out.moves.single().first)
    }

    @Test
    fun aceleracao_ganha_velocidade_sem_atraso() {
        val out = RecordingOutput()
        val e = engine(out, acceleration = 1f)
        e.process(TouchMouseEngine.Action.DOWN, 0, listOf(p(1, 500f, 250f)))
        // Evento rápido: 100 px em 10 ms = 10 px/ms (referência 3) → ganho
        // 1 + 1.0 × min(10/3, 1) = 2.0.
        e.process(TouchMouseEngine.Action.MOVE, 10, listOf(p(1, 600f, 250f)))
        // 100 × 0.64 × 2.0 = 128 (arredondado).
        assertEquals(128, out.moves.single().first)
        out.reset()
        val e2 = engine(out, acceleration = 1f)
        e2.process(TouchMouseEngine.Action.DOWN, 0, listOf(p(2, 500f, 250f)))
        // Evento lento: 10 px em 100 ms = 0.1 px/ms → ganho ~1.1.
        e2.process(TouchMouseEngine.Action.MOVE, 100, listOf(p(2, 510f, 250f)))
        // 10 × 0.64 × 1.033 = 6.6 → 7.
        assertEquals(7, out.moves.single().first)
    }

    @Test
    fun cursor_nao_passa_dos_limites_do_jogo() {
        val out = RecordingOutput()
        val e = engine(out)
        e.process(TouchMouseEngine.Action.DOWN, 0, listOf(p(1, 500f, 250f)))
        // Arrasto gigante para a esquerda: o cursor satura em 0 (o Rust
        // também prende; aqui a leitura local segue coerente).
        e.process(TouchMouseEngine.Action.MOVE, 10, listOf(p(1, 0f, 250f)))
        e.process(TouchMouseEngine.Action.MOVE, 20, listOf(p(1, -10000f, 250f)))
        assertTrue(e.cursorGuestX >= 0f)
        e.process(TouchMouseEngine.Action.MOVE, 30, listOf(p(1, 100000f, 250f)))
        assertTrue(e.cursorGuestX <= 639f)
    }

    // --- Cliques ---

    @Test
    fun toque_curto_clica_esquerdo() {
        val out = RecordingOutput()
        val e = engine(out)
        e.process(TouchMouseEngine.Action.DOWN, 0, listOf(p(1, 500f, 250f)))
        e.process(TouchMouseEngine.Action.UP, 100, listOf(p(1, 500f, 250f)))
        assertEquals(listOf(0 to true, 0 to false), out.buttons)
    }

    @Test
    fun movimento_acima_do_slop_nao_clica() {
        val out = RecordingOutput()
        val e = engine(out)
        e.process(TouchMouseEngine.Action.DOWN, 0, listOf(p(1, 500f, 250f)))
        e.process(TouchMouseEngine.Action.MOVE, 10, listOf(p(1, 600f, 250f)))
        e.process(TouchMouseEngine.Action.UP, 200, listOf(p(1, 600f, 250f)))
        assertTrue(out.buttons.isEmpty())
    }

    @Test
    fun soltar_depois_do_timeout_nao_clica() {
        val out = RecordingOutput()
        val e = engine(out)
        e.process(TouchMouseEngine.Action.DOWN, 0, listOf(p(1, 500f, 250f)))
        e.process(TouchMouseEngine.Action.UP, 500, listOf(p(1, 500f, 250f)))
        assertTrue(out.buttons.isEmpty())
    }

    @Test
    fun toque_com_dois_dedos_clica_direito() {
        val out = RecordingOutput()
        val e = engine(out)
        e.process(TouchMouseEngine.Action.DOWN, 0, listOf(p(1, 500f, 250f)))
        e.process(
            TouchMouseEngine.Action.POINTER_DOWN,
            30,
            listOf(p(1, 500f, 250f), p(2, 560f, 250f)),
        )
        e.process(
            TouchMouseEngine.Action.POINTER_UP,
            60,
            listOf(p(2, 560f, 250f), p(1, 500f, 250f)),
        )
        e.process(TouchMouseEngine.Action.UP, 70, listOf(p(1, 500f, 250f)))
        assertEquals(listOf(1 to true, 1 to false), out.buttons)
        assertTrue(out.wheels.isEmpty())
    }

    @Test
    fun dois_dedos_arrastando_roda_com_scroll_natural() {
        val out = RecordingOutput()
        val e = engine(out)
        e.process(TouchMouseEngine.Action.DOWN, 0, listOf(p(1, 500f, 250f)))
        e.process(
            TouchMouseEngine.Action.POINTER_DOWN,
            10,
            listOf(p(1, 500f, 250f), p(2, 560f, 250f)),
        )
        // 128 px para cima em dois passos: -128/64 = 2 entalhes. Scroll
        // natural: dedos para cima = conteúdo para cima = roda PARA FRENTE
        // (+120, positiva) — como nos touchpads modernos.
        e.process(TouchMouseEngine.Action.MOVE, 20, listOf(p(1, 500f, 186f)))
        e.process(TouchMouseEngine.Action.MOVE, 30, listOf(p(1, 500f, 122f)))
        assertEquals(listOf(1, 1), out.wheels)
        e.process(TouchMouseEngine.Action.MOVE, 40, listOf(p(1, 500f, 54f)))
        // 68 px acumulados de novo → +1 entalhe.
        assertEquals(listOf(1, 1, 1), out.wheels)
        // Levantar encerra o gesto; nenhum clique por causa do movimento.
        e.process(
            TouchMouseEngine.Action.POINTER_UP,
            50,
            listOf(p(2, 560f, 250f), p(1, 500f, 54f)),
        )
        e.process(TouchMouseEngine.Action.UP, 60, listOf(p(1, 500f, 54f)))
        assertTrue(out.buttons.isEmpty())
    }

    @Test
    fun duplo_toque_e_segurar_arrasta_e_solta() {
        val out = RecordingOutput()
        val e = engine(out)
        // 1ª batida: clique.
        e.process(TouchMouseEngine.Action.DOWN, 0, listOf(p(1, 500f, 250f)))
        e.process(TouchMouseEngine.Action.UP, 80, listOf(p(1, 500f, 250f)))
        assertEquals(listOf(0 to true, 0 to false), out.buttons)
        out.reset()
        // 2ª batida dentro da janela e perto: pressiona e arrasta.
        e.process(TouchMouseEngine.Action.DOWN, 150, listOf(p(1, 505f, 252f)))
        assertEquals(listOf(0 to true), out.buttons)
        e.process(TouchMouseEngine.Action.MOVE, 200, listOf(p(1, 550f, 252f)))
        e.process(TouchMouseEngine.Action.MOVE, 260, listOf(p(1, 600f, 252f)))
        // Soltar: botão sobe.
        e.process(TouchMouseEngine.Action.UP, 400, listOf(p(1, 600f, 252f)))
        assertEquals(
            listOf(0 to true, 0 to false),
            out.buttons,
        )
        assertTrue(out.moves.isNotEmpty())
    }

    @Test
    fun cancel_solta_o_botao_do_arrasto_sem_clique() {
        val out = RecordingOutput()
        val e = engine(out)
        e.process(TouchMouseEngine.Action.DOWN, 0, listOf(p(1, 500f, 250f)))
        e.process(TouchMouseEngine.Action.UP, 80, listOf(p(1, 500f, 250f)))
        out.reset()
        e.process(TouchMouseEngine.Action.DOWN, 150, listOf(p(1, 505f, 252f)))
        assertEquals(listOf(0 to true), out.buttons)
        e.process(TouchMouseEngine.Action.CANCEL, 200, listOf(p(1, 505f, 252f)))
        assertEquals(listOf(0 to true, 0 to false), out.buttons)
        // Depois do cancel, nenhum gesto pendente: um UP solto não clica.
        out.reset()
        e.process(TouchMouseEngine.Action.UP, 300, listOf(p(1, 505f, 252f)))
        assertTrue(out.buttons.isEmpty())
    }

    @Test
    fun dedo_extra_nao_desloca_o_cursor_e_retarget_sem_salto() {
        val out = RecordingOutput()
        val e = engine(out)
        // 1ª batida vira clique; 2ª batida segurando vira arrasto.
        e.process(TouchMouseEngine.Action.DOWN, 0, listOf(p(1, 500f, 250f)))
        e.process(TouchMouseEngine.Action.UP, 80, listOf(p(1, 500f, 250f)))
        e.process(TouchMouseEngine.Action.DOWN, 150, listOf(p(1, 505f, 252f)))
        assertEquals(listOf(0 to true), out.buttons)
        out.reset()
        // Dedo extra entra e se move sozinho: NENHUM delta (o arrasto
        // segue o dedo rastreado, 1).
        e.process(
            TouchMouseEngine.Action.POINTER_DOWN,
            160,
            listOf(p(1, 505f, 252f), p(2, 800f, 100f)),
        )
        e.process(
            TouchMouseEngine.Action.MOVE,
            170,
            listOf(p(1, 505f, 252f), p(2, 400f, 300f)),
        )
        assertTrue(out.moves.isEmpty())
        // O dedo rastreado (1) levanta — POINTER_UP com o dedo que sai
        // por ÚLTIMO na lista (contrato do MotionEvent): o arrasto
        // retargeta para o dedo 2 SEM salto (base = posição atual dele).
        e.process(
            TouchMouseEngine.Action.POINTER_UP,
            180,
            listOf(p(2, 400f, 300f), p(1, 505f, 252f)),
        )
        e.process(TouchMouseEngine.Action.MOVE, 190, listOf(p(2, 410f, 300f)))
        // Delta do dedo 2 a partir da posição dele: 10 px × 0.64 ≈ 6.
        assertEquals(6, out.moves.single().first)
        // Soltar o dedo 2 termina o arrasto e libera o botão.
        e.process(TouchMouseEngine.Action.UP, 300, listOf(p(2, 410f, 300f)))
        assertEquals(listOf(0 to false), out.buttons)
    }

    // --- Modo absoluto ---

    @Test
    fun modo_absoluto_mapeia_pelo_letterbox_e_prende_na_borda() {
        val out = RecordingOutput()
        val e = engine(
            out,
            mode = TouchMouseMode.ABSOLUTE,
            surfaceW = 1000,
            surfaceH = 1000,
            gameW = 640,
            gameH = 480,
        )
        // Letterbox: escala = min(1000/640, 1000/480) = 1.5625 → área
        // 1000×750 centrada: x de 0..1000 (largura cheia), y de 125..875.
        val (gx, gy) = e.mapToGuest(0f, 125f)
        assertEquals(0f, gx, 0.01f)
        assertEquals(0f, gy, 0.01f)
        val (gx2, gy2) = e.mapToGuest(1000f, 875f)
        assertEquals(639f, gx2, 0.01f)
        assertEquals(479f, gy2, 0.01f)
        // Fora da área: preso na borda mais próxima.
        val (gx3, _) = e.mapToGuest(0f, 500f)
        assertEquals(0f, gx3, 0.01f)
        // DOWN posiciona o cursor no ponto mapeado.
        e.process(TouchMouseEngine.Action.DOWN, 0, listOf(p(1, 500f, 500f)))
        assertEquals(1, out.abs.size)
        val (ax, ay) = out.abs.single()
        // (500-60)/880*640 = 320; (500-170)/660*480 = 240.
        assertEquals(320, ax)
        assertEquals(240, ay)
    }

    @Test
    fun modo_absoluto_tambem_clica_e_arrasta() {
        val out = RecordingOutput()
        val e = engine(out, mode = TouchMouseMode.ABSOLUTE)
        e.process(TouchMouseEngine.Action.DOWN, 0, listOf(p(1, 500f, 250f)))
        e.process(TouchMouseEngine.Action.UP, 80, listOf(p(1, 500f, 250f)))
        assertEquals(listOf(0 to true, 0 to false), out.buttons)
        out.reset()
        e.process(TouchMouseEngine.Action.DOWN, 150, listOf(p(1, 505f, 252f)))
        assertEquals(listOf(0 to true), out.buttons)
        e.process(TouchMouseEngine.Action.MOVE, 200, listOf(p(1, 560f, 252f)))
        // No modo absoluto o MOVE também posiciona (o cursor segue o dedo).
        assertEquals(1, out.abs.size)
        e.process(TouchMouseEngine.Action.UP, 400, listOf(p(1, 560f, 252f)))
        assertEquals(listOf(0 to true, 0 to false), out.buttons)
    }
}
