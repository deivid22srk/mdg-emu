package com.mdgemu

import com.mdgemu.data.Dik
import com.mdgemu.data.LAYOUT_REFERENCE_HEIGHT_DP
import com.mdgemu.data.LAYOUT_REFERENCE_WIDTH_DP
import com.mdgemu.data.StickDirection
import kotlin.math.sqrt

/**
 * Perfil "teclado como gamepad" ([com.mdgemu.data.ControlMode.KEYBOARD_AS_GAMEPAD]):
 * o overlay é o teclado virtual, mas cada tecla dispara um botão/eixo do
 * gamepad pelo MESMO caminho que os botões do [com.mdgemu.ui.components.GamepadOverlay]
 * já usam — [NativeBridge.nativeInput] com os códigos de [EmuInput] para
 * botões/d-pad/ombros/sistema e [NativeBridge.nativeAxis] com
 * [EmuInput.STICK_LEFT] para o analógico. Nenhum caminho de input novo no
 * Rust/JNI: é só outra origem Kotlin para as mesmas chamadas.
 *
 * Keymap (fixo neste perfil; os outros dois modos seguem editáveis):
 *
 * | Tecla      | Gamepad                                   |
 * |------------|-------------------------------------------|
 * | W/A/S/D    | analógico esquerdo (eixo digital ±1)      |
 * | ↑/↓/←/→    | D-pad                                     |
 * | I/J/K/L    | Y/X/A/B (losango: I em cima, J à esquerda, |
 * |            | L à direita, K embaixo — como o Xbox)     |
 * | Q / E      | LB / RB (ombro esquerdo/direito)          |
 * | ENTER      | Start                                     |
 * | ESC        | Select (Back)                             |
 *
 * Limites do caminho atual, documentados de propósito:
 * - Não há códigos LT/RT distintos em [EmuInput] (só LB/RB), então 1/2 não
 *   disparam nada neste perfil.
 * - O analógico é digital: cada tecla vale ±1 no eixo (diagonais são
 *   normalizadas para módulo 1). Não há gradação proporcional de um
 *   teclado de toque — o caminho aceitaria qualquer valor em [-1, 1] via
 *   `nativeAxis`, mas tecla só tem dois estados.
 * - Sem analógico direito neste perfil (as setas são o D-pad); o analógico
 *   direito físico continua funcionando pelo caminho normal.
 */

/** O que uma tecla do perfil teclado-como-gamepad dispara no gamepad. */
sealed interface KeyboardAsGamepadAction {
    /** Botão discreto: código de [EmuInput], via `nativeInput`. */
    data class Button(val emuInput: Int) : KeyboardAsGamepadAction

    /** Direção do analógico esquerdo: entra no vetor de eixos via `nativeAxis`. */
    data class StickLeft(val direction: StickDirection) : KeyboardAsGamepadAction
}

/**
 * Uma tecla do perfil: DIK que o overlay entrega, rótulos exibidos (tecla em
 * cima, função do gamepad embaixo), descrição para leitores de tela e o
 * centro em fração da tela (mesma convenção de `ControlButton`: dp na tela
 * de referência de [defaultKeyboardLayout], convertidos aqui).
 */
data class KeyboardAsGamepadKey(
    val dik: Int,
    val keyLabel: String,
    val padLabel: String,
    val description: String,
    val action: KeyboardAsGamepadAction,
    val x: Float,
    val y: Float,
    val size: Float = 1f,
)

/**
 * Eixo do analógico esquerdo a partir das direções pressionadas: cada
 * direção vale ±1 (x para a direita, y para baixo, convenção do
 * `nativeAxis`); diagonais são normalizadas para módulo 1. Direções
 * opostas simultâneas se anulam.
 */
fun keyboardAsGamepadAxis(directions: Set<StickDirection>): Pair<Float, Float> {
    var x = 0f
    var y = 0f
    if (StickDirection.LEFT in directions) x -= 1f
    if (StickDirection.RIGHT in directions) x += 1f
    if (StickDirection.UP in directions) y -= 1f
    if (StickDirection.DOWN in directions) y += 1f
    val magnitude = sqrt(x * x + y * y)
    return if (magnitude > 1f) (x / magnitude) to (y / magnitude) else x to y
}

