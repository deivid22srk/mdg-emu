package com.mdgemu.ui.components

import com.mdgemu.EmuInput
import com.mdgemu.KEYBOARD_AS_GAMEPAD_KEYS_BY_DIK
import com.mdgemu.KeyboardAsGamepadAction
import com.mdgemu.data.StickDirection
import com.mdgemu.keyboardAsGamepadAxis

/**
 * Inverso do [AnalogKeyMapper]: converte teclas do perfil
 * teclado-como-gamepad em chamadas de gamepad — botões pelo mesmo
 * `nativeInput` ([onInput]) dos botões do overlay de gamepad e o analógico
 * esquerdo pelo mesmo `nativeAxis` ([onAxis]), com o eixo digital montado
 * do conjunto de teclas WASD pressionadas ([keyboardAsGamepadAxis]).
 *
 * Segurar/soltar segue a semântica do overlay do teclado: cada tecla chama
 * [onKey] com o estado pressionado. Ao sair do perfil (o chamador chama
 * [releaseAll] no dispose), tudo que este mapper pressionou é solto —
 * botões com `false` e o eixo zerado — para nada ficar travado no jogo.
 */
class KeyboardAsGamepadMapper(
    private val onInput: (control: Int, pressed: Boolean) -> Unit,
    private val onAxis: (stick: Int, x: Float, y: Float) -> Unit,
) {
    private val pressedButtons = mutableSetOf<Int>()
    private val pressedStick = mutableSetOf<StickDirection>()

    fun onKey(dik: Int, pressed: Boolean) {
        val entry = KEYBOARD_AS_GAMEPAD_KEYS_BY_DIK[dik] ?: return
        when (val action = entry.action) {
            is KeyboardAsGamepadAction.Button -> {
                if (pressed) pressedButtons.add(action.emuInput)
                else pressedButtons.remove(action.emuInput)
                onInput(action.emuInput, pressed)
            }
            is KeyboardAsGamepadAction.StickLeft -> {
                if (pressed) pressedStick.add(action.direction)
                else pressedStick.remove(action.direction)
                val (x, y) = keyboardAsGamepadAxis(pressedStick)
                onAxis(EmuInput.STICK_LEFT, x, y)
            }
        }
    }

    /** Solta todos os botões e zera o eixo que este mapper mantém pressionados. */
    fun releaseAll() {
        for (code in pressedButtons.toList()) {
            onInput(code, false)
        }
        pressedButtons.clear()
        if (pressedStick.isNotEmpty()) {
            pressedStick.clear()
            onAxis(EmuInput.STICK_LEFT, 0f, 0f)
        }
    }
}
