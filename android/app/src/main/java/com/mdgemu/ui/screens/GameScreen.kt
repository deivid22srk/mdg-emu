@file:OptIn(
    androidx.compose.material3.ExperimentalMaterial3Api::class,
    androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class,
)

package com.mdgemu.ui.screens

import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Error
import androidx.compose.material.icons.filled.ExitToApp
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonGroup
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalFloatingToolbar
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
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
import com.mdgemu.GameRuntimeState
import com.mdgemu.GameErrorKind
import com.mdgemu.R
import com.mdgemu.data.AppSettings
import com.mdgemu.data.CpuMode
import com.mdgemu.data.Resolution
import com.mdgemu.ui.components.GamepadOverlay
import com.mdgemu.ui.components.InfoPill
import com.mdgemu.ui.components.RestartBadge
import com.mdgemu.ui.components.SectionCard
import com.mdgemu.ui.components.SettingsDivider
import com.mdgemu.ui.components.SwitchRow
import com.mdgemu.ui.theme.spacing
import com.mdgemu.ui.theme.warning
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.util.Locale

@Composable
fun GameScreen(
    viewModel: AppViewModel,
    onGameMode: (Boolean) -> Unit,
    onOpenGameSettings: () -> Unit,
    onExit: () -> Unit,
) {
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    val session = viewModel.gameSession
    val state = session.state
    var pauseSheet by remember { mutableStateOf(false) }
    val sheetState = rememberModalBottomSheetState()
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var surfaceWidth by remember { mutableIntStateOf(0) }
    var surfaceHeight by remember { mutableIntStateOf(0) }

    DisposableEffect(Unit) {
        onGameMode(true)
        onDispose { onGameMode(false) }
    }

    LaunchedEffect(Unit) {
        if (viewModel.selectedGame == null && viewModel.gameSession.state == GameRuntimeState.Idle) {
            onExit()
        }
    }

    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) {
        viewModel.pauseGame()
    }

    BackHandler {
        if (state is GameRuntimeState.Error || state == GameRuntimeState.Finished) {
            viewModel.exitGame()
            onExit()
        } else {
            pauseSheet = true
            viewModel.pauseGame()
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
            pauseSheet = false
        }
    }

    Box(Modifier.fillMaxSize().background(Color.Black)) {
        GameSurface(
            session = session,
            onSurfaceSize = { width, height ->
                surfaceWidth = width
                surfaceHeight = height
            },
        )

        if (settings.showFps) {
            StatsPill(
                session = session,
                state = state,
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .windowInsetsPadding(WindowInsets.displayCutout)
                    .padding(MaterialTheme.spacing.md),
            )
        }

        if (state is GameRuntimeState.Running || state is GameRuntimeState.Paused) {
            HorizontalFloatingToolbar(
                expanded = true,
                modifier = Modifier
                    .align(Alignment.TopCenter)
                    .windowInsetsPadding(WindowInsets.displayCutout)
                    .padding(top = MaterialTheme.spacing.md),
            ) {
                IconButton(onClick = {
                    pauseSheet = true
                    viewModel.pauseGame()
                }) {
                    Icon(Icons.Filled.Pause, contentDescription = stringResource(R.string.overlay_pause))
                }
                IconButton(onClick = { viewModel.setShowFps(!settings.showFps) }) {
                    Icon(Icons.Filled.Speed, contentDescription = stringResource(R.string.overlay_stats))
                }
                IconButton(onClick = {
                    pauseSheet = true
                    viewModel.pauseGame()
                }) {
                    Icon(Icons.Filled.Settings, contentDescription = stringResource(R.string.nav_settings))
                }
            }
        }

        if (settings.touchControlsEnabled &&
            (state is GameRuntimeState.Running || state is GameRuntimeState.Paused)
        ) {
            // effectiveFor aloca um EffectiveSettings novo; cacheia por
            // settings/jogo para o overlay não recompor à toa.
            val gameKey = viewModel.selectedGame?.key
            val effective = remember(settings, gameKey) {
                settings.effectiveFor(gameKey)
            }
            GamepadOverlay(
                settings = effective,
                onInput = viewModel::sendTouchInput,
                onAxis = viewModel::sendTouchAxis,
                modifier = Modifier
                    .fillMaxSize()
                    .windowInsetsPadding(WindowInsets.displayCutout),
            )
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
    }

    if (pauseSheet) {
        ModalBottomSheet(
            onDismissRequest = { pauseSheet = false },
            sheetState = sheetState,
        ) {
            PauseSheetContent(
                settings = settings,
                state = state,
                session = session,
                surfaceWidth = surfaceWidth,
                surfaceHeight = surfaceHeight,
                onResume = {
                    scope.launch {
                        sheetState.hide()
                    }.invokeOnCompletion {
                        pauseSheet = false
                        viewModel.resumeGame()
                    }
                },
                onQuickSettings = {
                    // Fecha a sheet e abre as configurações por jogo; o loop
                    // continua pausado até o usuário voltar e retomar.
                    scope.launch {
                        sheetState.hide()
                    }.invokeOnCompletion {
                        pauseSheet = false
                        onOpenGameSettings()
                    }
                },
                onExit = {
                    viewModel.exitGame()
                    pauseSheet = false
                    onExit()
                },
                viewModel = viewModel,
            )
        }
    }
}

