package com.mdgemu.ui.controls

import com.mdgemu.data.BindingTarget
import com.mdgemu.data.ControlElement
import com.mdgemu.data.ControlElementShape
import com.mdgemu.data.ControlElementType
import kotlin.math.abs
import kotlin.math.pow
import kotlin.math.sqrt

/**
 * Engine de controles puro (ADR D3): recebe elementos do perfil e eventos
 * de ponteiro (0..1, multitouch por id), produz eventos de binding para a
 * UI injetar no JNI. Toda a lógica de multitouch/toggle/hold/combo/stick/
 * D-pad/faixa/trackpad mora aqui — testável em JVM, sem Compose.
 *
 * A7 estrutural: o alvo de cada binding decide o canal — GAMEPAD só sai
 * por [EngineListener.onPadButton]/[onPadAxis], KEYBOARD por [onKey],
 * MOUSE por [onMouseButton/Move/Wheel]. Um elemento ligado a Gamepad
 * NUNCA chama onKey.
 */
interface EngineListener {
    fun onPadButton(code: Int, pressed: Boolean)
    fun onPadAxis(stick: Int, x: Float, y: Float)
    fun onKey(dik: Int, pressed: Boolean)
    fun onMouseButton(code: Int, pressed: Boolean)
    fun onMouseMove(dx: Int, dy: Int)
    fun onMouseWheel(notches: Int)
}

/** Binding acionado — modo Testar do editor (E-05). */
data class TriggeredBinding(
    val elementId: String,
    val target: BindingTarget,
    val code: Int,
    val label: String,
    val pressed: Boolean,
)

/** Estado vivo de um ponteiro sobre um elemento. */
private class Gesture(
    val elementId: String,
    var baseX: Float,
    var baseY: Float,
    val downMs: Long,
    /** último ponto (frações), para trackpad/stick. */
    var lastX: Float,
    var lastY: Float,
    /** stick: eixo corrente quantizado (para não reemitir o mesmo). */
    var lastQx: Float = 0f,
    var lastQy: Float = 0f,
    /** direções digitais pressionadas (D-pad/stick digital). */
    val heldDirs: MutableList<Int> = mutableListOf(),
    /** bindings pressionados por este gesto (para soltar no up). */
    val heldBindings: MutableList<Pair<Int, BindingTarget>> = mutableListOf(),
    /** trackpad: dois dedos ativos. */
    var twoFinger: Boolean = false,
)

