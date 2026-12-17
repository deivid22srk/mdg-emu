package com.mdgemu.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import com.mdgemu.KEYBOARD_AS_GAMEPAD_KEYS
import com.mdgemu.R
import com.mdgemu.data.EffectiveSettings
import com.mdgemu.data.KeyboardLayout
import com.mdgemu.ui.theme.spacing
import kotlin.math.roundToInt

/**
 * Teclado virtual: as teclas do [KeyboardLayout] posicionadas pelas
 * coordenadas normalizadas do layout (centro em fração da tela), no mesmo
 * visual translúcido do gamepad. Segurar uma tecla mantém o DIK
 * pressionado; soltar (ou o gesto ser cancelado) solta — a mesma semântica
 * de `finally` do [HoldControl] do gamepad.
 *
 * As teclas vão para `NativeBridge.nativeKey` (via `onKey`): o estado de
 * 256 bytes de `emu-input`, que o guest lê pelo `GetDeviceState` do
 * teclado — o caminho de injeção de teclas que já existia no lado Rust.
 */
@Composable
fun VirtualKeyboardOverlay(
    layout: KeyboardLayout,
    settings: EffectiveSettings,
    onKey: (Int, Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    val alpha = settings.touchOpacity
    val pad = Color.Black.copy(alpha = 0.30f)
    val stroke = Color.White.copy(alpha = 0.65f)

    BoxWithConstraints(modifier = modifier.fillMaxSize()) {
        val density = LocalDensity.current
        // Tecla de tamanho FIXO em dp (48dp × escala do touch), nunca
        // fração da tela — o mesmo padrão do overlay do gamepad (54dp).
        // O erro antigo era dimensionar pela grade (`maxWidth/14`,
        // `maxHeight/4`): numa tela 800×360dp a tecla media ~57×77dp e
        // numa 960×540dp ~69×116dp, com a grade cobrindo a tela inteira.
        val key = ControlKeyMetrics.keyboardKeySize *
            ControlKeyMetrics.clampTouchScale(settings.touchScale)
        for (button in layout.buttons) {
            val w = key * button.size
            val h = key
            val xPx = with(density) { (button.x * maxWidth.toPx()).roundToInt() }
            val yPx = with(density) { (button.y * maxHeight.toPx()).roundToInt() }
            val wPx = with(density) { w.toPx().roundToInt() }
            val hPx = with(density) { h.toPx().roundToInt() }
            KeyButton(
                label = button.label,
                description = stringResource(R.string.control_key_button, button.label),
                width = w,
                height = h,
                alpha = alpha,
                pad = pad,
                stroke = stroke,
                haptics = settings.haptics,
                onChange = { pressed -> onKey(button.code, pressed) },
                modifier = Modifier.offset {
                    IntOffset(xPx - wPx / 2, yPx - hPx / 2)
                },
            )
        }
    }
}

/**
 * Teclado-como-gamepad: o mesmo desenho do teclado virtual (teclas de
 * tamanho fixo nas posições do perfil), mas cada tecla mostra a tecla
 * (label principal) e a função do gamepad (subtítulo, ex.: "W" / "LS↑") e
 * entrega o DIK ao chamador — que resolve para `nativeInput`/`nativeAxis`
 * via [KeyboardAsGamepadMapper], o mesmo caminho dos botões do gamepad.
 */
@Composable
fun KeyboardAsGamepadOverlay(
    settings: EffectiveSettings,
    onKey: (Int, Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    val alpha = settings.touchOpacity
    val pad = Color.Black.copy(alpha = 0.30f)
    val stroke = Color.White.copy(alpha = 0.65f)

    BoxWithConstraints(modifier = modifier.fillMaxSize()) {
        val density = LocalDensity.current
        val key = ControlKeyMetrics.keyboardKeySize *
            ControlKeyMetrics.clampTouchScale(settings.touchScale)
        for (entry in KEYBOARD_AS_GAMEPAD_KEYS) {
            val w = key * entry.size
            val h = key
            val xPx = with(density) { (entry.x * maxWidth.toPx()).roundToInt() }
            val yPx = with(density) { (entry.y * maxHeight.toPx()).roundToInt() }
            val wPx = with(density) { w.toPx().roundToInt() }
            val hPx = with(density) { h.toPx().roundToInt() }
            KeyButton(
                label = entry.keyLabel,
                description = entry.description,
                width = w,
                height = h,
                alpha = alpha,
                pad = pad,
                stroke = stroke,
                haptics = settings.haptics,
                onChange = { pressed -> onKey(entry.dik, pressed) },
                modifier = Modifier.offset {
                    IntOffset(xPx - wPx / 2, yPx - hPx / 2)
                },
                subtitle = entry.padLabel,
            )
        }
    }
}

/**
 * Uma tecla/botão retangular posicionável (teclado virtual e botões extras
 * do gamepad). `onChange` recebe o estado pressionado; o chamador decide
 * se é tecla (DIK) ou ação do gamepad ([EmuInput]).
 */
@Composable
fun KeyButton(
    label: String,
    description: String,
    width: Dp,
    height: Dp,
    alpha: Float,
    pad: Color,
    stroke: Color,
    haptics: Boolean,
    onChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
    /** Rótulo secundário (função do gamepad no perfil teclado-como-gamepad). */
    subtitle: String? = null,
) {
    val haptic = LocalHapticFeedback.current
    // Forma do tema (sem RoundedCornerShape com valor solto).
    val shape = MaterialTheme.shapes.small
    // Alvo de toque ≥48dp (M3) sem mudar o visual: a tecla pode medir
    // 36dp na escala mínima (48dp × 0,75) ou menos com size 0,5 — a caixa
    // externa tem o piso e centraliza o desenho interno. O foco do
    // TalkBack e o toque usam a caixa externa; o merge evita ler o rótulo
    // duas vezes (descrição + texto interno).
    Box(
        modifier = modifier
            .size(
                width.coerceAtLeast(MaterialTheme.spacing.touchTarget),
                height.coerceAtLeast(MaterialTheme.spacing.touchTarget),
            )
            .semantics(mergeDescendants = true) {
                contentDescription = description
                onClick(label = description) {
                    onChange(true)
                    onChange(false)
                    true
                }
            }
            .pointerInput(label) {
                detectTapGestures(
                    onPress = {
                        onChange(true)
                        if (haptics) {
                            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                        }
                        try {
                            tryAwaitRelease()
                        } finally {
                            onChange(false)
                        }
                    },
                )
            },
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier = Modifier
                .size(width, height)
                .alpha(alpha)
                .clip(shape)
                .background(pad)
                .border(1.5.dp, stroke, shape),
            contentAlignment = Alignment.Center,
        ) {
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                Text(
                    text = label,
                    color = Color.White,
                    fontWeight = FontWeight.Bold,
                    style = if (label.length > 2) MaterialTheme.typography.labelSmall
                    else MaterialTheme.typography.titleMedium,
                )
                if (subtitle != null) {
                    Text(
                        text = subtitle,
                        color = Color.White.copy(alpha = 0.85f),
                        fontWeight = FontWeight.Bold,
                        style = MaterialTheme.typography.labelSmall,
                    )
                }
            }
        }
    }
}
