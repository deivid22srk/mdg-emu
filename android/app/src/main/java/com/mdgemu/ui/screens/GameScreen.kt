@file:OptIn(
    androidx.compose.material3.ExperimentalMaterial3Api::class,
    androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class,
)

package com.mdgemu.ui.screens

import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleOut
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Error
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.Menu
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.mdgemu.AppViewModel
import com.mdgemu.NativeBridge
import com.mdgemu.EmuInput
import com.mdgemu.GameRuntimeState
import com.mdgemu.GameErrorKind
import com.mdgemu.R
import com.mdgemu.data.BindingTarget
import com.mdgemu.data.ControlElement
import com.mdgemu.data.ControlElementType
import com.mdgemu.data.ControlMode
import com.mdgemu.data.PadOutputMode
import com.mdgemu.data.Dik
import com.mdgemu.data.CpuMode
import com.mdgemu.data.StickKeyMap
import com.mdgemu.ui.components.AnalogKeyMapper
import com.mdgemu.ui.components.ControlKeyMetrics
import com.mdgemu.ui.components.GamepadOverlay
import com.mdgemu.ui.components.KeyboardAsGamepadMapper
import com.mdgemu.ui.components.KeyboardAsGamepadOverlay
import com.mdgemu.ui.components.TouchMouseOverlay
import com.mdgemu.ui.components.VirtualKeyboardOverlay
import com.mdgemu.ui.controls.ControlElementsLayer
import com.mdgemu.ui.controls.ControlsEngine
import com.mdgemu.ui.controls.EngineListener
import com.mdgemu.ui.theme.spacing
import com.mdgemu.ui.theme.warning
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.util.Locale

/**
 * Tela do jogo: SurfaceView + StatsPill (TopStart) + botão de menu
 * discreto (TopCenter) + overlay de controles (gamepad ou teclado virtual).
 * O menu é uma tela de pausa por cima do jogo ([GamePauseOverlay]), no
 * estilo PPSSPP: o jogo fica visível atrás, os 5 save states ficam à
 * mostra e o menu principal é curto (Continuar/Configurações/Reiniciar/
 * Sair); as configurações abrem num segundo nível. Abrir a pausa congela
 * o jogo; Continuar/Voltar retoma.
 */
