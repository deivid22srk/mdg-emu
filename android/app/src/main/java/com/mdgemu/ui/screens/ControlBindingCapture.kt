package com.mdgemu.ui.screens

import android.view.InputDevice
import android.view.KeyEvent
import com.mdgemu.EmuInput
import com.mdgemu.GamepadInput
import com.mdgemu.data.BindingTarget
import com.mdgemu.data.ControlBinding
import com.mdgemu.data.Dik

/**
 * Captura de ligação da tela dedicada do controle (frente 3): converte
 * um `KeyEvent` nativo em [ControlBinding].
 *
 * Funções puras sobre ints (sem instanciar nada do Android além de
 * constantes) — cobertas por testes de unidade. A tela só extrai
 * `keyCode`/`source`/`unicodeChar` do evento e chama [capture].
 *
 * Prioridade na ambiguidade: um D-pad manda `KEYCODE_DPAD_*` tanto no
 * teclado quanto no gamepad — a origem decide. Um gamepad que se anuncia
 * como teclado ainda é reconhecido pelos `KEYCODE_BUTTON_*`, que um
 * teclado nunca manda.
 */
object ControlBindingCapture {

    /** Teclas do sistema que nunca viram ligação (voltar, volume etc.). */
    fun isSystemKey(keyCode: Int): Boolean = when (keyCode) {
        KeyEvent.KEYCODE_BACK,
        KeyEvent.KEYCODE_HOME,
        KeyEvent.KEYCODE_APP_SWITCH,
        KeyEvent.KEYCODE_VOLUME_UP,
        KeyEvent.KEYCODE_VOLUME_DOWN,
        KeyEvent.KEYCODE_VOLUME_MUTE,
        KeyEvent.KEYCODE_POWER,
        -> true
        else -> false
    }