class ControlsEngine(
    elements: List<ControlElement>,
    private val listener: EngineListener,
    private val nowMs: () -> Long = System::currentTimeMillis,
) {
    private val elementsById: Map<String, ControlElement> =
        elements.filter { it.visible }.associateBy { it.id }
    private val gestures = HashMap<Int, Gesture>()
    /** holds agendados: elementId → ms absolutos de soltar. */
    private val pendingRelease = HashMap<String, Long>()
    /** toggles ligados: elementId → bindings pressionados pelo toggle. */
    private val toggledOn = HashMap<String, List<Pair<Int, BindingTarget>>>()
    /** bindings de MOVIMENTO de mouse segurados (códigos 7..10). */
    private val heldMove = HashSet<Int>()
    /** rastro do modo Testar. */
    val trace = ArrayDeque<TriggeredBinding>()

    private fun record(t: TriggeredBinding) {
        if (trace.size >= 32) trace.removeFirst()
        trace.addLast(t)
    }

    // ---- geometria (frações da tela) ----
    private fun radius(el: ControlElement): Float = 0.075f * el.scale

    private fun hitTest(x: Float, y: Float): ControlElement? {
        // resolve por distância ao centro dentro do raio (círculos/retângulos
        // usam o mesmo disco — alvos generosos, ≥48dp com scale padrão).
        var best: ControlElement? = null
        var bestD = Float.MAX_VALUE
        // ordem por id: desempate determinístico com elementos sobrepostos
        for (el in elementsById.values.sortedBy { it.id }) {
            if (el.type == ControlElementType.TRACKPAD) continue
            val dx = x - el.x
            val dy = (y - el.y) * 1.0f
            val d = sqrt(dx * dx + dy * dy)
            val r = radius(el) * (if (el.shape == ControlElementShape.RECT) 1.4f else 1.3f)
            if (d <= r && d < bestD) {
                best = el; bestD = d
            }
        }
        if (best == null) {
            for (el in elementsById.values) {
                if (el.type != ControlElementType.TRACKPAD) continue
                if (abs(x - el.x) <= 0.22f * el.scale && abs(y - el.y) <= 0.22f * el.scale) return el
            }
        }
        return best
    }

    // ---- entrada ----
    fun onDown(pointerId: Int, x: Float, y: Float) {
        val el = hitTest(x, y) ?: return
        val t = nowMs()
        val g = Gesture(el.id, baseX = el.x, baseY = el.y, downMs = t, lastX = x, lastY = y)
        if (el.type == ControlElementType.STICK && el.options.floating) {
            g.baseX = x; g.baseY = y
        }
        val prev = gestures.put(pointerId, g)
        if (prev != null) releaseGesture(pointerId, prev) // nunca prende ponteiro
        when (el.type) {
            ControlElementType.BUTTON, ControlElementType.RANGE_BUTTON, ControlElementType.TRIGGER -> {
                if (el.toggle) {
                    val wasOn = toggledOn.remove(el.id)
                    if (wasOn != null) {
                        // toggle-off: solta com as MESMAS bindings que ligou.
                        setBindings(el.id, el.bindings, false)
                    } else {
                        setBindings(el.id, el.bindings, true)
                        toggledOn[el.id] = el.bindings.map { it.code to it.target }
                    }
                } else {
                    setBindings(el.id, el.bindings, true)
                    if (el.holdMs > 0) pendingRelease[el.id] = t + el.holdMs
                }
            }
            ControlElementType.D_PAD -> pressDpad(g, el, x, y)
            ControlElementType.STICK -> updateStick(g, el, x, y)
            ControlElementType.TRACKPAD -> {
                // A base do gesto é o PONTO DE TOQUE (não o centro): o
                // tap é medido por deslocamento do dedo, e um segundo
                // dedo pousado fora do centro não pode cancelá-lo.
                g.baseX = x
                g.baseY = y
                val second = gestures.values.count { it.elementId == el.id }
                g.twoFinger = second >= 2
            }
        }
    }

    fun onMove(pointerId: Int, x: Float, y: Float) {
        val g = gestures[pointerId] ?: return
        val el = elementsById[g.elementId] ?: return
        when (el.type) {
            ControlElementType.STICK -> updateStick(g, el, x, y)
            ControlElementType.D_PAD -> pressDpad(g, el, x, y)
            ControlElementType.TRACKPAD -> moveTrackpad(g, el, x, y)
            else -> {}
        }
        g.lastX = x; g.lastY = y
    }

    fun onUp(pointerId: Int) {
        val g = gestures.remove(pointerId) ?: return
        releaseGesture(pointerId, g)
    }

    /** Solta holds vencidos (chamar por frame — barato: mapa quase vazio). */
    fun tick() {
        // Movimento de mouse segurado (C1-04): passo por tick ~20 ms.
        if (heldMove.isNotEmpty()) {
            val (dx, dy) = heldMove.fold(0 to 0) { (ax, ay), code ->
                when (code) {
                    7 -> ax to (ay - 14)
                    8 -> ax to (ay + 14)
                    9 -> (ax - 14) to ay
                    else -> (ax + 14) to ay
                }
            }
            listener.onMouseMove(dx, dy)
        }
        if (pendingRelease.isEmpty()) return
        val t = nowMs()
        val due = pendingRelease.entries.filter { it.value <= t }
        for ((id, _) in due) {
            pendingRelease.remove(id)
            if (toggledOn.containsKey(id)) continue
            val el = elementsById[id] ?: continue
            setBindings(id, el.bindings, false)
        }
    }

    /** Neutraliza TUDO (ciclo de vida: pause/foco/perfil — E-20). */
    fun releaseAll() {
        heldMove.clear()
        gestures.keys.toList().forEach { onUp(it) }
        for ((id, _) in pendingRelease) {
            val el = elementsById[id] ?: continue
            setBindings(id, el.bindings, false)
        }
        pendingRelease.clear()
        for ((id, bindings) in toggledOn) {
            val el = elementsById[id] ?: continue
            setBindings(id, el.bindings, false)
        }
        toggledOn.clear()
    }

    // ---- internals ----
    private fun setBindings(
        elementId: String,
        bindings: List<com.mdgemu.data.ControlBinding>,
        pressed: Boolean,
    ) {
        for (b in bindings) {
            when (b.target) {
                BindingTarget.GAMEPAD -> listener.onPadButton(b.code, pressed)
                BindingTarget.KEYBOARD -> listener.onKey(b.code, pressed)
                BindingTarget.MOUSE -> when (b.code) {
                    // Roda e movimento (C1-04): roda é pulso no press;
                    // movimento direcional fica "segurando" e o tick
                    // traduz em passos de mouse até soltar.
                    5 -> if (pressed) listener.onMouseWheel(1)
                    6 -> if (pressed) listener.onMouseWheel(-1)
                    in 7..10 -> {
                        if (pressed) heldMove.add(b.code) else heldMove.remove(b.code)
                    }
                    else -> listener.onMouseButton(b.code, pressed)
                }
            }
            record(TriggeredBinding(elementId, b.target, b.code, b.label, pressed))
        }
    }

    private fun releaseGesture(pointerId: Int, g: Gesture) {
        val el = elementsById[g.elementId] ?: return
        when (el.type) {
            ControlElementType.BUTTON, ControlElementType.RANGE_BUTTON, ControlElementType.TRIGGER -> {
                if (el.toggle) return // toggle solta só no próximo toque
                if (pendingRelease.containsKey(el.id)) return // hold mantém
                setBindings(el.id, el.bindings, false)
            }
            ControlElementType.D_PAD -> {
                for (d in g.heldDirs) emitDir(el, d, false)
            }
            ControlElementType.STICK -> {
                if (el.options.digital || el.bindings.all { it.target == BindingTarget.KEYBOARD }) {
                    for (d in g.heldDirs) emitDir(el, d, false)
                } else {
                    // Mesmo índice do updateStick: zerar o eixo errado
                    // deixava o stick direito preso no último valor.
                    listener.onPadAxis(stickIndex(el), 0f, 0f)
                }
            }
            ControlElementType.TRACKPAD -> {
                // Tap conta só quando este é o ÚLTIMO dedo do trackpad —
                // sem isto, cada dedo de um toque de dois dedos dispara
                // um clique próprio.
                val others = gestures.values.any { it.elementId == g.elementId }
                if (others) return
                val t = nowMs()
                val dx = abs(g.lastX - g.baseX)
                val dy = abs(g.lastY - g.baseY)
                val tap = t - g.downMs < 180 && dx < 0.015f && dy < 0.015f
                if (tap && el.options.tapClick) {
                    val right = g.twoFinger
                    listener.onMouseButton(if (right) 1 else 0, true)
                    listener.onMouseButton(if (right) 1 else 0, false)
                }
            }
        }
    }

    private fun pressDpad(g: Gesture, el: ControlElement, x: Float, y: Float) {
        val dx = x - el.x
        val dy = y - el.y
        val dirs = mutableListOf<Int>()
        val dead = 0.045f * el.scale
        if (sqrt(dx * dx + dy * dy) < dead) return
        val horizontal = abs(dx) > abs(dy)
        if (horizontal) {
            dirs.add(if (dx > 0) 3 else 2)
            if (el.options.dpad8 && abs(dy) > dead) dirs.add(if (dy > 0) 1 else 0)
        } else {
            dirs.add(if (dy > 0) 1 else 0)
            if (el.options.dpad8 && abs(dx) > dead) dirs.add(if (dx > 0) 3 else 2)
        }
        val newDirs = dirs.filter { it !in g.heldDirs }
        val gone = g.heldDirs.filter { it !in dirs }
        for (d in gone) emitDir(el, d, false)
        for (d in newDirs) emitDir(el, d, true)
        g.heldDirs.clear()
        g.heldDirs.addAll(dirs)
    }

    /** 0=cima 1=baixo 2=esq 3=dir (ordem dos bindings de D-pad/stick). */
    private fun emitDir(el: ControlElement, dir: Int, pressed: Boolean) {
        val b = el.bindings.getOrNull(dir) ?: return
        when (b.target) {
            BindingTarget.GAMEPAD -> listener.onPadButton(b.code, pressed)
            BindingTarget.KEYBOARD -> listener.onKey(b.code, pressed)
            BindingTarget.MOUSE -> listener.onMouseButton(b.code, pressed)
        }
        record(TriggeredBinding(el.id, b.target, b.code, b.label, pressed))
    }

    private fun updateStick(g: Gesture, el: ControlElement, x: Float, y: Float) {
        val o = el.options
        val r = radius(el) * 1.5f
        var nx = (x - g.baseX) / r
        var ny = (y - g.baseY) / r
        val mag = sqrt(nx * nx + ny * ny)
        if (mag > 1f) { nx /= mag; ny /= mag }
        val m2 = sqrt(nx * nx + ny * ny)
        val digital = o.digital || el.bindings.all { it.target == BindingTarget.KEYBOARD }
        if (digital) {
            val dirs = mutableListOf<Int>()
            if (m2 > o.digitalThreshold) {
                if (-ny > o.digitalThreshold * 0.8f) dirs.add(0)
                if (ny > o.digitalThreshold * 0.8f) dirs.add(1)
                if (-nx > o.digitalThreshold * 0.8f) dirs.add(2)
                if (nx > o.digitalThreshold * 0.8f) dirs.add(3)
            }
            for (d in g.heldDirs.filter { it !in dirs }) emitDir(el, d, false)
            for (d in dirs.filter { it !in g.heldDirs }) emitDir(el, d, true)
            g.heldDirs.clear(); g.heldDirs.addAll(dirs)
            return
        }
        // deadzone → saturação → curva
        if (m2 < o.deadzone) {
            if (g.lastQx != 0f || g.lastQy != 0f) {
                listener.onPadAxis(stickIndex(el), 0f, 0f)
                g.lastQx = 0f; g.lastQy = 0f
            }
            return
        }
        val norm = ((m2 - o.deadzone) / (o.saturation - o.deadzone).coerceAtLeast(0.01f)).coerceIn(0f, 1f)
        val curved = norm.pow(o.curve)
        val qx = (nx / m2) * curved
        val qy = (ny / m2) * curved
        val qxn = ((qx * 100).toInt() / 100f)
        val qyn = ((qy * 100).toInt() / 100f)
        if (qxn != g.lastQx || qyn != g.lastQy) {
            listener.onPadAxis(stickIndex(el), qxn.coerceIn(-1f, 1f), qyn.coerceIn(-1f, 1f))
            g.lastQx = qxn; g.lastQy = qyn
        }
    }

    /**
     * Eixo do stick (C1-02): explícito em [ElementOptions.axis], 0/1.
     * Perfis migrados antes do axis existir trazem o stick direito com
     * axis=0 (default) e a ligação GAMEPAD código 1
     * ([com.mdgemu.EmuInput.STICK_RIGHT]) — a ligação manda nesse caso,
     * senão os dois sticks alimentavam o eixo esquerdo.
     */
    private fun stickIndex(el: ControlElement): Int {
        val axis = el.options.axis.coerceIn(0, 1)
        if (axis == 0 && el.bindings.any {
                it.target == BindingTarget.GAMEPAD && it.code == com.mdgemu.EmuInput.STICK_RIGHT
            }
        ) {
            return 1
        }
        return axis
    }

    private fun moveTrackpad(g: Gesture, el: ControlElement, x: Float, y: Float) {
        val dx = x - g.lastX
        val dy = y - g.lastY
        g.lastX = x; g.lastY = y
        val s = el.options.sensitivity
        // Dois dedos é propriedade DO TOQUE, não de um dedo: o primeiro
        // dedo também conta se o outro ainda está na área.
        val isTwo = g.twoFinger || gestures.values.any { it.elementId == el.id && it !== g }
        if (isTwo) {
            // dois dedos: arrasto vertical vira roda; horizontal ignorado.
            val notches = (dy * 40f * s).toInt()
            if (notches != 0) listener.onMouseWheel(-notches)
            return
        }
        val px = (dx * 1200f * s).toInt()
        val py = (dy * 700f * s).toInt()
        if (px != 0 || py != 0) listener.onMouseMove(px, py)
    }
}
