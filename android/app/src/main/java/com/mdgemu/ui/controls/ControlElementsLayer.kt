package com.mdgemu.ui.controls

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import com.mdgemu.ui.theme.spacing
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.foundation.layout.offset
import com.mdgemu.data.ControlElement
import com.mdgemu.data.ControlElementType
import com.mdgemu.data.BindingTarget
import kotlin.math.roundToInt

/**
 * RENDERER ÚNICO dos elementos de controle (ADR D4, E-01): o MESMO
 * composable desenha no editor (canvas) e no jogo (overlay). O que se
 * vê no editor é o que roda no jogo.
 *
 * - Coordenadas dos elementos: frações da tela (0..1, centro).
 * - Tamanho: base 54dp (ligação de gamepad/mouse) ou 48dp (teclado) ×
 *   `scale` — a MESMA convenção da prévia do editor (o `scale` migrado
 *   já carrega o multiplicador de cluster do layout antigo).
 * - [engine] != null + [interactive]: os toques alimentam o engine
 *   (multitouch por ponteiro). No editor, interação é de seleção (a
 *   camada de cima cuida) — o visual é idêntico.
 */

/** Base do elemento antes da escala (gamepad/mouse × teclado) — os
 * MESMOS tokens do overlay ([ControlKeyMetrics]), sem literais novos. */
fun elementBaseDp(element: ControlElement): Dp =
    if (element.bindings.any { it.target == BindingTarget.KEYBOARD }) {
        com.mdgemu.ui.components.ControlKeyMetrics.keyboardKeySize
    } else {
        com.mdgemu.ui.components.ControlKeyMetrics.gamepadExtraSize
    }

/** Tamanho do elemento no renderer (quadrado da base × escala). */
fun elementSizeDp(element: ControlElement): Dp =
    elementBaseDp(element) * element.scale

/** Ícones do catálogo (E-10): glifos de texto, sem assets novos. */
val ICON_CATALOG: List<String> = listOf(
    "◎", "✛", "⟳", "⟲", "▲", "▼", "◀", "▶", "★", "⌂", "☰", "⟅", "⟆", "✦", "◉", "⬒",
)

@Composable
private fun elementColor(): Color =
    MaterialTheme.colorScheme.onSurface.copy(alpha = 0.55f)

/**
 * Visual de UM elemento — usado pelo layer do jogo e pelo canvas do
 * editor (mesma função de desenho, E-01).
 */
@Composable
fun ElementVisual(
    element: ControlElement,
    size: Dp,
    pressed: Boolean,
    modifier: Modifier = Modifier,
) {
    val stroke = elementColor()
    val fill = MaterialTheme.colorScheme.surfaceContainerHighest
    val textColor = MaterialTheme.colorScheme.onSurface
    val shape = when (element.shape) {
        com.mdgemu.data.ControlElementShape.CIRCLE -> CircleShape
        com.mdgemu.data.ControlElementShape.SQUARE -> RoundedCornerShape(MaterialTheme.spacing.xs * 1.5f)
        com.mdgemu.data.ControlElementShape.RECT -> RoundedCornerShape(MaterialTheme.spacing.xs * 1.5f)
        else -> RoundedCornerShape(MaterialTheme.spacing.md)
    }
    Box(
        modifier = modifier
            .size(size)
            .alpha(element.opacity)
            .clip(shape)
            .background(fill.copy(alpha = 0.5f))
            .drawBehind {
                val sw = 1.5f * density
                drawRoundRect(
                    color = stroke.copy(alpha = if (pressed) 0.95f else 0.6f),
                    cornerRadius = androidx.compose.ui.geometry.CornerRadius(size.toPx() * 0.14f),
                    style = Stroke(sw),
                )
            },
        contentAlignment = Alignment.Center,
    ) {
        val text = element.icon ?: element.label
        if (text.isNotBlank()) {
            Text(
                text = text,
                style = MaterialTheme.typography.labelLarge,
                color = textColor.copy(alpha = if (pressed) 1f else 0.85f),
                textAlign = TextAlign.Center,
                maxLines = 2,
            )
        }
    }
}

/**
 * A camada inteira de elementos do perfil. No jogo: `[engine]` recebido
 * do chamador (dono do ciclo de vida); aqui só geometria+desenho+toque.
 */
@Composable
fun ControlElementsLayer(
    elements: List<ControlElement>,
    engine: ControlsEngine?,
    modifier: Modifier = Modifier,
    globalOpacity: Float = 1f,
) {
    val density = LocalDensity.current
    val haptics = LocalHapticFeedback.current
    val pressedMap = remember { mutableStateMapOf<String, Boolean>() }
    Box(modifier = modifier.fillMaxSize().alpha(globalOpacity)) {
        androidx.compose.foundation.layout.BoxWithConstraints(Modifier.fillMaxSize()) {
            val widthPx = with(density) { maxWidth.toPx() }
            val heightPx = with(density) { maxHeight.toPx() }
            for (el in elements.filter { it.visible }) {
                val pressed = pressedMap[el.id] == true
                val sizeDp = elementSizeDp(el)
                val visual = @Composable {
                    ElementVisual(
                        element = el,
                        size = sizeDp,
                        pressed = pressed,
                    )
                }
                val gestureMod = if (engine != null) {
                    Modifier.pointerInput(el.id, elements) {
                        awaitEachGesture {
                            val down = awaitFirstDown(requireUnconsumed = false)
                            val px = down.position.x / size.width
                            val py = down.position.y / size.height
                            engine.onDown(down.id.value.toInt(), px, py)
                            pressedMap[el.id] = true
                            if (el.haptic) haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                            while (true) {
                                val event = awaitPointerEvent()
                                val change = event.changes.firstOrNull { it.id == down.id } ?: break
                                if (change.pressed) {
                                    engine.onMove(
                                        change.id.value.toInt(),
                                        change.position.x / size.width,
                                        change.position.y / size.height,
                                    )
                                    change.consume()
                                } else {
                                    engine.onUp(change.id.value.toInt())
                                    pressedMap.remove(el.id)
                                    change.consume()
                                    break
                                }
                            }
                        }
                    }
                } else {
                    Modifier
                }
                Box(
                    modifier = Modifier
                        .offset {
                            IntOffset(
                                (el.x * widthPx - sizeDp.toPx() / 2f).roundToInt(),
                                (el.y * heightPx - sizeDp.toPx() / 2f).roundToInt(),
                            )
                        }
                        .then(gestureMod),
                    contentAlignment = Alignment.Center,
                ) { visual() }
            }
        }
    }
}