@Composable
fun GameScreen(
    viewModel: AppViewModel,
    onGameMode: (Boolean) -> Unit,
    onExit: () -> Unit,
    // Abrir a lista de perfis a partir do drawer (encerra o jogo — ver
    // App.kt): o editor embutido no drawer morreu; os perfis vivem fora
    // do jogo, na rota `controlProfiles`.
    onOpenControlProfiles: () -> Unit = {},
) {
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    val session = viewModel.gameSession
    val state = session.state
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var surfaceWidth by remember { mutableIntStateOf(0) }
    var surfaceHeight by remember { mutableIntStateOf(0) }
    var menuOpen by remember { mutableStateOf(false) }
    var settingsPage by remember { mutableStateOf<GameDrawerPage?>(null) }
    var nameEntryOpen by remember { mutableStateOf(false) }
    var nameText by remember { mutableStateOf("") }
    var confirmEnter by remember { mutableStateOf(true) }
    // Gamepad físico conectado: o overlay virtual some (ver
    // [PhysicalGamepad]) e volta sozinho ao desconectar, sem piscar —
    // o fluxo só muda quando um dispositivo entra/sai de verdade.
    val physicalGamepadConnected by viewModel.physicalGamepadConnected.collectAsStateWithLifecycle()
    // Com o drawer ou o diálogo de nome aberto, o pad opera a UI (foco/
    // voltar) em vez de ir para o guest (ver MainActivity.routeToGuest).
    LaunchedEffect(menuOpen, nameEntryOpen) {
        viewModel.setGamepadUiCapture(menuOpen || nameEntryOpen)
    }
    // Foco inicial da pausa em Continuar, para o D-pad do gamepad (ou do
    // teclado) operar a tela de pausa sem um primeiro toque.
    val resumeFocusRequester = remember { FocusRequester() }
    LaunchedEffect(menuOpen) {
        if (menuOpen) resumeFocusRequester.requestFocus()
    }
    // effectiveFor aloca um EffectiveSettings novo; cacheia por
    // settings/jogo para o overlay não recompor à toa.
    val gameKey = viewModel.selectedGame?.key
    val effective = remember(settings, gameKey) {
        settings.effectiveFor(gameKey)
    }
    // Mapeamento do analógico esquerdo para teclas: trocar o mapeamento
    // solta as teclas do anterior; pausar/sair solta tudo.
    val stickMapper = remember {
        AnalogKeyMapper { dik, pressed -> viewModel.sendKey(dik, pressed) }
    }
    LaunchedEffect(effective.leftStickKeys) {
        stickMapper.setMap(effective.leftStickKeys)
    }
    // DirectInput real (A7/A8/A11): o modo de saída alimenta o núcleo; no
    // modo GAMEPAD (padrão) a ponte analógico→teclas fica DESLIGADA — o
    // stick só existe no dispositivo DirectInput, nenhum teclado é gerado.
    // A presença segue o toggle do Virtual Gamepad (hot-plug A8).
    LaunchedEffect(effective.padOutputMode, effective.leftStickKeys) {
        NativeBridge.nativeSetPadOutputMode(effective.padOutputMode.wire)
        stickMapper.setMap(
            if (effective.padOutputMode == PadOutputMode.KEYBOARD_MOUSE) {
                effective.leftStickKeys
            } else {
                StickKeyMap.OFF
            },
        )
    }
    LaunchedEffect(state) {
        if (state !is GameRuntimeState.Running) stickMapper.releaseAll()
    }

    fun openMenu() {
        settingsPage = null
        session.refreshSaveSlots()
        session.clearSaveFeedback()
        viewModel.pauseGame()
        menuOpen = true
    }

    fun resumeFromMenu() {
        menuOpen = false
        settingsPage = null
        viewModel.resumeGame()
    }

    // Carregar um save state termina com o jogo retomando sozinho: fecha a
    // pausa e chama resumeGame() (antes o texto ficava preso em
    // "Carregando estado…" e o usuário precisava tocar em Retomar).
    var handledLoadToken by remember { mutableIntStateOf(0) }
    LaunchedEffect(session.loadCompletedToken) {
        if (session.loadCompletedToken != handledLoadToken) {
            handledLoadToken = session.loadCompletedToken
            menuOpen = false
            settingsPage = null
            viewModel.resumeGame()
        }
    }

    fun restartFromMenu() {
        val game = viewModel.selectedGame ?: return
        menuOpen = false
        settingsPage = null
        viewModel.prepareGame(game)
    }

    DisposableEffect(Unit) {
        onGameMode(true)
        onDispose {
            onGameMode(false)
            // Sem este reset, sair do jogo com o drawer aberto deixaria
            // o uiCapture preso em true e o pad iria para a UI no
            // próximo jogo em vez do guest.
            viewModel.setGamepadUiCapture(false)
        }
    }

    LaunchedEffect(Unit) {
        if (viewModel.selectedGame == null && viewModel.gameSession.state == GameRuntimeState.Idle) {
            onExit()
        }
    }

    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) {
        viewModel.pauseGame()
    }

    // Voltar com a pausa fechada: erro/fim sai do jogo; senão abre a
    // tela de pausa (o jogo congela atrás).
    BackHandler(enabled = !menuOpen) {
        if (state is GameRuntimeState.Error || state == GameRuntimeState.Finished) {
            viewModel.exitGame()
            onExit()
        } else {
            openMenu()
        }
    }

    LaunchedEffect(state) {
        if (state is GameRuntimeState.Running || state is GameRuntimeState.Paused) {
            while (true) {
                session.refreshStats()
                delay(500)
            }
        }
    }

    LaunchedEffect(state) {
        if (state is GameRuntimeState.Error || state == GameRuntimeState.Finished) {
            menuOpen = false
            settingsPage = null
        }
    }

    BoxWithConstraints(
        modifier = Modifier.fillMaxSize().background(Color.Black),
        contentAlignment = Alignment.Center,
    ) {
        // Proporção da área de jogo: Preencher ocupa a tela toda (como era);
        // 16:9/4:3/21:9 ajustam a SurfaceView mantendo a proporção, com
        // barras pretas nas sobras (letterbox/pillarbox). O núcleo continua
        // apresentando na SurfaceView; o swapchain recria no tamanho novo.
        val ratio = effective.aspectRatio.ratio
        val stageModifier = if (ratio == null) {
            Modifier.fillMaxSize()
        } else {
            val screenRatio = if (maxHeight.value > 0f) {
                maxWidth.value / maxHeight.value
            } else {
                ratio
            }
            if (screenRatio > ratio) {
                Modifier.fillMaxHeight().aspectRatio(ratio)
            } else {
                Modifier.fillMaxWidth().aspectRatio(ratio)
            }
        }
        Box(modifier = stageModifier) {
            GameSurface(
                session = session,
                modifier = Modifier.fillMaxSize(),
                onSurfaceSize = { width, height ->
                    surfaceWidth = width
                    surfaceHeight = height
                },
            )

            if (settings.showFps && !menuOpen) {
                // Deslocado para a direita do ombro L (canto superior
                // esquerdo do overlay): antes o L ficava sobre o HUD.
                val clearShoulder = settings.touchControlsEnabled &&
                    effective.controlMode != ControlMode.TOUCH_MOUSE
                StatsPill(
                    session = session,
                    state = state,
                    modifier = Modifier
                        .align(Alignment.TopStart)
                        .windowInsetsPadding(WindowInsets.displayCutout)
                        .padding(
                            start = if (clearShoulder) {
                                MaterialTheme.spacing.xl +
                                    ControlKeyMetrics.gamepadExtraSize +
                                    MaterialTheme.spacing.sm
                            } else {
                                MaterialTheme.spacing.md
                            },
                            top = MaterialTheme.spacing.md,
                        ),
                )
            }

            if (!menuOpen &&
                (state is GameRuntimeState.Running || state is GameRuntimeState.Paused)
            ) {
                // Um único botão pequeno e semi-transparente no topo, entre
                // o StatsPill (TopStart) e o ombro R (TopEnd) — não cobre o
                // centro da tela. Abre o drawer pausado. Alfa 0.55, igual
                // ao do StatsPill: 0.45 deixava os ícones lavados sobre
                // frames claros do jogo.
                Surface(
                    modifier = Modifier
                        .align(Alignment.TopCenter)
                        .windowInsetsPadding(WindowInsets.displayCutout)
                        .padding(top = MaterialTheme.spacing.md),
                    shape = CircleShape,
                    color = Color.Black.copy(alpha = 0.55f),
                    contentColor = Color.White,
                ) {
                    Row {
                        IconButton(onClick = { openMenu() }) {
                            Icon(Icons.Filled.Menu, contentDescription = stringResource(R.string.drawer_open_menu))
                        }
                        IconButton(onClick = { nameEntryOpen = true }) {
                            Icon(
                                Icons.Filled.Keyboard,
                                contentDescription = stringResource(R.string.name_entry_open),
                            )
                        }
                    }
                }
            }

            if (nameEntryOpen) {
                val focusRequester = remember { FocusRequester() }
                LaunchedEffect(Unit) { focusRequester.requestFocus() }
                // Caracteres sem tecla no guest (ex.: ã, €) seriam
                // descartados em silêncio por nameTypeSteps — avise quais
                // antes de enviar, em vez de digitar um nome diferente do
                // que o usuário escreveu.
                val unsupported = unsupportedNameChars(nameText)
                AlertDialog(
                    onDismissRequest = { nameEntryOpen = false },
                    title = { Text(stringResource(R.string.name_entry_title)) },
                    text = {
                        Column {
                            OutlinedTextField(
                                value = nameText,
                                onValueChange = { nameText = it },
                                label = { Text(stringResource(R.string.name_entry_label)) },
                                supportingText = {
                                    if (unsupported.isNotEmpty()) {
                                        Text(
                                            stringResource(
                                                R.string.name_entry_unsupported_chars,
                                                unsupported,
                                            ),
                                        )
                                    }
                                },
                                isError = unsupported.isNotEmpty(),
                                singleLine = true,
                                modifier = Modifier.focusRequester(focusRequester),
                            )
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Checkbox(
                                    checked = confirmEnter,
                                    onCheckedChange = { confirmEnter = it },
                                )
                                Text(stringResource(R.string.name_entry_confirm_enter))
                            }
                        }
                    },
                    confirmButton = {
                        TextButton(
                            onClick = {
                                nameEntryOpen = false
                                if (state is GameRuntimeState.Paused) viewModel.resumeGame()
                                scope.launch {
                                    typeNameText(nameText, confirmEnter, viewModel::sendInjectedKey)
                                }
                            },
                        ) { Text(stringResource(R.string.name_entry_send)) }
                    },
                    dismissButton = {
                        TextButton(onClick = { nameEntryOpen = false }) {
                            Text(stringResource(R.string.name_entry_cancel))
                        }
                    },
                )
            }

            if (!menuOpen && settings.touchControlsEnabled &&
                (state is GameRuntimeState.Running || state is GameRuntimeState.Paused)
            ) {
                // Perfil com elementos visíveis desenha na camada de
                // elementos (padrões incluídos — editar o padrão afeta
                // o jogo). Exceções, onde a camada NÃO pode preemptar o
                // overlay do modo: mouse por toque (o perfil efetivo
                // desse modo é o padrão do gamepad — mostrar gamepad no
                // modo mouse era regressão do merge) e gamepad físico
                // conectado (o overlay virtual some, como no legado;
                // teclado virtual fica, o pad não digita). Sem
                // elementos visíveis, cai no overlay legado do modo.
                val hideForPhysicalPad = effective.controlMode != ControlMode.KEYBOARD &&
                    physicalGamepadConnected && settings.gamepadEnabled
                val profileElements = remember(
                    effective.controlProfile,
                    effective.controlMode,
                    effective.analogSticks,
                    effective.leftHanded,
                    hideForPhysicalPad,
                ) {
                    if (effective.controlMode == ControlMode.TOUCH_MOUSE || hideForPhysicalPad) {
                        null
                    } else {
                        profileOverlayElements(
                            elements = effective.controlProfile.elements,
                            analogSticks = effective.analogSticks,
                            leftHanded = effective.leftHanded,
                        )
                    }
                }
                if (profileElements != null) {
                    // Teclado-como-gamepad: as teclas do perfil viram
                    // botões/eixos do pad (mesmo mapper do legado), não
                    // teclado do guest.
                    val padMapper = remember(viewModel) {
                        KeyboardAsGamepadMapper(
                            onInput = viewModel::sendTouchInput,
                            onAxis = viewModel::sendTouchAxis,
                        )
                    }
                    DisposableEffect(padMapper) { onDispose { padMapper.releaseAll() } }
                    val engineListener = remember(
                        viewModel,
                        effective.controlMode,
                        effective.padOutputMode,
                        effective.leftStickKeys,
                        padMapper,
                        stickMapper,
                    ) {
                        object : EngineListener {
                            override fun onPadButton(code: Int, pressed: Boolean) =
                                viewModel.sendTouchInput(code, pressed)

                            override fun onPadAxis(stick: Int, x: Float, y: Float) {
                                if (stick == EmuInput.STICK_LEFT &&
                                    effective.padOutputMode == PadOutputMode.KEYBOARD_MOUSE &&
                                    effective.leftStickKeys != StickKeyMap.OFF
                                ) {
                                    // Analógico mapeado para teclas: só
                                    // teclas, sem eixo (como no legado).
                                    stickMapper.onAxis(x, y)
                                } else {
                                    viewModel.sendTouchAxis(stick, x, y)
                                }
                            }

                            override fun onKey(dik: Int, pressed: Boolean) {
                                if (effective.controlMode == ControlMode.KEYBOARD_AS_GAMEPAD) {
                                    padMapper.onKey(dik, pressed)
                                } else {
                                    viewModel.sendKey(dik, pressed)
                                }
                            }

                            override fun onMouseButton(code: Int, pressed: Boolean) =
                                viewModel.sendTouchMouseButton(code, pressed)

                            override fun onMouseMove(dx: Int, dy: Int) =
                                viewModel.sendTouchMouseMove(dx, dy)

                            override fun onMouseWheel(notches: Int) =
                                viewModel.sendTouchMouseWheel(notches)
                        }
                    }
                    val engine = remember(profileElements) {
                        ControlsEngine(profileElements, engineListener)
                    }
                    DisposableEffect(engine) { onDispose { engine.releaseAll() } }
                    // Holds agendados (holdMs > 0): tick leve a cada 50 ms.
                    LaunchedEffect(engine) {
                        while (true) {
                            kotlinx.coroutines.delay(50)
                            engine.tick()
                        }
                    }
                    ControlElementsLayer(
                        elements = profileElements,
                        engine = engine,
                        // Opacidade/tamanho do touch das configurações:
                        // a camada os ignorava e o overlay saía maior e
                        // mais opaco que o configurado.
                        globalOpacity = effective.touchOpacity,
                        touchScale = effective.touchScale,
                        modifier = Modifier
                            .fillMaxSize()
                            .windowInsetsPadding(WindowInsets.displayCutout),
                    )
                } else if (effective.controlMode == ControlMode.KEYBOARD) {
                    // Teclado virtual fica: o gamepad físico não digita.
                    VirtualKeyboardOverlay(
                        layout = effective.keyboardLayout,
                        settings = effective,
                        onKey = viewModel::sendKey,
                        modifier = Modifier
                            .fillMaxSize()
                            .windowInsetsPadding(WindowInsets.displayCutout),
                    )
                } else if (effective.controlMode == ControlMode.TOUCH_MOUSE) {
                    // Mouse por toque: a tela inteira é a superfície de
                    // mouse (trackpad/absoluto + cliques + roda). Nenhum
                    // overlay de gamepad existe neste modo — nenhuma view
                    // invisível captura toque; o gamepad físico segue pelo
                    // caminho do MainActivity (não passa por overlays).
                    TouchMouseOverlay(
                        settings = effective,
                        surfaceWidth = surfaceWidth,
                        surfaceHeight = surfaceHeight,
                        onInput = viewModel::sendTouchMouseButton,
                        modifier = Modifier
                            .fillMaxSize()
                            .windowInsetsPadding(WindowInsets.displayCutout),
                    )
                } else if (gamepadOverlayVisible(
                        touchControlsEnabled = settings.touchControlsEnabled,
                        controlMode = effective.controlMode,
                        physicalGamepadConnected = physicalGamepadConnected,
                        gamepadEnabled = settings.gamepadEnabled,
                    )
                ) {
                    // Overlay de gamepad (toque ou teclado-como-gamepad)
                    // some com o controle físico conectado e volta ao
                    // desconectar — sem piscar (ver physicalGamepadConnected).
                    if (effective.controlMode == ControlMode.KEYBOARD_AS_GAMEPAD) {
                        // Teclas viram botões/eixos do gamepad (mesmo caminho do
                        // GamepadOverlay); ao sair do perfil, o mapper solta tudo.
                        val padMapper = remember(viewModel) {
                            KeyboardAsGamepadMapper(
                                onInput = viewModel::sendTouchInput,
                                onAxis = viewModel::sendTouchAxis,
                            )
                        }
                        DisposableEffect(padMapper) {
                            onDispose { padMapper.releaseAll() }
                        }
                        KeyboardAsGamepadOverlay(
                            settings = effective,
                            onKey = padMapper::onKey,
                            modifier = Modifier
                                .fillMaxSize()
                                .windowInsetsPadding(WindowInsets.displayCutout),
                        )
                    } else {
                        GamepadOverlay(
                            settings = effective,
                            onInput = viewModel::sendTouchInput,
                            onAxis = { stick, x, y ->
                                if (stick == EmuInput.STICK_LEFT &&
                                    effective.leftStickKeys != StickKeyMap.OFF
                                ) {
                                    // Analógico mapeado para teclas: só teclas,
                                    // sem eixo (o mapper solta ao voltar ao centro).
                                    stickMapper.onAxis(x, y)
                                } else {
                                    viewModel.sendTouchAxis(stick, x, y)
                                }
                            },
                            layout = effective.gamepadLayout,
                            onKey = viewModel::sendKey,
                            modifier = Modifier
                                .fillMaxSize()
                                .windowInsetsPadding(WindowInsets.displayCutout),
                        )
                    }
                }
            }

        }

            when (state) {
                GameRuntimeState.Preparing -> GameOverlayMessage(
                    title = stringResource(R.string.game_preparing),
                    body = stringResource(R.string.game_preparing_body),
                    showSpinner = true,
                )
                is GameRuntimeState.Error -> GameErrorOverlay(
                    kind = state.kind,
                    detail = state.detail,
                    onRetry = {
                        val game = viewModel.selectedGame
                        if (game != null) {
                            viewModel.prepareGame(game)
                        }
                    },
                    onOpenAllFiles = {
                        com.mdgemu.GameFolder.ensureAllFilesAccess(context)
                    },
                    onExit = {
                        viewModel.exitGame()
                        onExit()
                    },
                )
                GameRuntimeState.Finished -> GameOverlayMessage(
                    title = stringResource(R.string.game_finished_title),
                    body = stringResource(R.string.game_finished_body),
                    showSpinner = false,
                    actionLabel = stringResource(R.string.action_back),
                    onAction = {
                        viewModel.exitGame()
                        onExit()
                    },
                )
                else -> Unit
            }

            // Tela de pausa por cima do jogo: fundo escurecido (jogo
            // visível atrás) + folha de papel flutuante sobre ele. A
            // folha anima a própria entrada (slide/tilt/scale de 300 ms,
            // alpha em 130 ms) dentro de PaperSheet; a saída espelha o
            // gesto com slide para baixo + escala + fade do overlay
            // inteiro, TODOS com a mesma duração (180 ms) para o fade
            // terminar junto com o slide e nenhuma faixa sem dim ficar
            // exposta. A folha não tem Animatable de saída próprio porque
            // o AnimatedVisibility a mantém composta só até o exit acabar.
            AnimatedVisibility(
                visible = menuOpen,
                enter = fadeIn(animationSpec = tween(160)),
                exit = fadeOut(animationSpec = tween(180)) +
                    slideOutVertically(
                        animationSpec = tween(durationMillis = 180, easing = FastOutSlowInEasing),
                        targetOffsetY = { it / 16 },
                    ) +
                    scaleOut(targetScale = 0.98f, animationSpec = tween(180)),
                modifier = Modifier.fillMaxSize(),
            ) {
                GamePauseOverlay(
                    viewModel = viewModel,
                    session = session,
                    state = state,
                    settingsPage = settingsPage,
                    onPageChange = { settingsPage = it },
                    onResume = { resumeFromMenu() },
                    onRestart = { restartFromMenu() },
                    onExit = {
                        viewModel.exitGame()
                        onExit()
                    },
                    onOpenControlProfiles = onOpenControlProfiles,
                    resumeFocusRequester = resumeFocusRequester,
                    modifier = Modifier.fillMaxSize(),
                )
            }
    }

    // Voltar com a pausa aberta: na tela principal retoma o jogo; nas
    // configurações volta um nível (categoria → lista → pausa).
    BackHandler(enabled = menuOpen) {
        if (settingsPage == null) {
            resumeFromMenu()
        } else {
            settingsPage = null
        }
    }
}

