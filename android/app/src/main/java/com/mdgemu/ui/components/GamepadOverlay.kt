package com.mdgemu.ui.components

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationVector2D
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.TwoWayConverter
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import com.mdgemu.R
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import com.mdgemu.EmuInput
import com.mdgemu.data.ButtonKind
import com.mdgemu.data.EffectiveSettings
import com.mdgemu.data.GamepadCluster
import com.mdgemu.data.GamepadLayout
import com.mdgemu.ui.theme.spacing
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

/**
 * Overlay de controles touch. O visual é do app (M3E), a entrada vai para
 * `NativeBridge.nativeInput` (botões) e `NativeBridge.nativeAxis`
 * (analógicos) — que no núcleo atual ainda são no-op (documentado em
 * configuracoes-matriz.md). O overlay em si é real: opacidade, escala, lado
 * canhoto, vibração e visibilidade funcionam de verdade.
 *
 * [onAxis] recebe (stick, x, y) com x/y em [-1, 1] e zona morta aplicada;
 * [onInput] recebe (controle, pressionado) para os botões. [layout] é o
 * layout editado do gamepad (clusters escondidos/deslocados + botões
 * extras); vazio = o overlay como hoje. [onKey] recebe (DIK, pressionado)
 * para os botões extras do tipo tecla — vai para `nativeKey`, o estado de
 * 256 bytes que o guest lê pelo `GetDeviceState` do teclado.
 */
