package com.mdgemu.ui.components

import com.mdgemu.data.StickDirection
import com.mdgemu.data.StickKeyMap

/**
 * Mapeia o analógico esquerdo para teclas (ex.: cima=W, esquerda=A,
 * baixo=S, direita=D). Cada eixo é avaliado de forma independente com
 * limiar 0,5 (após a zona morta, que o [AnalogStick] já aplica), então
 * diagonais pressionam duas teclas ao mesmo tempo.
 *
 * As teclas vão para `NativeBridge.nativeKey` (via `sendKey`): o estado de
 * 256 bytes de `emu-input`, que o guest lê pelo `GetDeviceState` do
 * teclado — o mesmo caminho do teclado virtual. Quando o mapeamento é
 * [StickKeyMap.OFF], o analógico volta a mandar o eixo normal e este
 * mapper não é chamado.
 */
class AnalogKeyMapper(
    private val sendKey: (dik: Int, pressed: Boolean) -> Unit,
) {
    private var map: StickKeyMap = StickKeyMap.OFF
    private val pressed = mutableSetOf<StickDirection>()

    /** Troca o mapeamento; trocar solta as teclas do mapeamento anterior. */
    fun setMap(map: StickKeyMap) {
        if (map == this.map) return
        releaseAll()
        this.map = map
    }

    /**
     * Eixos do analógico esquerdo, x/y em [-1, 1] (convenção MotionEvent:
     * x para a direita, y para baixo). Só as direções que cruzam o limiar
     * ficam pressionadas; ao voltar ao centro, soltam.
     */
    fun onAxis(x: Float, y: Float) {
        val active = map
        if (active == StickKeyMap.OFF) return
        val wanted = buildSet {
            if (y < -AXIS_THRESHOLD) add(StickDirection.UP)
            if (y > AXIS_THRESHOLD) add(StickDirection.DOWN)
            if (x < -AXIS_THRESHOLD) add(StickDirection.LEFT)
            if (x > AXIS_THRESHOLD) add(StickDirection.RIGHT)
        }
        for (direction in pressed.toList()) {
            if (direction !in wanted) {
                active.dikFor(direction)?.let { sendKey(it, false) }
                pressed.remove(direction)
            }
        }
        for (direction in wanted) {
            if (direction !in pressed) {
                active.dikFor(direction)?.let { sendKey(it, true) }
                pressed.add(direction)
            }
        }
    }

    /** Solta todas as teclas que este mapper mantém pressionadas. */
    fun releaseAll() {
        for (direction in pressed.toList()) {
            map.dikFor(direction)?.let { sendKey(it, false) }
        }
        pressed.clear()
    }

    companion object {
        private const val AXIS_THRESHOLD = 0.5f
    }
}