@Composable
private fun GameSurface(
    session: com.mdgemu.GameSession,
    onSurfaceSize: (Int, Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    val holderCallback = remember {
        object : SurfaceHolder.Callback {
            override fun surfaceCreated(holder: SurfaceHolder) {
                // O tamanho pode ser 0 aqui; o surfaceChanged entrega o real.
                val frame = holder.surfaceFrame
                if (frame.width() > 0 && frame.height() > 0) {
                    onSurfaceSize(frame.width(), frame.height())
                    session.attachSurface(holder.surface, frame.width(), frame.height())
                }
            }

            override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
                onSurfaceSize(width, height)
                session.attachSurface(holder.surface, width, height)
            }

            override fun surfaceDestroyed(holder: SurfaceHolder) {
                session.detachSurface()
            }
        }
    }
    DisposableEffect(session) {
        onDispose { session.detachSurface() }
    }
    AndroidView(
        modifier = modifier,
        factory = { context ->
            SurfaceView(context).also { view ->
                view.holder.addCallback(holderCallback)
                view.setZOrderOnTop(false)
                view.holder.setFormat(android.graphics.PixelFormat.RGBA_8888)
            }
        },
        onRelease = { view ->
            view.holder.removeCallback(holderCallback)
        },
    )
}

@Composable
private fun StatsPill(
    session: com.mdgemu.GameSession,
    state: GameRuntimeState,
    modifier: Modifier = Modifier,
) {
    // Lê os stats aqui dentro (e não na tela): o tick de 500 ms do loop de
    // stats recompõe só esta pílula, não a tela do jogo inteira.
    val stats = session.stats
    Surface(
        modifier = modifier,
        shape = MaterialTheme.shapes.large,
        // Achado V-06 do crítico (rodada 5): a 55% o chip sumia no fundo
        // preto do jogo; a 75% fica legível sem dominar a cena.
        color = Color.Black.copy(alpha = 0.75f),
        contentColor = Color.White,
    ) {
        Column(Modifier.padding(horizontal = MaterialTheme.spacing.md, vertical = MaterialTheme.spacing.sm)) {
            Text(
                text = stringResource(R.string.overlay_fps_format, stats.fps),
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.Bold,
            )
            Text(
                text = stringResource(
                    R.string.overlay_detail_format,
                    formatCount(stats.instructions),
                    if (stats.mode == CpuMode.JIT) {
                        stringResource(R.string.stats_mode_jit)
                    } else {
                        stringResource(R.string.stats_mode_interp)
                    },
                ),
                style = MaterialTheme.typography.labelSmall,
                color = Color.White.copy(alpha = 0.92f),
            )
            if (state is GameRuntimeState.Paused) {
                Text(
                    text = stringResource(R.string.game_paused),
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.warning,
                )
            }
        }
    }
}

