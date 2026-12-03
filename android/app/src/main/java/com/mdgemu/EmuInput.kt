package com.mdgemu

/**
 * IDs de controle usados por [NativeBridge.nativeInput].
 *
 * Os valores espelham o layout de um gamepad DirectInput/XInput (D-Pad, botões
 * de face, start/select, gatilhos), que é o que o HLE de user32/DirectInput do
 * emulador espera. **Mantenha-os sincronizados** com o lado Rust.
 *
 * Convenção: o lado Rust registra o estado "pressionado" a cada evento; um
 * `nativeInput(id, false)` libera o controle. Não há "echo" de keyrepeat.
 */
object EmuInput {
    // D-Pad
    const val DPAD_UP = 1
    const val DPAD_DOWN = 2
    const val DPAD_LEFT = 3
    const val DPAD_RIGHT = 4

    // Botões de face
    const val BUTTON_A = 5
    const val BUTTON_B = 6
    const val BUTTON_X = 7
    const val BUTTON_Y = 8

    // Sistema
    const val START = 9
    const val SELECT = 10
    const val SHOULDER_L = 11
    const val SHOULDER_R = 12
}
