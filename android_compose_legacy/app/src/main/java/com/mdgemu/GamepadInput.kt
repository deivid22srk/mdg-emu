package com.mdgemu

import android.view.KeyEvent
import android.view.MotionEvent
import com.mdgemu.data.PhysicalGamepadMapping

/**
 * Entrada do gamepad físico para o guest ([EmuInput]) e para a UI.
 *
 * O mapeamento de botões/eixos é o [PhysicalGamepadMapping] do usuário
 * (padrão = a tabela de sempre); [controlFor] sem mapa mantém o
 * comportamento antigo para os testes existentes.
 */
object GamepadInput {
    /** Todas as ações de botão do guest (para soltar tudo ao desconectar). */
    val ALL_CONTROLS: List<Int> = PhysicalGamepadMapping.MAPPABLE_BUTTONS

    /**
     * Decide se um evento do gamepad físico vai para o guest ou para a UI.
     *
     * Vai para o guest só quando o jogo está rodando E a UI não está
     * capturando o controle (drawer do jogo ou diálogo aberto) E o evento
     * veio do controle ativo ([deviceId] = -1 é "origem desconhecida",
     * aceito — os eventos sintéticos que a Activity gera não têm tecla de
     * gamepad mapeada e não chegam aqui como guest). Em qualquer outro
     * caso o evento segue para o framework — D-pad move o foco, A
     * confirma, B volta — senão o gamepad não opera a UI: a Activity
     * engolia tudo e mandava para o guest mesmo sem jogo rodando
     * (MainActivity, antes desta reforma).
     */
    fun routeToGuest(
        gamepadEnabled: Boolean,
        gameRunning: Boolean,
        uiCapture: Boolean,
        deviceId: Int = -1,
        activeDeviceId: Int = -1,
    ): Boolean = gamepadEnabled && gameRunning && !uiCapture &&
        isActiveDevice(deviceId, activeDeviceId)

    /**
     * `true` quando [deviceId] é o controle ativo. Sem seleção
     * ([activeDeviceId] = -1, "automático") qualquer controle vale; -1
     * como origem também vale (evento sintético/sem dispositivo).
     */
    fun isActiveDevice(deviceId: Int, activeDeviceId: Int): Boolean =
        activeDeviceId == -1 || deviceId == -1 || deviceId == activeDeviceId

    fun controlFor(keyCode: Int): Int? = controlFor(keyCode, PhysicalGamepadMapping.default())

    fun controlFor(keyCode: Int, mapping: PhysicalGamepadMapping): Int? =
        mapping.controlFor(keyCode)

    /**
     * Eixo dominante de [values] (eixo → valor em [-1, 1]): o de maior
     * módulo acima de [threshold], ou `null` quando nenhum passa. Usado
     * pela captura de eixo (qual eixo o usuário moveu) e pelo teste de
     * entrada (qual eixo está se mexendo). Empate fica com o primeiro da
     * iteração — a captura aceita qualquer um deles, o usuário repete o
     * gesto se o vínculo sair no eixo vizinho.
     */
    fun dominantAxis(
        values: Map<Int, Float>,
        threshold: Float = 0.5f,
    ): Int? {
        var bestAxis: Int? = null
        var bestMagnitude = threshold
        for ((axis, value) in values) {
            val magnitude = kotlin.math.abs(value)
            if (magnitude > bestMagnitude) {
                bestMagnitude = magnitude
                bestAxis = axis
            }
        }
        return bestAxis
    }

    /**
     * Rótulo curto de uma tecla de gamepad para a UI (tabela própria, não
     * `KeyEvent.keyCodeToString`: o nome cru — "KEYCODE_BUTTON_A" — não
     * serve para exibir, e a tabela é testável em unidade sem o framework).
     */
    fun keyLabel(keyCode: Int): String = when (keyCode) {
        KeyEvent.KEYCODE_DPAD_UP -> "D-pad cima"
        KeyEvent.KEYCODE_DPAD_DOWN -> "D-pad baixo"
        KeyEvent.KEYCODE_DPAD_LEFT -> "D-pad esquerda"
        KeyEvent.KEYCODE_DPAD_RIGHT -> "D-pad direita"
        KeyEvent.KEYCODE_DPAD_CENTER -> "D-pad centro"
        KeyEvent.KEYCODE_BUTTON_A -> "Botão A"
        KeyEvent.KEYCODE_BUTTON_B -> "Botão B"
        KeyEvent.KEYCODE_BUTTON_X -> "Botão X"
        KeyEvent.KEYCODE_BUTTON_Y -> "Botão Y"
        KeyEvent.KEYCODE_BUTTON_L1 -> "L1"
        KeyEvent.KEYCODE_BUTTON_R1 -> "R1"
        KeyEvent.KEYCODE_BUTTON_L2 -> "L2"
        KeyEvent.KEYCODE_BUTTON_R2 -> "R2"
        KeyEvent.KEYCODE_BUTTON_THUMBL -> "L3"
        KeyEvent.KEYCODE_BUTTON_THUMBR -> "R3"
        KeyEvent.KEYCODE_BUTTON_START -> "Start"
        KeyEvent.KEYCODE_BUTTON_SELECT -> "Select"
        KeyEvent.KEYCODE_BUTTON_MODE -> "Mode"
        KeyEvent.KEYCODE_BUTTON_C -> "Botão C"
        KeyEvent.KEYCODE_BUTTON_Z -> "Botão Z"
        KeyEvent.KEYCODE_ENTER -> "Enter"
        KeyEvent.KEYCODE_ESCAPE -> "Esc"
        else -> "Tecla $keyCode"
    }

    /** Rótulo curto de um eixo ([MotionEvent]) para a UI. */
    fun axisLabel(axis: Int): String = when (axis) {
        MotionEvent.AXIS_X -> "X"
        MotionEvent.AXIS_Y -> "Y"
        MotionEvent.AXIS_Z -> "Z"
        MotionEvent.AXIS_RZ -> "RZ"
        MotionEvent.AXIS_RX -> "RX"
        MotionEvent.AXIS_RY -> "RY"
        MotionEvent.AXIS_HAT_X -> "Hat X"
        MotionEvent.AXIS_HAT_Y -> "Hat Y"
        MotionEvent.AXIS_LTRIGGER -> "Gatilho L"
        MotionEvent.AXIS_RTRIGGER -> "Gatilho R"
        MotionEvent.AXIS_BRAKE -> "Freio"
        MotionEvent.AXIS_GAS -> "Acelerador"
        else -> "Eixo $axis"
    }
}

/**
 * Uma entrada física observada (para o teste de entrada da tela de
 * controle físico): [label] é o que mostrar ("Botão A", "Eixo X") e
 * [detail] o valor, quando há ("0,87").
 */
data class GamepadProbeEvent(val label: String, val detail: String? = null)