@Composable
private fun GameOverlayMessage(
    title: String,
    body: String,
    showSpinner: Boolean,
    actionLabel: String? = null,
    onAction: (() -> Unit)? = null,
) {
    Box(
        Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.72f)),
        contentAlignment = Alignment.Center,
    ) {
        Surface(
            shape = MaterialTheme.shapes.extraLarge,
            color = MaterialTheme.colorScheme.surface,
            tonalElevation = 6.dp,
            modifier = Modifier.padding(MaterialTheme.spacing.xxl),
        ) {
            Column(
                modifier = Modifier.padding(MaterialTheme.spacing.xxl),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                if (showSpinner) {
                    com.mdgemu.ui.components.LoadingState(message = title)
                } else {
                    Text(text = title, style = MaterialTheme.typography.headlineSmall)
                    Spacer(Modifier.height(MaterialTheme.spacing.sm))
                    Text(
                        text = body,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                if (actionLabel != null && onAction != null) {
                    Spacer(Modifier.height(MaterialTheme.spacing.lg))
                    Button(onClick = onAction) { Text(actionLabel) }
                }
            }
        }
    }
}

@Composable
private fun GameErrorOverlay(
    kind: GameErrorKind,
    detail: String?,
    onRetry: () -> Unit,
    onExit: () -> Unit,
    onOpenAllFiles: () -> Unit,
) {
    val title = when (kind) {
        GameErrorKind.NATIVE_MISSING -> stringResource(R.string.game_native_missing_title)
        GameErrorKind.FOLDER_LOST -> stringResource(R.string.error_folder_lost_title)
        GameErrorKind.START_FAILED -> stringResource(R.string.error_start_title)
    }
    val body = when (kind) {
        GameErrorKind.NATIVE_MISSING -> stringResource(R.string.game_native_missing_body)
        GameErrorKind.FOLDER_LOST -> stringResource(R.string.error_folder_lost_body)
        GameErrorKind.START_FAILED -> stringResource(R.string.error_start_body)
    }
    Box(
        Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.78f)),
        contentAlignment = Alignment.Center,
    ) {
        Surface(
            modifier = Modifier.padding(MaterialTheme.spacing.xxl),
            shape = MaterialTheme.shapes.extraLarge,
            color = MaterialTheme.colorScheme.errorContainer,
            contentColor = MaterialTheme.colorScheme.onErrorContainer,
        ) {
            Column(Modifier.padding(MaterialTheme.spacing.xxl), horizontalAlignment = Alignment.CenterHorizontally) {
                Icon(Icons.Filled.Error, contentDescription = null, modifier = Modifier.size(48.dp)) // Ícone de estado de erro (48dp — dimensão de componente, não espaçamento).
                Spacer(Modifier.height(MaterialTheme.spacing.md))
                Text(text = title, style = MaterialTheme.typography.headlineSmall)
                Spacer(Modifier.height(MaterialTheme.spacing.sm))
                Text(text = body, style = MaterialTheme.typography.bodyMedium)
                if (!detail.isNullOrBlank()) {
                    Spacer(Modifier.height(MaterialTheme.spacing.sm))
                    Text(
                        text = detail,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onErrorContainer.copy(alpha = 0.8f),
                    )
                }
                Spacer(Modifier.height(MaterialTheme.spacing.xl))
                if (kind == GameErrorKind.FOLDER_LOST) {
                    Button(onClick = onOpenAllFiles) {
                        Text(stringResource(R.string.folders_grant_access))
                    }
                    Spacer(Modifier.height(MaterialTheme.spacing.md))
                }
                Row(horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md)) {
                    Button(onClick = onRetry) { Text(stringResource(R.string.action_retry)) }
                    FilledTonalButton(onClick = onExit) {
                        Text(stringResource(R.string.action_back))
                    }
                }
            }
        }
    }
}

