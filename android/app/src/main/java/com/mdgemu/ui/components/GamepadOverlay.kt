package com.mdgemu.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowLeft
import androidx.compose.material.icons.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material3.Icon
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
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import com.mdgemu.R
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.mdgemu.EmuInput
import com.mdgemu.data.EffectiveSettings

/**
 * Overlay de controles touch. O visual é do app (M3E), a entrada vai para
 * `NativeBridge.nativeInput` — que no núcleo atual ainda é no-op
 * (documentado em configuracoes-matriz.md). O overlay em si é real: opacidade,
 * escala, lado canhoto, vibração e visibilidade funcionam de verdade.
 */
@Composable
fun GamepadOverlay(
    settings: EffectiveSettings,
    onInput: (Int, Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    val alpha = settings.touchOpacity
    val pad = Color.Black.copy(alpha = 0.30f)
    val stroke = Color.White.copy(alpha = 0.65f)

    BoxWithConstraints(
        modifier = modifier.fillMaxSize().padding(horizontal = 20.dp, vertical = 12.dp),
    ) {
        // Em paisagem sobra espaço; na prévia em retrato, 3 botões de 54dp de
        // cada lado se sobrepõem. Limita pelo menor eixo disponível.
        val size = minOf(54.dp * settings.touchScale, maxWidth / 9f)
        val padSize = size * 3f
        // Botões de ombro no topo (não interpolam com a câmera).
        Row(
            modifier = Modifier.fillMaxSize(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.Top,
        ) {
            HoldControl(
                control = EmuInput.SHOULDER_L,
                label = "L",
                description = stringResource(R.string.control_shoulder_l),
                size = size,
                alpha = alpha,
                pad = pad,
                stroke = stroke,
                haptics = settings.haptics,
                onInput = onInput,
                modifier = Modifier.align(Alignment.Top),
            )
            HoldControl(
                control = EmuInput.SHOULDER_R,
                label = "R",
                description = stringResource(R.string.control_shoulder_r),
                size = size,
                alpha = alpha,
                pad = pad,
                stroke = stroke,
                haptics = settings.haptics,
                onInput = onInput,
                modifier = Modifier.align(Alignment.Top),
            )
        }

        val dpadAlignment = if (settings.leftHanded) Alignment.BottomEnd else Alignment.BottomStart
        val faceAlignment = if (settings.leftHanded) Alignment.BottomStart else Alignment.BottomEnd

        DPad(
            size = size,
            padSize = padSize,
            alpha = alpha,
            pad = pad,
            stroke = stroke,
            haptics = settings.haptics,
            onInput = onInput,
            modifier = Modifier.align(dpadAlignment),
        )

        FaceButtons(
            size = size,
            padSize = padSize,
            alpha = alpha,
            pad = pad,
            stroke = stroke,
            haptics = settings.haptics,
            onInput = onInput,
            modifier = Modifier.align(faceAlignment),
        )

        Row(
            modifier = Modifier.align(Alignment.BottomCenter).padding(bottom = 2.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            HoldControl(
                control = EmuInput.SELECT,
                label = "SELECT",
                description = stringResource(R.string.control_select),
                size = size * 0.78f,
                alpha = alpha,
                pad = pad,
                stroke = stroke,
                haptics = settings.haptics,
                onInput = onInput,
                pill = true,
            )
            HoldControl(
                control = EmuInput.START,
                label = "START",
                description = stringResource(R.string.control_start),
                size = size * 0.78f,
                alpha = alpha,
                pad = pad,
                stroke = stroke,
                haptics = settings.haptics,
                onInput = onInput,
                pill = true,
            )
        }
    }
}

@Composable
private fun DPad(
    size: Dp,
    padSize: Dp,
    alpha: Float,
    pad: Color,
    stroke: Color,
    haptics: Boolean,
    onInput: (Int, Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    Box(modifier = modifier.size(padSize)) {
        HoldControl(
            EmuInput.DPAD_UP, "", size, alpha, pad, stroke, haptics, onInput,
            description = stringResource(R.string.control_dpad_up),
            modifier = Modifier.align(Alignment.TopCenter),
            icon = {
                Icon(
                    Icons.Filled.KeyboardArrowUp,
                    contentDescription = null,
                    tint = Color.White.copy(alpha = 0.9f),
                )
            },
        )
        HoldControl(
            EmuInput.DPAD_DOWN, "", size, alpha, pad, stroke, haptics, onInput,
            description = stringResource(R.string.control_dpad_down),
            modifier = Modifier.align(Alignment.BottomCenter),
            icon = {
                Icon(
                    Icons.Filled.KeyboardArrowDown,
                    contentDescription = null,
                    tint = Color.White.copy(alpha = 0.9f),
                )
            },
        )
        HoldControl(
            EmuInput.DPAD_LEFT, "", size, alpha, pad, stroke, haptics, onInput,
            description = stringResource(R.string.control_dpad_left),
            modifier = Modifier.align(Alignment.CenterStart),
            icon = {
                Icon(
                    Icons.Filled.KeyboardArrowLeft,
                    contentDescription = null,
                    tint = Color.White.copy(alpha = 0.9f),
                )
            },
        )
        HoldControl(
            EmuInput.DPAD_RIGHT, "", size, alpha, pad, stroke, haptics, onInput,
            description = stringResource(R.string.control_dpad_right),
            modifier = Modifier.align(Alignment.CenterEnd),
            icon = {
                Icon(
                    Icons.Filled.KeyboardArrowRight,
                    contentDescription = null,
                    tint = Color.White.copy(alpha = 0.9f),
                )
            },
        )
        Box(
            modifier = Modifier.align(Alignment.Center)
                .size(size * 0.34f)
                .clip(CircleShape)
                .background(Color.White.copy(alpha = 0.10f)),
        )
    }
}

@Composable
private fun FaceButtons(
    size: Dp,
    padSize: Dp,
    alpha: Float,
    pad: Color,
    stroke: Color,
    haptics: Boolean,
    onInput: (Int, Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    Box(modifier = modifier.size(padSize)) {
        HoldControl(
            EmuInput.BUTTON_Y, "Y", size, alpha, pad, stroke, haptics, onInput,
            description = stringResource(R.string.control_button_y),
            modifier = Modifier.align(Alignment.TopCenter),
        )
        HoldControl(
            EmuInput.BUTTON_A, "A", size, alpha, pad, stroke, haptics, onInput,
            description = stringResource(R.string.control_button_a),
            modifier = Modifier.align(Alignment.BottomCenter),
        )
        HoldControl(
            EmuInput.BUTTON_X, "X", size, alpha, pad, stroke, haptics, onInput,
            description = stringResource(R.string.control_button_x),
            modifier = Modifier.align(Alignment.CenterStart),
        )
        HoldControl(
            EmuInput.BUTTON_B, "B", size, alpha, pad, stroke, haptics, onInput,
            description = stringResource(R.string.control_button_b),
            modifier = Modifier.align(Alignment.CenterEnd),
        )
    }
}

@Composable
private fun HoldControl(
    control: Int,
    label: String,
    size: Dp,
    alpha: Float,
    pad: Color,
    stroke: Color,
    haptics: Boolean,
    onInput: (Int, Boolean) -> Unit,
    description: String,
    modifier: Modifier = Modifier,
    pill: Boolean = false,
    icon: (@Composable () -> Unit)? = null,
) {
    val haptic = LocalHapticFeedback.current
    val shape = if (pill) RoundedCornerShape(50) else CircleShape
    Box(
        modifier = modifier
            .size(if (pill) size * 1.55f else size)
            .alpha(alpha)
            .clip(shape)
            .background(pad)
            .border(1.5.dp, stroke, shape)
            .semantics {
                contentDescription = description
                onClick(label = description) {
                    onInput(control, true)
                    onInput(control, false)
                    true
                }
            }
            .pointerInput(control) {
                detectTapGestures(
                    onPress = {
                        onInput(control, true)
                        if (haptics) {
                            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                        }
                        try {
                            tryAwaitRelease()
                        } finally {
                            onInput(control, false)
                        }
                    },
                )
            },
        contentAlignment = Alignment.Center,
    ) {
        if (icon != null) {
            icon()
        } else {
            Text(
                text = label,
                color = Color.White,
                fontWeight = FontWeight.Bold,
                fontSize = if (label.length > 2) 10.sp else 18.sp,
                style = MaterialTheme.typography.labelLarge,
            )
        }
    }
}
