package com.mdgemu.ui.components

import com.mdgemu.data.TouchMouseMode
import kotlin.math.roundToInt
import kotlin.math.sqrt

/**
 * Máquina de gestos do mouse por toque — lógica PURA (sem `android.view`),
 * alimentada por amostras abstratas de ponteiro e testável em JVM. A view
 * (`TouchMouseView`) converte `MotionEvent` — com as amostras históricas
 * passadas ANTES da corrente, em ordem temporal — em chamadas [process];
 * o overlay (`TouchMouseOverlay`) conecta [Output] à ponte JNI.
 *
 * Gestos (o movimento segue o modo do [Config]; cliques/scroll valem nos
 * dois modos):
 * - Mover um dedo → cursor (relativo no trackpad; absoluto no modo
 *   absoluto). Acumulação sub-pixel: movimentos lentos não se perdem — o
 *   resto fracionário carrega entre eventos até virar 1 mick.
 * - Toque curto (soltar antes de [Config.tapTimeoutMs] movendo menos que
 *   [Config.tapSlopPx]) → clique esquerdo.
 * - Toque com dois dedos (rápido e parado) → clique direito.
 * - Toque duplo e segurar (2ª batida dentro de [Config.doubleTapTimeoutMs]
 *   e de [Config.doubleTapSlopPx]) → arrastar: botão esquerdo pressionado
 *   até soltar (a 1ª batida já virou clique — igual ao touchpad real).
 * - Arrastar com dois dedos → scroll (roda; scroll natural: dedos para
 *   cima = conteúdo para cima = entalhes negativos).
 *
 * Qualidade de movimento: controle por pointer ID — o gesto segue o dedo
 * que o começou; dedos extras não deslocam o cursor; se o dedo rastreado
 * levanta com outros ainda na tela, o gesto retargeta para o restante SEM
 * salto (a base passa a ser a posição atual do novo dedo, delta zero).
 * A aceleração usa a velocidade do PRÓPRIO evento (delta/dt) — sem média
 * móvel, sem suavização, sem atraso. Os limiares vêm do `ViewConfiguration`
 * (a view monta o [Config]).
 *
 * Contrato das listas de ponteiros: em `POINTER_DOWN`/`POINTER_UP` o
 * ponteiro que entrou/saiu é o ÚLTIMO da lista (a mesma convenção do
 * `MotionEvent` com `actionIndex` = último).
 *
 * `CANCEL` solta tudo sem clique — nenhum botão preso (o `nativePause`
 * também zera o estado compartilhado no Rust).
 */
