@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)

package com.mdgemu.ui.components

import android.graphics.Canvas
import android.graphics.Paint
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import com.mdgemu.NativeBridge
import com.mdgemu.R
import com.mdgemu.data.EffectiveSettings
import com.mdgemu.data.toPixelSize
import com.mdgemu.ui.theme.spacing
import kotlinx.coroutines.delay

/**
 * Overlay do **mouse por toque**: a tela inteira é a superfície de mouse.
 *
 * - Modo TRACKPAD (padrão): mover o dedo move o cursor relativo; ABSOLUTE:
 *   o cursor vai para onde o dedo toca (mapeado pela área do jogo na tela).
 * - Toque curto = clique esquerdo; toque com dois dedos = direito;
 *   toque duplo e segurar = arrastar; arrastar dois dedos = scroll.
 * - Com o gamepad desativado (este é o modo `ControlMode.TOUCH_MOUSE`),
 *   NENHUMA view invisiva captura toque: esta é a única superfície, e ela
 *   não é um botão — é a superfície de entrada do jogo (mesmo contrato do
 *   `pointerInput` do overlay de gamepad).
 * - O gamepad físico continua funcionando: o roteamento dele vive no
 *   `MainActivity`/`AppViewModel` e não passa por aqui.
 * - Cursor por software: desenhado SÓ quando o cursor do sistema do guest
 *   está visível (`ShowCursor` >= 0, via `nativeMouseStatus`) — quando o
 *   jogo esconde o cursor e desenha o próprio sprite, o overlay não
 *   desenha nada (não duplicar cursor).
 * - `requestUnbufferedDispatch` + amostras históricas do `MotionEvent`:
 *   movimento sem buffer do sistema (latência mínima) e sem perder
 *   amostras em painéis de 120 Hz+.
 * - Trocar de modo/durante o jogo dispensa o engine com os botões soltos
 *   (`DisposableEffect` → nenhum botão preso em pausa/troca).
 */