@Composable
private fun GameSurface(
    session: com.mdgemu.GameSession,
    onSurfaceSize: (Int, Int) -> Unit,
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
        modifier = Modifier.fillMaxSize(),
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
        color = Color.Black.copy(alpha = 0.55f),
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
                color = Color.White.copy(alpha = 0.8f),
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
                Icon(Icons.Filled.Error, contentDescription = null, modifier = Modifier.size(40.dp))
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

@Composable
private fun PauseSheetContent(
    settings: AppSettings,
    state: GameRuntimeState,
    session: com.mdgemu.GameSession,
    surfaceWidth: Int,
    surfaceHeight: Int,
    onResume: () -> Unit,
    onQuickSettings: () -> Unit,
    onExit: () -> Unit,
    viewModel: AppViewModel,
) {
    val stats = session.stats
    val game = viewModel.selectedGame
    val effective = settings.effectiveFor(game?.key)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = MaterialTheme.spacing.xl, vertical = MaterialTheme.spacing.sm),
        verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.lg),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column {
                Text(
                    text = if (state is GameRuntimeState.Paused) {
                        stringResource(R.string.game_paused)
                    } else {
                        stringResource(R.string.overlay_pause)
                    },
                    style = MaterialTheme.typography.headlineSmall,
                )
                Text(
                    text = game?.name ?: stringResource(R.string.app_name),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            InfoPill(
                text = if (stats.mode == CpuMode.JIT) {
                    stringResource(R.string.stats_mode_jit)
                } else {
                    stringResource(R.string.stats_mode_interp)
                },
                icon = Icons.Filled.Speed,
            )
        }

        Surface(
            shape = MaterialTheme.shapes.large,
            color = MaterialTheme.colorScheme.surfaceContainerLow,
        ) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(MaterialTheme.spacing.lg),
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                PauseStat(stringResource(R.string.overlay_fps_format, stats.fps))
                PauseStat(stringResource(R.string.overlay_detail_format, formatCount(stats.instructions), ""))
                PauseStat("${surfaceWidth}x${surfaceHeight}")
            }
        }

        Row(horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md)) {
            Button(onClick = onResume, modifier = Modifier.weight(1f)) {
                Icon(Icons.Filled.PlayArrow, contentDescription = null)
                Spacer(Modifier.width(MaterialTheme.spacing.xs))
                Text(stringResource(R.string.action_resume))
            }
            FilledTonalButton(onClick = onExit) {
                Icon(Icons.Filled.ExitToApp, contentDescription = null)
                Spacer(Modifier.width(MaterialTheme.spacing.xs))
                Text(stringResource(R.string.action_quit_game))
            }
        }

        SectionCard(title = stringResource(R.string.pause_quick_settings)) {
            Column(Modifier.padding(MaterialTheme.spacing.xl)) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(
                        text = stringResource(R.string.settings_cpu_mode),
                        style = MaterialTheme.typography.bodyLarge,
                    )
                    RestartBadge()
                }
                Spacer(Modifier.height(MaterialTheme.spacing.sm))
                val jitLabel = stringResource(R.string.settings_cpu_jit)
                val interpLabel = stringResource(R.string.settings_cpu_interp)
                ButtonGroup(
                    overflowIndicator = { ButtonGroupDefaults.OverflowIndicator(it) },
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    toggleableItem(
                        checked = settings.cpuMode == CpuMode.JIT,
                        label = jitLabel,
                        onCheckedChange = { if (it) viewModel.setCpuMode(CpuMode.JIT) },
                        weight = 1f,
                    )
                    toggleableItem(
                        checked = settings.cpuMode == CpuMode.INTERPRETER,
                        label = interpLabel,
                        onCheckedChange = { if (it) viewModel.setCpuMode(CpuMode.INTERPRETER) },
                        weight = 1f,
                    )
                }
                Spacer(Modifier.height(MaterialTheme.spacing.lg))
                Text(
                    text = stringResource(R.string.settings_fps_limit),
                    style = MaterialTheme.typography.bodyLarge,
                )
                Spacer(Modifier.height(MaterialTheme.spacing.sm))
                com.mdgemu.ui.components.OptionPillRow(
                    options = listOf(
                        "30", "45", "60", "90", "120",
                        stringResource(R.string.settings_fps_unlimited_short),
                    ),
                    selectedIndex = AppSettings.FPS_OPTIONS.indexOf(settings.fpsLimit).coerceAtLeast(0),
                    onSelected = { index -> viewModel.setFpsLimit(AppSettings.FPS_OPTIONS[index]) },
                )
                Spacer(Modifier.height(MaterialTheme.spacing.lg))
                Text(
                    text = stringResource(R.string.settings_resolution),
                    style = MaterialTheme.typography.bodyLarge,
                )
                Spacer(Modifier.height(MaterialTheme.spacing.sm))
                com.mdgemu.ui.components.OptionPillRow(
                    options = Resolution.entries.map { resolutionLabel(it) },
                    selectedIndex = Resolution.entries.indexOf(settings.resolution),
                    onSelected = { index -> viewModel.setResolution(Resolution.entries[index]) },
                )
                Spacer(Modifier.height(MaterialTheme.spacing.sm))
                Text(
                    text = stringResource(R.string.settings_apply_restart_hint),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }

        SectionCard(title = stringResource(R.string.settings_controls)) {
            SwitchRow(
                title = stringResource(R.string.settings_controls_enabled),
                summary = stringResource(R.string.settings_controls_enabled_summary),
                checked = settings.touchControlsEnabled,
                onCheckedChange = viewModel::setTouchControlsEnabled,
            )
            SettingsDivider()
            SwitchRow(
                title = stringResource(R.string.settings_show_fps),
                summary = stringResource(R.string.settings_show_fps_summary),
                checked = settings.showFps,
                onCheckedChange = viewModel::setShowFps,
            )
        }

        TextButton(
            onClick = onQuickSettings,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Icon(Icons.Filled.Settings, contentDescription = null)
            Spacer(Modifier.width(MaterialTheme.spacing.xs))
            Text(stringResource(R.string.game_settings))
        }
        Spacer(Modifier.height(MaterialTheme.spacing.xxl))
    }
}

@Composable
private fun PauseStat(value: String) {
    Text(
        text = value,
        style = MaterialTheme.typography.labelMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

private fun formatCount(value: Long): String = when {
    value >= 1_000_000_000 -> String.format(Locale.US, "%.1fB", value / 1_000_000_000.0)
    value >= 1_000_000 -> String.format(Locale.US, "%.1fM", value / 1_000_000.0)
    value >= 1_000 -> String.format(Locale.US, "%.1fk", value / 1_000.0)
    else -> value.toString()
}