/** Teclas do perfil, nos centros em dp da tela de referência (800×360). */
val KEYBOARD_AS_GAMEPAD_KEYS: List<KeyboardAsGamepadKey> = buildList {
    fun key(
        dik: Int,
        keyLabel: String,
        padLabel: String,
        description: String,
        action: KeyboardAsGamepadAction,
        centerXDp: Float,
        centerYDp: Float,
    ) {
        add(
            KeyboardAsGamepadKey(
                dik = dik,
                keyLabel = keyLabel,
                padLabel = padLabel,
                description = description,
                action = action,
                x = centerXDp / LAYOUT_REFERENCE_WIDTH_DP,
                y = centerYDp / LAYOUT_REFERENCE_HEIGHT_DP,
            ),
        )
    }

    // Ombros nos cantos superiores, como no overlay do gamepad.
    key(Dik.Q, "Q", "LB", "Tecla Q: ombro esquerdo (LB)", KeyboardAsGamepadAction.Button(EmuInput.SHOULDER_L), 40f, 104f)
    key(Dik.E, "E", "RB", "Tecla E: ombro direito (RB)", KeyboardAsGamepadAction.Button(EmuInput.SHOULDER_R), 760f, 104f)
    // Sistema no centro da faixa superior.
    key(Dik.ESCAPE, "ESC", "SELECT", "Tecla ESC: Select (Back)", KeyboardAsGamepadAction.Button(EmuInput.SELECT), 346f, 104f)
    key(Dik.RETURN, "ENTER", "START", "Tecla ENTER: Start", KeyboardAsGamepadAction.Button(EmuInput.START), 454f, 104f)

    // Analógico esquerdo: cruz W/A/S/D no canto inferior esquerdo.
    key(Dik.W, "W", "LS↑", "Tecla W: analógico esquerdo para cima", KeyboardAsGamepadAction.StickLeft(StickDirection.UP), 110f, 176f)
    key(Dik.A, "A", "LS←", "Tecla A: analógico esquerdo para a esquerda", KeyboardAsGamepadAction.StickLeft(StickDirection.LEFT), 56f, 230f)
    key(Dik.D, "D", "LS→", "Tecla D: analógico esquerdo para a direita", KeyboardAsGamepadAction.StickLeft(StickDirection.RIGHT), 164f, 230f)
    key(Dik.S, "S", "LS↓", "Tecla S: analógico esquerdo para baixo", KeyboardAsGamepadAction.StickLeft(StickDirection.DOWN), 110f, 284f)

    // D-pad: cruz de setas ao lado do analógico.
    key(Dik.UP, "↑", "↑", "Seta para cima: D-pad para cima", KeyboardAsGamepadAction.Button(EmuInput.DPAD_UP), 272f, 176f)
    key(Dik.LEFT, "←", "←", "Seta para a esquerda: D-pad para a esquerda", KeyboardAsGamepadAction.Button(EmuInput.DPAD_LEFT), 218f, 230f)
    key(Dik.RIGHT, "→", "→", "Seta para a direita: D-pad para a direita", KeyboardAsGamepadAction.Button(EmuInput.DPAD_RIGHT), 326f, 230f)
    key(Dik.DOWN, "↓", "↓", "Seta para baixo: D-pad para baixo", KeyboardAsGamepadAction.Button(EmuInput.DPAD_DOWN), 272f, 284f)

    // Botões de face: losango I/J/K/L no canto inferior direito
    // (I = Y em cima, J = X à esquerda, L = B à direita, K = A embaixo).
    key(Dik.I, "I", "Y", "Tecla I: botão Y", KeyboardAsGamepadAction.Button(EmuInput.BUTTON_Y), 690f, 176f)
    key(Dik.J, "J", "X", "Tecla J: botão X", KeyboardAsGamepadAction.Button(EmuInput.BUTTON_X), 636f, 230f)
    key(Dik.L, "L", "B", "Tecla L: botão B", KeyboardAsGamepadAction.Button(EmuInput.BUTTON_B), 744f, 230f)
    key(Dik.K, "K", "A", "Tecla K: botão A", KeyboardAsGamepadAction.Button(EmuInput.BUTTON_A), 690f, 284f)
}

/** Índice por DIK para o mapper do perfil (um DIK por tecla, sem repetição). */
val KEYBOARD_AS_GAMEPAD_KEYS_BY_DIK: Map<Int, KeyboardAsGamepadKey> =
    KEYBOARD_AS_GAMEPAD_KEYS.associateBy { it.dik }