@Composable
fun TouchMouseOverlay(
    settings: EffectiveSettings,
    surfaceWidth: Int,
    surfaceHeight: Int,
    onInput: (index: Int, pressed: Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val density = LocalDensity.current

    // Tamanho do jogo (backbuffer do guest) para o mapeamento/letterbox —
    // a MESMA resolução que o núcleo recebe (Settings.toPixelSize).
    val (gameWidth, gameHeight) = settings.resolution.toPixelSize(
        surfaceWidth,
        surfaceHeight,
    )

    // Cursor do sistema do guest visível? (poll leve: 2 ints por 100 ms —
    // desligado quando o jogo não está rodando ainda é barato demais para
    // valer um gate).
    var systemCursorVisible by remember { mutableStateOf(true) }
    LaunchedEffect(Unit) {
        while (true) {
            val status = runCatching { NativeBridge.nativeMouseStatus() }.getOrNull()
            if (status != null && status.isNotEmpty()) systemCursorVisible = status[0] == 1
            delay(100)
        }
    }

    // O engine vive enquanto o overlay: recriado quando a configuração muda
    // (troca de modo no drawer, sensibilidade...). A view guarda a última
    // instância e o jogo continua — sem reiniciar nada do núcleo.
    val spacing = MaterialTheme.spacing
    val engine = remember(settings.touchMouseMode, settings.touchMouseSensitivity,
        settings.touchMouseAcceleration, surfaceWidth, surfaceHeight) {
        TouchMouseEngine(
            config = TouchMouseEngine.Config(
                mode = settings.touchMouseMode,
                sensitivity = settings.touchMouseSensitivity,
                acceleration = settings.touchMouseAcceleration,
                // Limiares de toque: os valores de referência do sistema
                // (touch slop ~sm, duplo toque ~lg) em px da superfície —
                // geometria de gesto medida nos tokens de spacing.
                tapSlopPx = with(density) { spacing.sm.toPx() },
                doubleTapSlopPx = with(density) { spacing.lg.toPx() },
                // Toque curto: soltar antes do limiar de longo toque do
                // sistema; duplo toque: a janela padrão do sistema.
                tapTimeoutMs = ViewConfiguration.getLongPressTimeout().toLong(),
                doubleTapTimeoutMs = ViewConfiguration.getDoubleTapTimeout().toLong(),
                // Um entalhe da roda por uma seção de tela em movimento.
                scrollNotchPx = with(density) { spacing.sectionLg.toPx() },
                surfaceWidth = surfaceWidth,
                surfaceHeight = surfaceHeight,
                gameWidth = gameWidth,
                gameHeight = gameHeight,
            ),
            output = object : TouchMouseEngine.Output {
                override fun onMouseMove(dx: Int, dy: Int) {
                    runCatching { NativeBridge.nativeMouseMove(dx, dy) }
                }

                override fun onMouseAbs(x: Int, y: Int) {
                    runCatching { NativeBridge.nativeMouse(x, y, 0) }
                }

                override fun onMouseButton(index: Int, pressed: Boolean) {
                    onInput(index, pressed)
                }

                override fun onMouseWheel(notches: Int) {
                    runCatching { NativeBridge.nativeMouseWheel(notches) }
                }
            },
        )
    }

    // Sair do modo (ou sair do jogo) solta qualquer botão pressionado —
    // nenhum botão preso em troca de modo, pausa ou perda de foco.
    DisposableEffect(engine) {
        onDispose {
            onInput(0, false)
            onInput(1, false)
            onInput(2, false)
        }
    }

    Box(modifier = modifier) {
        AndroidView(
            modifier = Modifier.fillMaxSize(),
            factory = { ctx ->
                TouchMouseView(ctx).also { view ->
                    view.engine = engine
                    view.cursorVisible = systemCursorVisible
                }
            },
            update = { view ->
                view.engine = engine
                view.cursorVisible = systemCursorVisible
            },
            onRelease = { view ->
                // Troca de modo/game: o gesto morre com a view — solta tudo
                // pelo engine (ACTION_CANCEL equivalente).
                view.cancelGesture()
            },
        )
        if (settings.touchMouseButtons) {
            // Botões esquerdo/direito opcionais nos cantos inferiores
            // (alvo ≥48dp, especificação M3). Ficam ACIMA da superfície de
            // toque e capturam só o toque deles; o resto passa para a view.
            MouseHoldButton(
                label = stringResource(R.string.touch_mouse_left_button),
                description = stringResource(R.string.touch_mouse_left_button),
                modifier = Modifier
                    .align(Alignment.BottomStart)
                    .padding(start = MaterialTheme.spacing.lg, bottom = MaterialTheme.spacing.lg),
                onPress = { pressed -> onInput(0, pressed) },
            )
            MouseHoldButton(
                label = stringResource(R.string.touch_mouse_right_button),
                description = stringResource(R.string.touch_mouse_right_button),
                modifier = Modifier
                    .align(Alignment.BottomEnd)
                    .padding(end = MaterialTheme.spacing.lg, bottom = MaterialTheme.spacing.lg),
                onPress = { pressed -> onInput(1, pressed) },
            )
        }
    }
}

/** Botão de segurar (esquerdo/direito) do modo mouse. */
@Composable
private fun MouseHoldButton(
    label: String,
    description: String,
    modifier: Modifier = Modifier,
    onPress: (Boolean) -> Unit,
) {
    var pressed by remember { mutableStateOf(false) }
    DisposableEffect(Unit) {
        onDispose {
            // A view pode sumir com o botão pressionado: solta no guest.
            onPress(false)
        }
    }
    Surface(
        modifier = modifier
            .size(MaterialTheme.spacing.touchTarget)
            // Interação de jogo (press/release), não navegação: o overlay
            // de gamepad usa o mesmo padrão, sem ripple de clique.
            .pointerInput(Unit) {
                detectTapGestures(
                    onPress = {
                        pressed = true
                        onPress(true)
                        tryAwaitRelease()
                        pressed = false
                        onPress(false)
                    },
                )
            },
        shape = MaterialTheme.shapes.small,
        color = if (pressed) {
            MaterialTheme.colorScheme.primary
        } else {
            Color.Black.copy(alpha = 0.55f)
        },
        contentColor = Color.White,
    ) {
        Box(
            modifier = Modifier.fillMaxSize().clearAndSetSemantics {
                contentDescription = description
            },
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = label,
                style = MaterialTheme.typography.labelLarge,
            )
        }
    }
}

/**
 * View da superfície de mouse: converte `MotionEvent` (com histórico) em
 * chamadas do [TouchMouseEngine], pede dispatch sem buffer e desenha o
 * cursor por software quando o cursor do sistema do guest está visível.
 */
internal class TouchMouseView(context: android.content.Context) : View(context) {

    var engine: TouchMouseEngine? = null

    /** Cursor do sistema do guest visível (contador `ShowCursor` >= 0). */
    var cursorVisible: Boolean = true
        set(value) {
            field = value
            postInvalidateOnAnimation()
        }