/**
 * O overlay virtual de gamepad (toque ou teclado-como-gamepad) aparece?
 *
 * Some com qualquer controle físico conectado — e volta ao desconectar —
 * mas só quando o gamepad físico está habilitado: com o pad desligado o
 * overlay sumir deixaria o usuário sem nenhuma entrada. O teclado virtual
 * ([ControlMode.KEYBOARD]) fica sempre: o gamepad físico não digita.
 * A auditoria dos casos (nenhum/um/dois controles, desconexão no jogo,
 * controle já conectado ao abrir o jogo) está no relatório da frente de
 * controle físico; o comportamento é o mesmo do fluxo
 * `physicalGamepadConnected`, que só muda quando um dispositivo entra/sai.
 */
internal fun gamepadOverlayVisible(
    touchControlsEnabled: Boolean,
    controlMode: ControlMode,
    physicalGamepadConnected: Boolean,
    gamepadEnabled: Boolean,
): Boolean = touchControlsEnabled && controlMode != ControlMode.KEYBOARD &&
    controlMode != ControlMode.TOUCH_MOUSE &&
    !(physicalGamepadConnected && gamepadEnabled)

/**
 * Elementos do perfil como o overlay deve desenhá-los, ou `null` sem
 * elemento visível (o chamador cai no overlay legado do modo).
 *
 * - Analógicos desligados nas configurações escondem os sticks (o
 *   legado respeitava o toggle; a camada de elementos, não).
 * - Canhoto espelha os clusters (D-pad/face/sticks trocam de lado,
 *   como no legado), mas NÃO os ombros nem SELECT/START: L continua
 *   no canto superior esquerdo e SELECT à esquerda de START.
 */