@Composable
fun GamepadOverlay(
    settings: EffectiveSettings,
    onInput: (Int, Boolean) -> Unit,
    modifier: Modifier = Modifier,
    onAxis: (Int, Float, Float) -> Unit = { _, _, _ -> },
    layout: GamepadLayout = GamepadLayout(),
    onKey: (Int, Boolean) -> Unit = { _, _ -> },
) {
    val alpha = settings.touchOpacity
    val pad = Color.Black.copy(alpha = 0.30f)
    val stroke = Color.White.copy(alpha = 0.65f)
    val density = LocalDensity.current

    BoxWithConstraints(
        modifier = modifier.fillMaxSize().padding(horizontal = MaterialTheme.spacing.xl, vertical = MaterialTheme.spacing.md),
    ) {
        // Em paisagem sobra espaço; na prévia em retrato, 3 botões de 54dp de
        // cada lado se sobrepõem. Limita pelo menor eixo disponível.
        // O 54dp vive em [ControlKeyMetrics] — é a mesma base dos botões
        // extras e da prévia do editor.
        // Piso de 48dp no alvo de toque (M3): na escala mínima (0,75) o
        // botão media 40,5dp. O encolhimento por maxWidth/9 só vale na
        // prévia em retrato — em jogo (paisagem) a largura sempre comporta
        // 3×48dp por lado; abaixo de 432dp de largura o encolhimento vence
        // porque 3 botões de 48dp não cabem lado a lado.
        val size = minOf(
            maxOf(
                ControlKeyMetrics.gamepadExtraSize * settings.touchScale,
                48.dp,
            ),
            maxWidth / 9f,
        )
        val padSize = size * 3f
        // Deslocamento de um cluster do layout editado, em fração da tela.
        fun Modifier.clusterOffset(cluster: GamepadCluster): Modifier {
            val off = layout.offsetFor(cluster)
            if (off.x == 0f && off.y == 0f) return this
            return then(
                Modifier.offset {
                    IntOffset(
                        (off.x * with(density) { maxWidth.toPx() }).roundToInt(),
                        (off.y * with(density) { maxHeight.toPx() }).roundToInt(),
                    )
                },
            )
        }
        // Botões de ombro no topo (não interpolam com a câmera).
        if (GamepadCluster.SHOULDERS !in layout.hiddenClusters) {
        Row(
            modifier = Modifier.fillMaxSize().clusterOffset(GamepadCluster.SHOULDERS),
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
        }

        val dpadAlignment = if (settings.leftHanded) Alignment.BottomEnd else Alignment.BottomStart
        val faceAlignment = if (settings.leftHanded) Alignment.BottomStart else Alignment.BottomEnd

        if (GamepadCluster.DPAD !in layout.hiddenClusters) {
        DPad(
            size = size,
            padSize = padSize,
            alpha = alpha,
            pad = pad,
            stroke = stroke,
            haptics = settings.haptics,
            onInput = onInput,
            modifier = Modifier.align(dpadAlignment).clusterOffset(GamepadCluster.DPAD),
        )
        }

        if (GamepadCluster.FACE !in layout.hiddenClusters) {
        FaceButtons(
            size = size,
            padSize = padSize,
            alpha = alpha,
            pad = pad,
            stroke = stroke,
            haptics = settings.haptics,
            onInput = onInput,
            modifier = Modifier.align(faceAlignment).clusterOffset(GamepadCluster.FACE),
        )
        }

        if (settings.analogSticks) {
            // Analógicos acima dos clusters, deslocados para dentro (para não
            // cobrir os gatilhos no topo nem o D-pad/botões embaixo). O
            // tamanho respeita a altura livre para não sobrepor nada.
            val stickSize = minOf(
                padSize * 0.72f,
                (maxHeight - padSize - 24.dp) * 0.9f,
            ).coerceAtLeast(48.dp) // Alvo de toque ≥48dp (M3), como os botões.
            val stickBottom = padSize + 10.dp
            val stickInset = padSize * 0.45f
            if (GamepadCluster.STICK_LEFT !in layout.hiddenClusters) {
            AnalogStick(
                stick = EmuInput.STICK_LEFT,
                size = stickSize,
                alpha = alpha,
                pad = pad,
                stroke = stroke,
                haptics = settings.haptics,
                onAxis = onAxis,
                description = stringResource(R.string.control_stick_left),
                modifier = Modifier.align(dpadAlignment).padding(
                    start = if (settings.leftHanded) 0.dp else stickInset,
                    end = if (settings.leftHanded) stickInset else 0.dp,
                    bottom = stickBottom,
                ).clusterOffset(GamepadCluster.STICK_LEFT),
            )
            }
            if (GamepadCluster.STICK_RIGHT !in layout.hiddenClusters) {
            AnalogStick(
                stick = EmuInput.STICK_RIGHT,
                size = stickSize,
                alpha = alpha,
                pad = pad,
                stroke = stroke,
                haptics = settings.haptics,
                onAxis = onAxis,
                description = stringResource(R.string.control_stick_right),
                modifier = Modifier.align(faceAlignment).padding(
                    start = if (settings.leftHanded) stickInset else 0.dp,
                    end = if (settings.leftHanded) 0.dp else stickInset,
                    bottom = stickBottom,
                ).clusterOffset(GamepadCluster.STICK_RIGHT),
            )
            }
        }

        if (GamepadCluster.SYSTEM !in layout.hiddenClusters) {
        Row(
            modifier = Modifier.align(Alignment.BottomCenter).padding(bottom = MaterialTheme.spacing.xs)
                .clusterOffset(GamepadCluster.SYSTEM),
            horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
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

        // Botões extras do layout editado, posicionados por coordenadas
        // normalizadas (centro em fração da tela). Teclas vão para onKey
        // (DIK); ações do gamepad, para onInput (EmuInput).
        for (button in layout.extras) {
            val w = size * button.size
            val h = size
            val xPx = with(density) { (button.x * maxWidth.toPx()).roundToInt() }
            val yPx = with(density) { (button.y * maxHeight.toPx()).roundToInt() }
            val wPx = with(density) { w.toPx().roundToInt() }
            val hPx = with(density) { h.toPx().roundToInt() }
            KeyButton(
                label = button.label,
                description = button.label,
                width = w,
                height = h,
                alpha = alpha,
                pad = pad,
                stroke = stroke,
                haptics = settings.haptics,
                onChange = { pressed ->
                    when (button.kind) {
                        ButtonKind.KEY -> onKey(button.code, pressed)
                        ButtonKind.GAMEPAD -> onInput(button.code, pressed)
                    }
                },
                modifier = Modifier.offset {
                    IntOffset(xPx - wPx / 2, yPx - hPx / 2)
                },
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
            .size(
                if (pill) size * ControlKeyMetrics.gamepadPillWidthFactor else size,
            )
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
                style = if (label.length > 2) MaterialTheme.typography.labelSmall
                else MaterialTheme.typography.titleMedium,
            )
        }
    }
}

/**
 * Conversor Offset <-> AnimationVector2D do botão do analógico.
 * Offset.VectorConverter não resolve nesta versão do Compose, então o
 * conversor é declarado explicitamente (a mesma conversão do original:
 * x -> v1, y -> v2). Sem ele o Animatable não infere T/V e animateTo,
 * snapTo e value deixam de resolver em cascata.
 */
private val OffsetVectorConverter: TwoWayConverter<Offset, AnimationVector2D> =
    TwoWayConverter(
        convertToVector = { offset -> AnimationVector2D(offset.x, offset.y) },
        convertFromVector = { vector -> Offset(vector.v1, vector.v2) },
    )

/**
 * Analógico virtual: o botão segue o dedo dentro da base, volta ao centro
 * com mola ao soltar e emite os eixos em [-1, 1] (convenção MotionEvent:
 * x para a direita, y para baixo) com a zona morta de [EmuInput] aplicada.
 * Só reenvia quando o valor quantizado muda, para não inundar o JNI.
 */
@Composable
private fun AnalogStick(
    stick: Int,
    size: Dp,
    alpha: Float,
    pad: Color,
    stroke: Color,
    haptics: Boolean,
    onAxis: (Int, Float, Float) -> Unit,
    description: String,
    modifier: Modifier = Modifier,
) {
    val haptic = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    val density = LocalDensity.current
    // Curso do botão: do centro até a borda interna da base.
    val travelPx = with(density) { (size * 0.28f).toPx() }
    val knobSize = size * 0.44f
    val knob = remember { Animatable(Offset.Zero, OffsetVectorConverter) }
    var lastEmitted by remember { mutableStateOf(0f to 0f) }
    // O bloco pointerInput captura o callback da primeira composição; o
    // rememberUpdatedState entrega sempre o onAxis mais recente sem
    // reiniciar (e cancelar) o gesto em andamento.
    val currentOnAxis by rememberUpdatedState(onAxis)

    fun clampToTravel(offset: Offset): Offset {
        val length = offset.getDistance()
        return if (length <= travelPx || length == 0f) offset else offset * (travelPx / length)
    }

    fun emitFromOffset(offset: Offset) {
        val rawX = (offset.x / travelPx).coerceIn(-1f, 1f)
        val rawY = (offset.y / travelPx).coerceIn(-1f, 1f)
        val (x, y) = EmuInput.axisWithDeadZone(rawX, rawY)
        val quantized = EmuInput.quantizeAxis(x) to EmuInput.quantizeAxis(y)
        if (quantized != lastEmitted) {
            lastEmitted = quantized
            currentOnAxis(stick, quantized.first, quantized.second)
        }
    }

    fun springBack() {
        // O eixo zera no instante em que o dedo solta (é o comportamento
        // que o jogo espera); a mola do botão é só visual.
        emitFromOffset(Offset.Zero)
        scope.launch {
            knob.animateTo(Offset.Zero, spring(stiffness = Spring.StiffnessMediumLow))
        }
    }

    Box(
        modifier = modifier
            .size(size)
            .alpha(alpha)
            .clip(CircleShape)
            .background(pad)
            .border(1.5.dp, stroke, CircleShape)
            .semantics { contentDescription = description }
            .pointerInput(stick, density, size) {
                val centerPx = with(density) { size.toPx() / 2f }
                val center = Offset(centerPx, centerPx)
                detectDragGestures(
                    onDragStart = { start ->
                        if (haptics) {
                            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                        }
                        val offset = clampToTravel(start - center)
                        scope.launch { knob.snapTo(offset) }
                        emitFromOffset(offset)
                    },
                    onDragEnd = { springBack() },
                    onDragCancel = { springBack() },
                    onDrag = { change, dragAmount ->
                        change.consume()
                        val offset = clampToTravel(knob.value + dragAmount)
                        scope.launch { knob.snapTo(offset) }
                        emitFromOffset(offset)
                    },
                )
            },
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier = Modifier
                .size(knobSize)
                // Leitura adiada para a fase de layout: o botão se move sem
                // recompor o overlay a cada pixel do arraste.
                .offset { IntOffset(knob.value.x.roundToInt(), knob.value.y.roundToInt()) }
                .clip(CircleShape)
                .background(Color.White.copy(alpha = 0.35f))
                .border(1.dp, Color.White.copy(alpha = 0.65f), CircleShape),
        )
    }
}
