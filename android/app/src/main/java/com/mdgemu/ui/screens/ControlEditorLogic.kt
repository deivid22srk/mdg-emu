package com.mdgemu.ui.screens

import com.mdgemu.EmuInput
import com.mdgemu.data.BindingTarget
import com.mdgemu.data.ControlBinding
import com.mdgemu.data.ControlElement
import com.mdgemu.data.ControlElementShape
import com.mdgemu.data.ControlElementType
import com.mdgemu.data.ControlMode
import com.mdgemu.data.ControlProfile
import com.mdgemu.data.defaultKeyboardLayout
import java.util.UUID
import kotlin.math.roundToInt

/**
 * Lógica pura do editor de perfis de controles (frente 3): grade, criação
 * e padrão. Sem Android e sem Compose — coberta por testes de unidade.
 *
 * O modelo ([ControlProfile]/[ControlElement]/[ControlBinding]) é da
 * frente 1; este arquivo só o consome, nos termos do contrato da frente.
 */

/** Passo da grade do editor (2% da tela): o mesmo passo do MovePad e das
 * ações de mover do canvas, então um nudge nunca sai da grade. */
const val EDITOR_GRID_STEP = 0.02f

/** Encaixa [value] no múltiplo da grade mais próximo, preso a 0..1. */
fun snapToGrid(value: Float, step: Float = EDITOR_GRID_STEP): Float =
    ((value / step).roundToInt() * step).coerceIn(0f, 1f)

/** Prende uma posição de elemento ao intervalo 0..1. */
fun clampPosition(value: Float): Float = value.coerceIn(0f, 1f)

/** Elemento movido de (`dx`, `dy`) em fração da tela, preso a 0..1. */
fun ControlElement.movedBy(dx: Float, dy: Float): ControlElement =
    copy(x = (x + dx).coerceIn(0f, 1f), y = (y + dy).coerceIn(0f, 1f))

/** Elemento com a posição encaixada na grade. */
fun ControlElement.snapped(step: Float = EDITOR_GRID_STEP): ControlElement =
    copy(x = snapToGrid(x, step), y = snapToGrid(y, step))

/**
 * Novo elemento no centro do canvas, sem ligação: o usuário define a
 * ligação na tela dedicada (para onde o editor navega ao criar).
 */
fun newControlElement(
    type: ControlElementType,
    label: String,
    id: String = "el-${UUID.randomUUID()}",
): ControlElement = ControlElement(
    id = id,
    type = type,
    shape = ControlElementShape.CIRCLE,
    x = 0.5f,
    y = 0.5f,
    scale = 1f,
    opacity = 1f,
    bindings = emptyList(),
    label = label,
    toggle = false,
    visible = true,
)

/** Perfil com um elemento substituído pelo de mesmo id. */
fun ControlProfile.withElement(element: ControlElement): ControlProfile =
    copy(elements = elements.map { if (it.id == element.id) element else it })

/** Perfil sem o elemento de [elementId]. */
fun ControlProfile.withoutElement(elementId: String): ControlProfile =
    copy(elements = elements.filterNot { it.id == elementId })

/** Perfil com um elemento a mais. */
fun ControlProfile.withAddedElement(element: ControlElement): ControlProfile =
    copy(elements = elements + element)

/** Perfil com os elementos padrão do modo. */
fun ControlProfile.withDefaultElements(): ControlProfile =
    copy(elements = defaultControlElements(mode))

/**
 * Elementos padrão de um modo — o que "Restaurar padrão" repõe.
 *
 * Derivado dos layouts antigos, para o reset não depender de nada novo:
 * o teclado é o [defaultKeyboardLayout] (20 teclas, mesmas posições e
 * rótulos), e o gamepad espelha os clusters do overlay (D-pad à esquerda,
 * botões em losango à direita, analógicos, ombros e Start/Select). A
 * frente 1 pode substituir isto pela fábrica canônica de padrões quando
 * ela existir — o ponto de troca é só esta função.
 */