internal fun profileOverlayElements(
    elements: List<ControlElement>,
    analogSticks: Boolean,
    leftHanded: Boolean,
): List<ControlElement>? {
    val visible = elements.filter { it.visible }
        .filter { analogSticks || it.type != ControlElementType.STICK }
    if (visible.isEmpty()) return null
    if (!leftHanded) return visible
    val keepSide = setOf(
        EmuInput.SHOULDER_L, EmuInput.SHOULDER_R, EmuInput.SELECT, EmuInput.START,
    )
    return visible.map { element ->
        val fixed = element.bindings.size == 1 &&
            element.bindings[0].target == BindingTarget.GAMEPAD &&
            element.bindings[0].code in keepSide
        // Só clusters do gamepad espelham: tecla de teclado virtual
        // (ou extra de tecla) fica onde o perfil a pôs.
        val gamepadCluster = element.type == ControlElementType.STICK ||
            element.type == ControlElementType.D_PAD ||
            (element.bindings.isNotEmpty() &&
                element.bindings.all { it.target == BindingTarget.GAMEPAD })
        if (fixed || !gamepadCluster) element else element.copy(x = 1f - element.x)
    }
}

/**
 * Tempo que cada tecla fica segurada ao digitar o nome no guest (ms).
 * Medido (Batman, tela "PLEASE ENTER NAME", headless): a tecla só é registrada
 * se ficar pressionada por ~4 frames — hold de 300k instruções (~2 frames)
 * registrou 0 de 4 letras, 450k (~3 frames) registrou 1 de 4 ("L"), 600k
 * (~4 frames) registrou 4 de 4 ("HAIL"). Os 60 ms antigos (~2 frames a 35 FPS)
 * perdiam a maioria das teclas ("hail" → "A"/"AH" no celular). 180 ms ≈ 6 frames
 * a 30 FPS, com folga acima do limiar e abaixo do auto-repeat do jogo (holds de
 * ~8 frames não repetiram).
 */
