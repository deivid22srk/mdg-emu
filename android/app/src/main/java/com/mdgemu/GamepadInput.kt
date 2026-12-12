package com.mdgemu

import android.view.KeyEvent

/** Mapeamento de teclas de gamepad físico para [EmuInput]. */
object GamepadInput {
    /**
     * Decide se um evento do gamepad físico vai para o guest ou para a UI.
     *
     * Vai para o guest só quando o jogo está rodando E a UI não está
     * capturando o controle (drawer do jogo ou diálogo aberto). Em qualquer
     * outro caso o evento segue para o framework — D-pad move o foco,
     * A confirma, B volta — senão o gamepad não opera a UI: a Activity
     * engolia tudo e mandava para o guest mesmo sem jogo rodando
     * (MainActivity, antes desta reforma).
     */
    fun routeToGuest(
        gamepadEnabled: Boolean,
        gameRunning: Boolean,
        uiCapture: Boolean,
    ): Boolean = gamepadEnabled && gameRunning && !uiCapture

    fun controlFor(keyCode: Int): Int? = when (keyCode) {
        KeyEvent.KEYCODE_DPAD_UP -> EmuInput.DPAD_UP
        KeyEvent.KEYCODE_DPAD_DOWN -> EmuInput.DPAD_DOWN
        KeyEvent.KEYCODE_DPAD_LEFT -> EmuInput.DPAD_LEFT
        KeyEvent.KEYCODE_DPAD_RIGHT -> EmuInput.DPAD_RIGHT
        KeyEvent.KEYCODE_BUTTON_A -> EmuInput.BUTTON_A
        KeyEvent.KEYCODE_BUTTON_B -> EmuInput.BUTTON_B
        KeyEvent.KEYCODE_BUTTON_X -> EmuInput.BUTTON_X
        KeyEvent.KEYCODE_BUTTON_Y -> EmuInput.BUTTON_Y
        KeyEvent.KEYCODE_BUTTON_START -> EmuInput.START
        KeyEvent.KEYCODE_BUTTON_SELECT -> EmuInput.SELECT
        KeyEvent.KEYCODE_BUTTON_L1 -> EmuInput.SHOULDER_L
        KeyEvent.KEYCODE_BUTTON_R1 -> EmuInput.SHOULDER_R
        else -> null
    }
}