    private val cursorPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        // Branco com contorno preto sobre QUALQUER frame do jogo (a mesma
        // razão das cores do overlay de gamepad: contraste sobre preto).
        style = Paint.Style.STROKE
        strokeWidth = 2f
        color = 0xFFFFFFFF.toInt()
        setShadowLayer(3f, 0f, 0f, 0xFF000000.toInt())
    }

    init {
        // O overlay é superfície de entrada do jogo, não controle de UI.
        // IMPORTANT_FOR_ACCESSIBILITY_NO_EXCLUSIVE (0x04): a view é a
        // superfície de entrada do jogo, não um controle de UI para o
        // TalkBack (mesma decisão do overlay de gamepad).
        importantForAccessibility = 0x00000004
        isClickable = false
        isLongClickable = false
        // A sombra do cursor (contraste sobre qualquer frame) só renderiza
        // em camada de software — a view é um overlay pequeno e ocasional.
        setLayerType(LAYER_TYPE_SOFTWARE, null)
    }

    @Suppress("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        // Dispatch sem buffer: os movimentos chegam ao app na taxa do
        // painel, sem o lote do sistema (latência mínima).
        requestUnbufferedDispatch(event)
        val engine = engine ?: return true
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                engine.process(
                    TouchMouseEngine.Action.DOWN,
                    event.eventTime.toLong(),
                    listOf(TouchMouseEngine.Pointer(event.getPointerId(0), event.x, event.y)),
                )
            }
            MotionEvent.ACTION_POINTER_DOWN -> {
                // Contrato do engine: o ponteiro que entrou é o ÚLTIMO.
                val list = pointerList(event, movedToEnd = event.actionIndex)
                engine.process(
                    TouchMouseEngine.Action.POINTER_DOWN,
                    event.eventTime.toLong(),
                    list,
                )
            }
            MotionEvent.ACTION_MOVE -> {
                // Amostras históricas primeiro (em ordem temporal), depois a
                // corrente: o engine vê cada amostra como um movimento — é
                // o que entrega deltas suaves e sem perda a 120 Hz+.
                for (h in 0 until event.historySize) {
                    engine.process(
                        TouchMouseEngine.Action.MOVE,
                        event.getHistoricalEventTime(h).toLong(),
                        pointerList(event, historyPos = h),
                    )
                }
                engine.process(
                    TouchMouseEngine.Action.MOVE,
                    event.eventTime.toLong(),
                    pointerList(event),
                )
            }
            MotionEvent.ACTION_POINTER_UP -> {
                val list = pointerList(event, movedToEnd = event.actionIndex)
                engine.process(
                    TouchMouseEngine.Action.POINTER_UP,
                    event.eventTime.toLong(),
                    list,
                )
            }
            MotionEvent.ACTION_UP -> {
                engine.process(
                    TouchMouseEngine.Action.UP,
                    event.eventTime.toLong(),
                    pointerList(event),
                )
            }
            MotionEvent.ACTION_CANCEL -> engine.cancelGesture()
        }
        postInvalidateOnAnimation()
        return true
    }

    /** Lista de ponteiros do evento; `movedToEnd` move um índice para o fim. */
    private fun pointerList(event: MotionEvent, movedToEnd: Int = -1, historyPos: Int = -1):
        List<TouchMouseEngine.Pointer> {
        val n = event.pointerCount
        val list = ArrayList<TouchMouseEngine.Pointer>(n)
        for (pos in 0 until n) {
            val x: Float
            val y: Float
            if (historyPos >= 0) {
                x = event.getHistoricalX(pos, historyPos)
                y = event.getHistoricalY(pos, historyPos)
            } else {
                x = event.getX(pos)
                y = event.getY(pos)
            }
            list.add(TouchMouseEngine.Pointer(event.getPointerId(pos), x, y))
        }
        if (movedToEnd in 0 until n) {
            val moved = list.removeAt(movedToEnd)
            list.add(moved)
        }
        return list
    }

    /** Solta tudo (troca de modo/saída) — o overlay chama no release. */
    fun cancelGesture() {
        engine?.cancelGesture()
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val engine = engine ?: return
        if (!cursorVisible) return
        // Cursor por software na posição corrente do guest (o inverso do
        // mapeamento letterbox). Desenhado SÓ com o cursor do sistema
        // visível — o jogo que esconde o cursor desenha o sprite dele.
        val (sx, sy) = engine.guestToSurface(engine.cursorGuestX, engine.cursorGuestY)
        canvas.drawCircle(sx, sy, 12f, cursorPaint)
        canvas.drawLine(sx - 16f, sy, sx + 16f, sy, cursorPaint)
        canvas.drawLine(sx, sy - 16f, sx, sy + 16f, cursorPaint)
    }
}
