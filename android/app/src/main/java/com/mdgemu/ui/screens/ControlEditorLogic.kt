package com.mdgemu.ui.screens

import com.mdgemu.data.ControlElement
import com.mdgemu.data.ControlElementShape
import com.mdgemu.data.ControlElementType
import com.mdgemu.data.ControlMode
import com.mdgemu.data.ControlProfile
import com.mdgemu.data.defaultProfileFor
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
 * A fábrica canônica da frente 1 ([defaultProfileFor]): os padrões são
 * os layouts atuais migrados sem perda (ver data/ControlProfiles.kt) —
 * o teclado é o layout de 20 teclas, o gamepad espelha os clusters do
 * overlay (D-pad, face, analógicos, ombros e sistema). Nada aqui duplica
 * essa derivação.
 */
fun defaultControlElements(mode: ControlMode): List<ControlElement> =
    defaultProfileFor(mode).elements
