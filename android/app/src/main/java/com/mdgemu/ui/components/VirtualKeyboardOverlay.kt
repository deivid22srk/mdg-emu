package com.mdgemu.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import com.mdgemu.data.EffectiveSettings
import com.mdgemu.data.KeyboardLayout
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
        // Grade do layout padrão: 14 colunas × 4 fileiras. A largura da
        // unidade respeita a escala do touch; a altura, a fileira.
        val unitW = maxWidth / 14f
        val unitH = maxHeight / 4f
        val baseW = minOf(unitW * settings.touchScale, unitW * 1.5f)
        val baseH = unitH * 0.86f
        for (button in layout.buttons) {
            val w = baseW * button.size
            val h = baseH
            val xPx = with(density) { (button.x * maxWidth.toPx()).roundToInt() }
            val yPx = with(density) { (button.y * maxHeight.toPx()).roundToInt() }
            val wPx = with(density) { w.toPx().roundToInt() }
            val hPx = with(density) { h.toPx().roundToInt() }
            KeyButton(
                label = button.label,
                description = "Tecla ${button.label}",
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
) {
    val haptic = LocalHapticFeedback.current
    val shape = RoundedCornerShape(8.dp)
    Box(
        modifier = modifier
            .size(width, height)
            .alpha(alpha)
            .clip(shape)
            .background(pad)
            .border(1.5.dp, stroke, shape)
            .semantics {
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
        Text(
            text = label,
            color = Color.White,
            fontWeight = FontWeight.Bold,
            style = if (label.length > 2) MaterialTheme.typography.labelSmall
            else MaterialTheme.typography.titleMedium,
        )
    }
}
