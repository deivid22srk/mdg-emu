package com.mdgemu

import kotlin.math.sqrt

/**
 * IDs de controle usados por [NativeBridge.nativeInput] e
 * [NativeBridge.nativeAxis].
 *
 * Os valores espelham o layout de um gamepad DirectInput/XInput (D-Pad, botões
 * de face, start/select, gatilhos), que é o que o HLE de user32/DirectInput do
 * emulador espera. **Mantenha-os sincronizados** com o lado Rust.
 *
 * Convenção: o lado Rust registra o estado "pressionado" a cada evento; um
 * `nativeInput(id, false)` libera o controle. Não há "echo" de keyrepeat.
 *
 * Os analógicos usam outro namespace: [STICK_LEFT]/[STICK_RIGHT] identificam
 * o par de eixos enviado por `nativeAxis(stick, x, y)`, com x/y em [-1, 1]
 * (convenção do MotionEvent: x para a direita, y para baixo).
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

    // Controles novos do DirectInput real (espelham emu-input): clicks de
    // stick e gatilhos com ID próprio — antes os gatilhos físicos
    // colapsavam em SHOULDER_L/R digitais.
    const val STICK_CLICK_L = 13
    const val STICK_CLICK_R = 14
    const val TRIGGER_L = 15
    const val TRIGGER_R = 16

    // Botão Guide (catálogo gamepad v2; BUTTON_COUNT=32 no Rust — IDs
    // genéricos até 31 são válidos via nativeInput, ver catálogo).
    const val GUIDE = 17

    // Analógicos (par de eixos de nativeAxis)
    const val STICK_LEFT = 0
    const val STICK_RIGHT = 1

    /** Zona morta padrão dos analógicos (fração do curso total). */
    const val AXIS_DEAD_ZONE = 0.12f

    /**
     * Aplica a zona morta a um par de eixos e reescala o restante para
     * [0, 1]: dentro da zona morta o resultado é (0, 0); na borda do curso
     * o módulo é 1. Mantém a direção do vetor.
     */
    fun axisWithDeadZone(x: Float, y: Float, deadZone: Float = AXIS_DEAD_ZONE): Pair<Float, Float> {
        val magnitude = sqrt(x * x + y * y)
        if (magnitude < deadZone) return 0f to 0f
        val scale = ((magnitude - deadZone) / (1f - deadZone)).coerceIn(0f, 1f) / magnitude
        return (x * scale) to (y * scale)
    }

    /** Quantiza um eixo para passos de 0,01 (evita inundar o JNI). */
    fun quantizeAxis(value: Float): Float =
        (value * 100f).let { kotlin.math.round(it) / 100f }.coerceIn(-1f, 1f)
}