fun defaultControlElements(mode: ControlMode): List<ControlElement> = when (mode) {
    ControlMode.KEYBOARD, ControlMode.KEYBOARD_AS_GAMEPAD -> defaultKeyboardElements()
    ControlMode.GAMEPAD -> defaultGamepadElements()
}

private fun defaultKeyboardElements(): List<ControlElement> =
    defaultKeyboardLayout().map { button ->
        ControlElement(
            id = "el-${button.id}",
            type = ControlElementType.BUTTON,
            shape = ControlElementShape.ROUND_RECT,
            x = button.x,
            y = button.y,
            // O `size` antigo multiplica só a largura; o `scale` novo
            // escala o elemento inteiro — mapear um no outro mantém as
            // teclas largas (BKSP/SPACE/ENTER) maiores que as outras.
            scale = button.size,
            opacity = 1f,
            bindings = listOf(
                ControlBinding(BindingTarget.KEYBOARD, button.code, button.label),
            ),
            label = button.label,
            toggle = false,
            visible = true,
        )
    }

private fun defaultGamepadElements(): List<ControlElement> {
    fun button(
        id: String,
        label: String,
        x: Float,
        y: Float,
        vararg bindings: ControlBinding,
    ): ControlElement = ControlElement(
        id = id,
        type = ControlElementType.BUTTON,
        shape = ControlElementShape.CIRCLE,
        x = x,
        y = y,
        scale = 1f,
        opacity = 1f,
        bindings = bindings.toList(),
        label = label,
        toggle = false,
        visible = true,
    )

    fun padBinding(code: Int, label: String) =
        ControlBinding(BindingTarget.GAMEPAD, code, label)

    return listOf(
        ControlElement(
            id = "el-dpad",
            type = ControlElementType.D_PAD,
            shape = ControlElementShape.CIRCLE,
            x = 0.13f,
            y = 0.78f,
            scale = 1f,
            opacity = 1f,
            bindings = listOf(
                padBinding(EmuInput.DPAD_UP, "↑"),
                padBinding(EmuInput.DPAD_DOWN, "↓"),
                padBinding(EmuInput.DPAD_LEFT, "←"),
                padBinding(EmuInput.DPAD_RIGHT, "→"),
            ),
            label = "D-pad",
            toggle = false,
            visible = true,
        ),
        ControlElement(
            id = "el-stick-left",
            type = ControlElementType.STICK,
            shape = ControlElementShape.CIRCLE,
            x = 0.24f,
            y = 0.52f,
            scale = 1f,
            opacity = 1f,
            bindings = emptyList(),
            label = "Analógico esquerdo",
            toggle = false,
            visible = true,
        ),
        ControlElement(
            id = "el-stick-right",
            type = ControlElementType.STICK,
            shape = ControlElementShape.CIRCLE,
            x = 0.76f,
            y = 0.52f,
            scale = 1f,
            opacity = 1f,
            bindings = emptyList(),
            label = "Analógico direito",
            toggle = false,
            visible = true,
        ),
        button("el-y", "Y", 0.87f, 0.63f, padBinding(EmuInput.BUTTON_Y, "Y")),
        button("el-a", "A", 0.87f, 0.93f, padBinding(EmuInput.BUTTON_A, "A")),
        button("el-x", "X", 0.80f, 0.78f, padBinding(EmuInput.BUTTON_X, "X")),
        button("el-b", "B", 0.94f, 0.78f, padBinding(EmuInput.BUTTON_B, "B")),
        button("el-l", "L", 0.06f, 0.10f, padBinding(EmuInput.SHOULDER_L, "L")),
        button("el-r", "R", 0.94f, 0.10f, padBinding(EmuInput.SHOULDER_R, "R")),
        button("el-select", "Select", 0.46f, 0.92f, padBinding(EmuInput.SELECT, "Select")),
        button("el-start", "Start", 0.54f, 0.92f, padBinding(EmuInput.START, "Start")),
    )
}
