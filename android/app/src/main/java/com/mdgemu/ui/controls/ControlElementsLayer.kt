package com.mdgemu.ui.controls

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import com.mdgemu.data.BindingTarget
import com.mdgemu.data.ControlElement
import com.mdgemu.data.ControlElementShape
import com.mdgemu.data.ControlElementType
import com.mdgemu.ui.components.ControlKeyMetrics
import com.mdgemu.ui.theme.spacing
import kotlin.math.roundToInt

/**
 * RENDERER dos elementos de controle no jogo (overlay) e no modo Testar
 * do editor. O canvas de edição tem desenho próprio (tema claro/escuro
 * da tela); aqui o fundo é o jogo, então a paleta é a do overlay
 * legado ([com.mdgemu.ui.components.GamepadOverlay]): preto translúcido
 * com traço/texto brancos, discreto sobre qualquer frame. A versão
 * anterior usava `surfaceContainerHighest`/`onSurface` do tema — no
 * tema claro, círculos quase brancos e opacos sobre o jogo, com o
 * rótulo longo do elemento ("Analógico esquerdo") em `labelLarge`
 * dentro do círculo: o overlay gigante que o usuário rejeitou.
 *
 * - Coordenadas dos elementos: frações da tela (0..1, centro).
 * - Tamanho: base 54dp (gamepad/mouse) ou 48dp (teclado) × `scale` ×
 *   [touchScale] do usuário — a mesma convenção do overlay legado e da
 *   prévia do editor ([elementPreviewSize] no editor), incluindo a
 *   pílula SELECT/START mais larga que alta
 *   ([ControlKeyMetrics.gamepadPillWidthFactor]) e a tecla de teclado
 *   larga (largura × scale, altura fixa). Sem isso SELECT/START viravam
 *   quadrados de 42dp e o rótulo quebrava em duas linhas.
 * - Stick e D-pad não desenham texto: knob central e cruz, como no
 *   editor/legado. O rótulo longo continua existindo no dado (nome do
 *   elemento no editor/acessibilidade), só não é pintado no jogo.
 * - [engine] != null + [interactive]: os toques alimentam o engine
 *   (multitouch por ponteiro), em frações DA TELA — o engine faz
 *   hit-test contra `element.x/y` (fração da tela). A versão anterior
 *   mandava a posição relativa ao próprio elemento (0..1 local), então
 *   o hit-test procurava um elemento perto de (localX, localY) e o
 *   toque caía no elemento errado ou em nenhum.
 */

/** Base do elemento antes da escala (gamepad/mouse × teclado). */
fun elementBaseDp(element: ControlElement): Dp =
    if (element.bindings.any { it.target == BindingTarget.KEYBOARD }) {
        ControlKeyMetrics.keyboardKeySize
    } else {
        ControlKeyMetrics.gamepadExtraSize
    }

/** Tamanho (largura × altura) do elemento no renderer. */
fun elementSizeDp(element: ControlElement, touchScale: Float = 1f): Pair<Dp, Dp> {
    val unit = elementBaseDp(element) * ControlKeyMetrics.clampTouchScale(touchScale)
    return when (element.type) {
        ControlElementType.TRACKPAD -> {
            val side = unit * element.scale
            (side * 1.6f) to (side * 1.1f)
        }
        ControlElementType.STICK, ControlElementType.D_PAD -> {
            val side = unit * element.scale
            side to side
        }
        ControlElementType.BUTTON, ControlElementType.RANGE_BUTTON, ControlElementType.TRIGGER -> {
            val keyboardBound = element.bindings.any { it.target == BindingTarget.KEYBOARD }
            if (keyboardBound) {
                unit * element.scale to unit
            } else if (element.shape == ControlElementShape.ROUND_RECT && element.scale < 1f) {
                // Pílula (SELECT/START): largura pelo fator do legado,
                // para o rótulo caber numa linha só.
                val height = unit * element.scale
                height * ControlKeyMetrics.gamepadPillWidthFactor to height
            } else {
                val side = unit * element.scale
                side to side
            }
        }
    }
}

/** Ícones do catálogo (E-10): glifos de texto, sem assets novos. */
val ICON_CATALOG: List<String> = listOf(
    "◎", "✛", "⟳", "⟲", "▲", "▼", "◀", "▶", "★", "⌂", "☰", "⟅", "⟆", "✦", "◉", "⬒",
)

// Paleta do overlay legado: sobre o jogo, não sobre o tema do app.
private val OverlayFill = Color.Black.copy(alpha = 0.30f)
private val OverlayFillPressed = Color.Black.copy(alpha = 0.45f)
private val OverlayStroke = Color.White.copy(alpha = 0.65f)
private val OverlayStrokePressed = Color.White.copy(alpha = 0.95f)
private val OverlayDetail = Color.White.copy(alpha = 0.35f)

/**
 * Visual de UM elemento sobre o jogo. [width]/[height] vêm de
 * [elementSizeDp] (a pílula e a tecla larga não são quadradas).
 */