class TouchMouseEngine(
    private val config: Config,
    private val output: Output,
) {
    /** Parâmetros do gesto e do mapeamento de espaço (imutáveis por gesto). */
    data class Config(
        val mode: TouchMouseMode,
        val sensitivity: Float,
        val acceleration: Float,
        /** Limiar de toque em px (`ViewConfiguration.getScaledTouchSlop`). */
        val tapSlopPx: Float,
        /** Limiar de proximidade do duplo toque (`getScaledDoubleTapSlop`). */
        val doubleTapSlopPx: Float,
        /** Toque curto: soltar antes disso (ms; base `ViewConfiguration`). */
        val tapTimeoutMs: Long,
        /** Janela do duplo toque (ms; `getDoubleTapTimeout`). */
        val doubleTapTimeoutMs: Long,
        /** Dedos que percorrem este px na tela = 1 entalhe da roda. */
        val scrollNotchPx: Float,
        /** Tamanho da superfície de toque (px do view). */
        val surfaceWidth: Int,
        val surfaceHeight: Int,
        /** Tamanho do jogo (backbuffer/display do guest) em px. */
        val gameWidth: Int,
        val gameHeight: Int,
    )

    /** Saída: os mesmos caminhos que a ponte JNI expõe ao núcleo. */
    interface Output {
        /** Movimento relativo em micks do guest. */
        fun onMouseMove(dx: Int, dy: Int)

        /** Posição absoluta do cursor em coords do guest. */
        fun onMouseAbs(x: Int, y: Int)

        /** Botão (0 = esquerdo, 1 = direito) pressionado/solto. */
        fun onMouseButton(index: Int, pressed: Boolean)

        /** Roda em entalhes (positivo = para frente). */
        fun onMouseWheel(notches: Int)
    }

    /** Uma amostra de ponteiro: id do dedo e posição na superfície. */
    data class Pointer(val id: Int, val x: Float, val y: Float)

    /** Ações: os casos do `MotionEvent` que o gesto usa. */
    enum class Action { DOWN, MOVE, UP, CANCEL, POINTER_DOWN, POINTER_UP }

    private enum class Gesture { NONE, PENDING, DRAG, SCROLL }

    // Estado do gesto corrente.
    private var gesture = Gesture.NONE
    private var trackedId = -1
    private var downTimeMs = 0L
    private var lastX = 0f
    private var lastY = 0f
    private var lastTimeMs = 0L
    private var totalMovement = 0f
    private var pointersDown = 0
    private var twoFingerGesture = false
    private var scrolled = false
    private var scrollAccum = 0f

    // Acumulação sub-pixel do movimento (o resto carrega para o próximo
    // evento — movimentos lentos somam frações até virar 1 mick).
    private var accumX = 0f
    private var accumY = 0f

    // Último toque concluído como clique (para o duplo toque e segurar).
    private var lastTapUpTime = -1L
    private var lastTapX = 0f
    private var lastTapY = 0f

    // Posição corrente do cursor no guest (modo absoluto e o cursor por
    // software da view).
    var cursorGuestX = 0f
        private set
    var cursorGuestY = 0f
        private set

    /**
     * Processa um evento (uma amostra histórica ou a corrente). As
     * históricas chegam antes da corrente, em ordem temporal — para o
     * engine são movimentos como outro qualquer (é o que entrega deltas
     * suaves em painéis de 120 Hz+).
     */
    fun process(action: Action, timeMs: Long, pointers: List<Pointer>) {
        val primary = pointers.firstOrNull { it.id == trackedId }
        when (action) {
            Action.DOWN -> {
                pointersDown = pointers.size
                startGesture(pointers.first(), timeMs)
            }
            Action.POINTER_DOWN -> {
                pointersDown = pointers.size
                if (gesture == Gesture.PENDING && pointersDown == 2 &&
                    totalMovement <= config.tapSlopPx
                ) {
                    // Segundo dedo cedo e quase parado: vira gesto de dois
                    // dedos (clique direito se terminar rápido e parado;
                    // scroll se arrastar).
                    twoFingerGesture = true
                    gesture = Gesture.SCROLL
                    scrollAccum = 0f
                    primary?.let { retarget(it, timeMs) }
                }
                // Segundo dedo durante DRAG: ignorado — o arrasto segue o
                // dedo rastreado. Em NONE (gesto já encerrado): também.
            }
            Action.MOVE -> {
                if (gesture == Gesture.NONE) return
                if (primary != null) {
                    val dx = primary.x - lastX
                    val dy = primary.y - lastY
                    val dt = (timeMs - lastTimeMs).coerceAtLeast(1)
                    lastX = primary.x
                    lastY = primary.y
                    lastTimeMs = timeMs
                    totalMovement += sqrt(dx * dx + dy * dy)
                    when (gesture) {
                        Gesture.PENDING, Gesture.DRAG -> deliverMove(dx, dy, dt)
                        Gesture.SCROLL -> deliverScroll(dy)
                        Gesture.NONE -> {}
                    }
                } else if (pointers.isNotEmpty()) {
                    // O dedo rastreado já levantou (POINTER_UP chegou em
                    // outro pedido): retargeta sem salto.
                    retarget(pointers.first(), timeMs)
                }
            }
            Action.POINTER_UP -> {
                pointersDown = (pointersDown - 1).coerceAtLeast(0)
                val lifted = pointers.lastOrNull()
                when (gesture) {
                    Gesture.DRAG -> {
                        // Arrasto termina quando o dedo rastreado levanta;
                        // um dedo extra levantando não interrompe.
                        if (lifted?.id == trackedId) {
                            val rest = pointers.dropLast(1)
                            if (rest.isNotEmpty()) {
                                retarget(rest.first(), timeMs)
                            } else {
                                endGesture(releaseDrag = true)
                            }
                        }
                    }
                    Gesture.SCROLL -> {
                        // Com dois dedos, o primeiro levantamento encerra o
                        // gesto: rápido e parado = clique direito; senão
                        // foi scroll (já emitido) e não há clique.
                        if (pointersDown <= 1) {
                            endTwoFingerGesture(timeMs)
                        } else if (lifted?.id == trackedId) {
                            pointers.dropLast(1).firstOrNull()?.let { retarget(it, timeMs) }
                        }
                    }
                    Gesture.PENDING -> {
                        // O dedo rastreado levantou com outro ainda na
                        // tela (depois do segundo dedo cedo demais para o
                        // limiar? não chega aqui: POINTER_DOWN vira
                        // SCROLL); sem outro dedo é o próprio UP.
                        if (pointersDown == 0) endSingleTap(timeMs)
                    }
                    Gesture.NONE -> {}
                }
            }
            Action.UP -> {
                pointersDown = 0
                when (gesture) {
                    Gesture.PENDING -> endSingleTap(timeMs)
                    Gesture.SCROLL -> endTwoFingerGesture(timeMs)
                    Gesture.DRAG -> endGesture(releaseDrag = true)
                    Gesture.NONE -> {}
                }
            }
            Action.CANCEL -> cancelGesture()
        }
    }

    /** Começa um gesto no dedo [pointer]; detecta o duplo-toque-e-segurar. */
    private fun startGesture(pointer: Pointer, timeMs: Long) {
        val doubleTap = lastTapUpTime > 0 &&
            timeMs - lastTapUpTime <= config.doubleTapTimeoutMs &&
            distance(pointer.x, pointer.y, lastTapX, lastTapY) <= config.doubleTapSlopPx
        trackedId = pointer.id
        downTimeMs = timeMs
        lastTimeMs = timeMs
        lastX = pointer.x
        lastY = pointer.y
        totalMovement = 0f
        twoFingerGesture = false
        scrolled = false
        scrollAccum = 0f
        accumX = 0f
        accumY = 0f
        if (doubleTap) {
            gesture = Gesture.DRAG
            output.onMouseButton(0, true)
        } else {
            gesture = Gesture.PENDING
            if (config.mode == TouchMouseMode.ABSOLUTE) {
                deliverAbsolute(pointer.x, pointer.y)
            }
        }
    }

    /** Retargeta o gesto para outro dedo, SEM mover o cursor. */
    private fun retarget(pointer: Pointer, timeMs: Long) {
        trackedId = pointer.id
        lastX = pointer.x
        lastY = pointer.y
        lastTimeMs = timeMs
        // totalMovement segue acumulado — o retarget não transforma um
        // gesto movimentado em clique.
    }

    /** Movimento relativo (trackpad): escala, sensibilidade, aceleração. */
    private fun deliverMove(dx: Float, dy: Float, dtMs: Long) {
        if (config.mode == TouchMouseMode.ABSOLUTE) {
            deliverAbsolute(lastX, lastY)
            return
        }
        val gain = if (config.acceleration > 0f) {
            val speed = sqrt(dx * dx + dy * dy) / dtMs // px/ms deste evento
            1f + config.acceleration * (speed / SPEED_REFERENCE).coerceIn(0f, 1f)
        } else {
            1f
        }
        // Escala: o dedo percorrendo a superfície toda atravessa a largura
        // do jogo inteiro (independente de letterbox).
        val scale = guestScaleX()
        accumX += dx * scale * config.sensitivity * gain
        accumY += dy * scale * config.sensitivity * gain
        val emitX = accumX.roundToInt()
        val emitY = accumY.roundToInt()
        if (emitX != 0 || emitY != 0) {
            accumX -= emitX
            accumY -= emitY
            output.onMouseMove(emitX, emitY)
            cursorGuestX = cursorGuestX.coerceInGuestX() + emitX
            cursorGuestY = cursorGuestY.coerceInGuestY() + emitY
            cursorGuestX = cursorGuestX.coerceInGuestX()
            cursorGuestY = cursorGuestY.coerceInGuestY()
        }
    }

    /** Movimento absoluto: mapeia o toque pela área do jogo na superfície. */
    private fun deliverAbsolute(touchX: Float, touchY: Float) {
        val (x, y) = mapToGuest(touchX, touchY)
        cursorGuestX = x
        cursorGuestY = y
        output.onMouseAbs(x.roundToInt(), y.roundToInt())
    }

    /** Scroll com dois dedos: acumula e emite entalhes (scroll natural). */
    private fun deliverScroll(dy: Float) {
        scrollAccum += dy
        val notches = (scrollAccum / config.scrollNotchPx).roundToInt()
        if (notches != 0) {
            scrollAccum -= notches * config.scrollNotchPx
            scrolled = true
            // Scroll natural: dedos para cima (dy<0 → notches<0) = conteúdo
            // para cima = roda PARA FRENTE (entalhe positivo, +120), como
            // nos touchpads modernos. O sinal do entalhe é invertido aqui.
            output.onMouseWheel(-notches)
        }
    }

    /** Fim de um toque de UM dedo: clique esquerdo se curto e parado. */
    private fun endSingleTap(timeMs: Long) {
        val quick = totalMovement <= config.tapSlopPx &&
            (timeMs - downTimeMs) < config.tapTimeoutMs
        if (quick) {
            output.onMouseButton(0, true)
            output.onMouseButton(0, false)
            lastTapUpTime = timeMs
            lastTapX = lastX
            lastTapY = lastY
        } else {
            lastTapUpTime = -1L
        }
        endGesture(releaseDrag = false)
    }

    /** Fim de um gesto de DOIS dedos: clique direito se curto e parado. */
    private fun endTwoFingerGesture(timeMs: Long) {
        val quick = !scrolled &&
            totalMovement <= config.tapSlopPx &&
            (timeMs - downTimeMs) < config.tapTimeoutMs
        if (quick && twoFingerGesture) {
            output.onMouseButton(1, true)
            output.onMouseButton(1, false)
        }
        lastTapUpTime = -1L
        endGesture(releaseDrag = false)
    }

    private fun endGesture(releaseDrag: Boolean) {
        if (releaseDrag && gesture == Gesture.DRAG) output.onMouseButton(0, false)
        gesture = Gesture.NONE
        trackedId = -1
        pointersDown = 0
        twoFingerGesture = false
        scrolled = false
    }

    /** ACTION_CANCEL: solta tudo, sem clique — nenhum botão fica preso. */
    fun cancelGesture() {
        if (gesture == Gesture.DRAG) output.onMouseButton(0, false)
        endGesture(releaseDrag = false)
        scrollAccum = 0f
    }

    /** Escala de superfície → guest (trackpad), pela largura do jogo. */
    private fun guestScaleX(): Float =
        if (config.surfaceWidth > 0 && config.gameWidth > 0) {
            config.gameWidth.toFloat() / config.surfaceWidth
        } else {
            1f
        }

    /**
     * Mapeia o toque para coords do guest pela área do jogo na superfície
     * (letterbox — a mesma fórmula do backend Vulkan, `letterbox_rect`:
     * caber por inteiro, centrado). Fora da área = preso na borda.
     */
    fun mapToGuest(touchX: Float, touchY: Float): Pair<Float, Float> {
        val gw = config.gameWidth
        val gh = config.gameHeight
        val sw = config.surfaceWidth
        val sh = config.surfaceHeight
        if (gw <= 0 || gh <= 0 || sw <= 0 || sh <= 0) return touchX to touchY
        val scale = minOf(sw.toFloat() / gw, sh.toFloat() / gh)
        val lbW = gw * scale
        val lbH = gh * scale
        val lbX = (sw - lbW) / 2f
        val lbY = (sh - lbH) / 2f
        val gx = ((touchX - lbX) / lbW * gw).coerceIn(0f, (gw - 1).toFloat())
        val gy = ((touchY - lbY) / lbH * gh).coerceIn(0f, (gh - 1).toFloat())
        return gx to gy
    }

    /** Inverso do mapeamento: coords do guest → posição na superfície. */
    fun guestToSurface(gx: Float, gy: Float): Pair<Float, Float> {
        val gw = config.gameWidth
        val gh = config.gameHeight
        val sw = config.surfaceWidth
        val sh = config.surfaceHeight
        if (gw <= 0 || gh <= 0 || sw <= 0 || sh <= 0) return gx to gy
        val scale = minOf(sw.toFloat() / gw, sh.toFloat() / gh)
        val lbW = gw * scale
        val lbH = gh * scale
        val lbX = (sw - lbW) / 2f
        val lbY = (sh - lbH) / 2f
        return (lbX + gx * lbW / gw) to (lbY + gy * lbH / gh)
    }

    private fun Float.coerceInGuestX(): Float =
        coerceIn(0f, (config.gameWidth - 1).coerceAtLeast(0).toFloat())

    private fun Float.coerceInGuestY(): Float =
        coerceIn(0f, (config.gameHeight - 1).coerceAtLeast(0).toFloat())

    private fun distance(x1: Float, y1: Float, x2: Float, y2: Float): Float =
        sqrt((x1 - x2) * (x1 - x2) + (y1 - y2) * (y1 - y2))

    private companion object {
        /** Velocidade (px/ms) em que a aceleração atinge o ganho máximo. */
        const val SPEED_REFERENCE = 3f
    }
}