    /**
     * Converte a próxima tecla em ligação. Devolve `null` quando a tecla
     * não é capturável (sistema, ou fora do catálogo): a tela segue em
     * escuta e avisa, em vez de fechar a captura com nada.
     */
    fun capture(keyCode: Int, source: Int, unicodeChar: Int = 0): ControlBinding? {
        if (isSystemKey(keyCode)) return null
        val fromGamepad =
            (source and InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD ||
                (source and InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK
        if (fromGamepad) {
            GamepadInput.controlFor(keyCode)?.let { code ->
                return ControlBinding(BindingTarget.GAMEPAD, code, gamepadBindingLabel(code))
            }
        }
        keyCodeToDik(keyCode)?.let { dik ->
            return ControlBinding(
                BindingTarget.KEYBOARD,
                dik,
                keyCodeLabel(keyCode) ?: keyCode.toString(),
            )
        }
        if (!fromGamepad) {
            GamepadInput.controlFor(keyCode)?.let { code ->
                return ControlBinding(BindingTarget.GAMEPAD, code, gamepadBindingLabel(code))
            }
        }
        // IME/teclado que entrega o caractere sem keyCode mapeado (ex.:
        // `-`, `=`): o DIK vem do caractere, como no diálogo de nome.
        if (unicodeChar != 0) {
            Dik.forChar(unicodeChar.toChar())?.let { (dik, _) ->
                return ControlBinding(
                    BindingTarget.KEYBOARD,
                    dik,
                    unicodeChar.toChar().uppercase(),
                )
            }
        }
        return null
    }

    /** Rótulo de um botão do gamepad a partir do código [EmuInput]. */
    fun gamepadBindingLabel(code: Int): String = when (code) {
        EmuInput.DPAD_UP -> "↑"
        EmuInput.DPAD_DOWN -> "↓"
        EmuInput.DPAD_LEFT -> "←"
        EmuInput.DPAD_RIGHT -> "→"
        EmuInput.BUTTON_A -> "A"
        EmuInput.BUTTON_B -> "B"
        EmuInput.BUTTON_X -> "X"
        EmuInput.BUTTON_Y -> "Y"
        EmuInput.START -> "Start"
        EmuInput.SELECT -> "Select"
        EmuInput.SHOULDER_L -> "L"
        EmuInput.SHOULDER_R -> "R"
        else -> code.toString()
    }

    /** DIK de um keyCode Android de teclado, ou `null` se fora do catálogo. */
    fun keyCodeToDik(keyCode: Int): Int? = KEYCODE_TO_DIK[keyCode]

    /** Rótulo curto de um keyCode Android de teclado, ou `null`. */
    fun keyCodeLabel(keyCode: Int): String? = KEYCODE_TO_LABEL[keyCode]

    // Uma só tabela (keyCode, DIK, rótulo), espelhando o KEY_CATALOG: os
    // dois mapas derivam dela para não divergirem.
    private val KEY_TABLE: List<Triple<Int, Int, String>> = listOf(
        Triple(KeyEvent.KEYCODE_A, 0x1E, "A"),
        Triple(KeyEvent.KEYCODE_B, 0x30, "B"),
        Triple(KeyEvent.KEYCODE_C, 0x2E, "C"),
        Triple(KeyEvent.KEYCODE_D, 0x20, "D"),
        Triple(KeyEvent.KEYCODE_E, 0x12, "E"),
        Triple(KeyEvent.KEYCODE_F, 0x21, "F"),
        Triple(KeyEvent.KEYCODE_G, 0x22, "G"),
        Triple(KeyEvent.KEYCODE_H, 0x23, "H"),
        Triple(KeyEvent.KEYCODE_I, 0x17, "I"),
        Triple(KeyEvent.KEYCODE_J, 0x24, "J"),
        Triple(KeyEvent.KEYCODE_K, 0x25, "K"),
        Triple(KeyEvent.KEYCODE_L, 0x26, "L"),
        Triple(KeyEvent.KEYCODE_M, 0x32, "M"),
        Triple(KeyEvent.KEYCODE_N, 0x31, "N"),
        Triple(KeyEvent.KEYCODE_O, 0x18, "O"),
        Triple(KeyEvent.KEYCODE_P, 0x19, "P"),
        Triple(KeyEvent.KEYCODE_Q, 0x10, "Q"),
        Triple(KeyEvent.KEYCODE_R, 0x13, "R"),
        Triple(KeyEvent.KEYCODE_S, 0x1F, "S"),
        Triple(KeyEvent.KEYCODE_T, 0x14, "T"),
        Triple(KeyEvent.KEYCODE_U, 0x16, "U"),
        Triple(KeyEvent.KEYCODE_V, 0x2F, "V"),
        Triple(KeyEvent.KEYCODE_W, 0x11, "W"),
        Triple(KeyEvent.KEYCODE_X, 0x2D, "X"),
        Triple(KeyEvent.KEYCODE_Y, 0x15, "Y"),
        Triple(KeyEvent.KEYCODE_Z, 0x2C, "Z"),
        Triple(KeyEvent.KEYCODE_0, 0x0B, "0"),
        Triple(KeyEvent.KEYCODE_1, 0x02, "1"),
        Triple(KeyEvent.KEYCODE_2, 0x03, "2"),
        Triple(KeyEvent.KEYCODE_3, 0x04, "3"),
        Triple(KeyEvent.KEYCODE_4, 0x05, "4"),
        Triple(KeyEvent.KEYCODE_5, 0x06, "5"),
        Triple(KeyEvent.KEYCODE_6, 0x07, "6"),
        Triple(KeyEvent.KEYCODE_7, 0x08, "7"),
        Triple(KeyEvent.KEYCODE_8, 0x09, "8"),
        Triple(KeyEvent.KEYCODE_9, 0x0A, "9"),
        Triple(KeyEvent.KEYCODE_F1, 0x3B, "F1"),
        Triple(KeyEvent.KEYCODE_F2, 0x3C, "F2"),
        Triple(KeyEvent.KEYCODE_F3, 0x3D, "F3"),
        Triple(KeyEvent.KEYCODE_F4, 0x3E, "F4"),
        Triple(KeyEvent.KEYCODE_F5, 0x3F, "F5"),
        Triple(KeyEvent.KEYCODE_F6, 0x40, "F6"),
        Triple(KeyEvent.KEYCODE_F7, 0x41, "F7"),
        Triple(KeyEvent.KEYCODE_F8, 0x42, "F8"),
        Triple(KeyEvent.KEYCODE_F9, 0x43, "F9"),
        Triple(KeyEvent.KEYCODE_F10, 0x44, "F10"),
        Triple(KeyEvent.KEYCODE_F11, 0x45, "F11"),
        Triple(KeyEvent.KEYCODE_F12, 0x46, "F12"),
        Triple(KeyEvent.KEYCODE_DPAD_UP, 0xC8, "↑"),
        Triple(KeyEvent.KEYCODE_DPAD_DOWN, 0xD0, "↓"),
        Triple(KeyEvent.KEYCODE_DPAD_LEFT, 0xCB, "←"),
        Triple(KeyEvent.KEYCODE_DPAD_RIGHT, 0xCD, "→"),
        Triple(KeyEvent.KEYCODE_MOVE_HOME, 0xC7, "Home"),
        Triple(KeyEvent.KEYCODE_MOVE_END, 0xCF, "End"),
        Triple(KeyEvent.KEYCODE_PAGE_UP, 0xC9, "PgUp"),
        Triple(KeyEvent.KEYCODE_PAGE_DOWN, 0xD1, "PgDn"),
        Triple(KeyEvent.KEYCODE_SHIFT_LEFT, 0x2A, "Shift"),
        Triple(KeyEvent.KEYCODE_SHIFT_RIGHT, 0x36, "Shift R"),
        Triple(KeyEvent.KEYCODE_CTRL_LEFT, 0x1D, "Ctrl"),
        Triple(KeyEvent.KEYCODE_CTRL_RIGHT, 0x9D, "Ctrl R"),
        Triple(KeyEvent.KEYCODE_ALT_LEFT, 0x38, "Alt"),
        Triple(KeyEvent.KEYCODE_ALT_RIGHT, 0xB8, "Alt R"),
        Triple(KeyEvent.KEYCODE_CAPS_LOCK, 0x3A, "Caps"),
        Triple(KeyEvent.KEYCODE_ESCAPE, 0x01, "ESC"),
        Triple(KeyEvent.KEYCODE_TAB, 0x0F, "TAB"),
        Triple(KeyEvent.KEYCODE_ENTER, 0x1C, "ENTER"),
        Triple(KeyEvent.KEYCODE_SPACE, 0x39, "SPACE"),
        Triple(KeyEvent.KEYCODE_DEL, 0x0E, "BKSP"),
        Triple(KeyEvent.KEYCODE_FORWARD_DEL, 0xD3, "DEL"),
        Triple(KeyEvent.KEYCODE_INSERT, 0xD2, "INS"),
    )

    private val KEYCODE_TO_DIK: Map<Int, Int> =
        KEY_TABLE.associate { (keyCode, dik, _) -> keyCode to dik }

    private val KEYCODE_TO_LABEL: Map<Int, String> =
        KEY_TABLE.associate { (keyCode, _, label) -> keyCode to label }
}