@Composable
fun ElementVisual(
    element: ControlElement,
    width: Dp,
    height: Dp,
    pressed: Boolean,
    modifier: Modifier = Modifier,
) {
    val shape = when (element.shape) {
        ControlElementShape.CIRCLE -> CircleShape
        ControlElementShape.SQUARE -> RoundedCornerShape(MaterialTheme.spacing.xs * 1.5f)
        ControlElementShape.RECT -> RoundedCornerShape(MaterialTheme.spacing.xs * 1.5f)
        else -> RoundedCornerShape(50)
    }
    Box(
        modifier = modifier
            .size(width, height)
            .alpha(element.opacity)
            .clip(shape)
            .background(if (pressed) OverlayFillPressed else OverlayFill)
            .drawBehind {
                val sw = 1.5f * density
                drawRoundRect(
                    color = if (pressed) OverlayStrokePressed else OverlayStroke,
                    cornerRadius = CornerRadius(size.minDimension * 0.5f),
                    style = Stroke(sw),
                )
            },
        contentAlignment = Alignment.Center,
    ) {
        when (element.type) {
            ControlElementType.STICK -> Box(
                Modifier
                    .fillMaxSize(0.44f)
                    .clip(CircleShape)
                    .background(OverlayDetail)
                    .drawBehind {
                        drawCircle(
                            color = OverlayStroke,
                            style = Stroke(1f * density),
                        )
                    },
            )
            ControlElementType.D_PAD -> {
                // Cruz discreta (o legado tinha 4 círculos com setas;
                // um círculo cheio com "D-pad" escrito era o problema).
                val armShape = RoundedCornerShape(25)
                Box(
                    Modifier
                        .fillMaxWidth(1f / 3f)
                        .fillMaxHeight(0.82f)
                        .clip(armShape)
                        .background(OverlayDetail),
                )
                Box(
                    Modifier
                        .fillMaxHeight(1f / 3f)
                        .fillMaxWidth(0.82f)
                        .clip(armShape)
                        .background(OverlayDetail),
                )
            }
            else -> {
                val text = element.icon ?: element.label
                if (text.isNotBlank()) {
                    Text(
                        text = text,
                        // Rótulo curto (letra) grande; palavra (SELECT,
                        // SPACE, FOGO) pequena e numa linha só — o
                        // mesmo critério do legado e do editor.
                        style = if (text.length > 2) {
                            MaterialTheme.typography.labelSmall
                        } else {
                            MaterialTheme.typography.titleMedium
                        },
                        fontWeight = FontWeight.Bold,
                        color = Color.White.copy(alpha = if (pressed) 1f else 0.92f),
                        textAlign = TextAlign.Center,
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

/**
 * A camada inteira de elementos do perfil. No jogo: [engine] recebido
 * do chamador (dono do ciclo de vida); aqui só geometria+desenho+toque.
 * [globalOpacity] é a opacidade do touch das configurações e
 * [touchScale] o tamanho do touch — os dois eram ignorados por esta
 * camada (o overlay legado os respeitava), então o padrão aparecia
 * maior e mais opaco do que o usuário configurou.
 */
@Composable
fun ControlElementsLayer(
    elements: List<ControlElement>,
    engine: ControlsEngine?,
    modifier: Modifier = Modifier,
    globalOpacity: Float = 1f,
    touchScale: Float = 1f,
) {
    val density = LocalDensity.current
    val haptics = LocalHapticFeedback.current
    val pressedMap = remember { mutableStateMapOf<String, Boolean>() }
    Box(modifier = modifier.fillMaxSize().alpha(globalOpacity)) {
        BoxWithConstraints(Modifier.fillMaxSize()) {
            val widthPx = with(density) { maxWidth.toPx() }
            val heightPx = with(density) { maxHeight.toPx() }
            for (el in elements.filter { it.visible }) {
                val pressed = pressedMap[el.id] == true
                val (widthDp, heightDp) = elementSizeDp(el, touchScale)
                val gestureMod = if (engine != null) {
                    Modifier.pointerInput(el.id, elements, widthPx, heightPx) {
                        // Posição do ponteiro (relativa ao elemento) ->
                        // fração da tela, que é o que o engine espera.
                        fun screenX(localX: Float): Float =
                            (el.x * widthPx - size.width / 2f + localX) / widthPx
                        fun screenY(localY: Float): Float =
                            (el.y * heightPx - size.height / 2f + localY) / heightPx
                        awaitEachGesture {
                            val down = awaitFirstDown(requireUnconsumed = false)
                            engine.onDown(
                                down.id.value.toInt(),
                                screenX(down.position.x),
                                screenY(down.position.y),
                            )
                            pressedMap[el.id] = true
                            if (el.haptic) haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                            while (true) {
                                val event = awaitPointerEvent()
                                val change = event.changes.firstOrNull { it.id == down.id } ?: break
                                if (change.pressed) {
                                    engine.onMove(
                                        change.id.value.toInt(),
                                        screenX(change.position.x),
                                        screenY(change.position.y),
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
                                (el.x * widthPx - widthDp.toPx() / 2f).roundToInt(),
                                (el.y * heightPx - heightDp.toPx() / 2f).roundToInt(),
                            )
                        }
                        .then(gestureMod),
                    contentAlignment = Alignment.Center,
                ) {
                    ElementVisual(
                        element = el,
                        width = widthDp,
                        height = heightDp,
                        pressed = pressed,
                    )
                }
            }
        }
    }
}