internal const val NAME_KEY_HOLD_MS = 180L

/** Intervalo entre teclas ao digitar o nome no guest (ms). */
internal const val NAME_KEY_GAP_MS = 60L

/** Um passo da digitação do nome: envia [dik] ([pressed] = pressiona/solta) e espera [delayAfterMs] depois. */
internal data class NameTypeStep(val dik: Int, val pressed: Boolean, val delayAfterMs: Long)

/**
 * Caracteres de [text] sem tecla no [Dik.forChar] — não chegam ao jogo e
 * [nameTypeSteps] os descarta. Distintos, na ordem em que aparecem,
 * separados por ", " para exibir no diálogo de nome.
 */
internal fun unsupportedNameChars(text: String): String =
    text.filter { Dik.forChar(it) == null }.toSet().joinToString(", ")

/** Monta a sequência de teclas + esperas para digitar [text] no guest (Shift p/ maiúsculas). */
internal fun nameTypeSteps(text: String, confirmEnter: Boolean): List<NameTypeStep> {
    val steps = mutableListOf<NameTypeStep>()
    for (ch in text) {
        val (dik, shift) = Dik.forChar(ch) ?: continue
        if (shift) steps += NameTypeStep(Dik.LSHIFT, true, 0)
        steps += NameTypeStep(dik, true, NAME_KEY_HOLD_MS)
        if (shift) {
            steps += NameTypeStep(dik, false, 0)
            steps += NameTypeStep(Dik.LSHIFT, false, NAME_KEY_GAP_MS)
        } else {
            steps += NameTypeStep(dik, false, NAME_KEY_GAP_MS)
        }
    }
    if (confirmEnter) {
        steps += NameTypeStep(Dik.RETURN, true, NAME_KEY_HOLD_MS)
        steps += NameTypeStep(Dik.RETURN, false, 0)
    }
    return steps
}

/** Digita [text] caractere a caractere no guest (ver [nameTypeSteps] p/ o timing). */
internal suspend fun typeNameText(
    text: String,
    confirmEnter: Boolean,
    sendKey: (Int, Boolean) -> Unit,
) {
    for (step in nameTypeSteps(text, confirmEnter)) {
        sendKey(step.dik, step.pressed)
        if (step.delayAfterMs > 0) delay(step.delayAfterMs)
    }
}

internal fun formatCount(value: Long): String = when {
    value >= 1_000_000_000 -> String.format(Locale.US, "%.1fB", value / 1_000_000_000.0)
    value >= 1_000_000 -> String.format(Locale.US, "%.1fM", value / 1_000_000.0)
    value >= 1_000 -> String.format(Locale.US, "%.1fk", value / 1_000.0)
    else -> value.toString()
}
