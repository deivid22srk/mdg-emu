@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.mdgemu.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ArrowBack
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.ExitToApp
import androidx.compose.material.icons.filled.Gamepad
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.Movie
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.RestartAlt
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material.icons.filled.SportsEsports
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonGroup
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.NavigationDrawerItem
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.mdgemu.AppViewModel
import com.mdgemu.GameEntry
import com.mdgemu.GameRuntimeState
import com.mdgemu.GameSession
import com.mdgemu.R
import com.mdgemu.data.AppSettings
import com.mdgemu.data.ControlMode
import com.mdgemu.data.CpuMode
import com.mdgemu.data.EffectiveSettings
import com.mdgemu.data.GameOverrides
import com.mdgemu.data.StickKeyMap
import com.mdgemu.ui.components.InfoPill
import com.mdgemu.ui.components.LabeledSlider
import com.mdgemu.ui.components.OptionPillRow
import com.mdgemu.ui.components.SectionCard
import com.mdgemu.ui.components.SettingsDivider
import com.mdgemu.ui.components.SwitchRow
import com.mdgemu.ui.components.ValueRow
import com.mdgemu.ui.theme.spacing

/** Páginas do drawer do jogo: lista de categorias + um nível por categoria. */
enum class GameDrawerPage {
    List,
    Performance,
    Controls,
    Video,
    Game,
    System,
    EditGamepad,
    EditKeyboard,
}

/**
 * Conteúdo do drawer do jogo ([ModalNavigationDrawer], aberto pela
 * [GameScreen]). Nível 1 é a lista de categorias; nível 2 é a tela da
 * categoria, com seta de voltar para a lista (ou para Controles, no caso
 * das telas de edição). O cabeçalho mostra nome do jogo, status e as
 * ações Retomar / Reiniciar / Sair — o que era a sheet de pausa.
 *
 * Abrir o drawer pausa o jogo; fechar não retoma sozinho — só Retomar
 * retoma (o mesmo comportamento da sheet antiga).
 */
@Composable
fun GameDrawerSheet(
    viewModel: AppViewModel,
    session: GameSession,
    state: GameRuntimeState,
    surfaceWidth: Int,
    surfaceHeight: Int,
    page: GameDrawerPage,
    onPageChange: (GameDrawerPage) -> Unit,
    onResume: () -> Unit,
    onExit: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    val game = viewModel.selectedGame
    val gameKey = game?.key
    val effective = remember(settings, gameKey) { settings.effectiveFor(gameKey) }
    val currentOverride = settings.gameOverrides[gameKey] ?: GameOverrides()

    ModalDrawerSheet(modifier = modifier) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(
                    start = MaterialTheme.spacing.xl,
                    end = MaterialTheme.spacing.xl,
                    top = MaterialTheme.spacing.xl,
                    bottom = MaterialTheme.spacing.sectionXl,
                ),
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.lg),
        ) {
            DrawerHeader(
                session = session,
                state = state,
                gameName = game?.name,
                surfaceWidth = surfaceWidth,
                surfaceHeight = surfaceHeight,
            )

            Button(
                onClick = onResume,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Icon(Icons.Filled.PlayArrow, contentDescription = null)
                Spacer(Modifier.padding(horizontal = MaterialTheme.spacing.xs))
                Text(stringResource(R.string.action_resume))
            }
            Row(horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md)) {
                FilledTonalButton(
                    onClick = { if (game != null) viewModel.prepareGame(game) },
                    enabled = game != null,
                    modifier = Modifier.weight(1f),
                ) {
                    Icon(Icons.Filled.RestartAlt, contentDescription = null)
                    Spacer(Modifier.padding(horizontal = MaterialTheme.spacing.xs))
                    Text(stringResource(R.string.drawer_restart_game))
                }
                OutlinedButton(
                    onClick = onExit,
                    modifier = Modifier.weight(1f),
                ) {
                    Icon(Icons.Filled.ExitToApp, contentDescription = null)
                    Spacer(Modifier.padding(horizontal = MaterialTheme.spacing.xs))
                    Text(stringResource(R.string.action_quit_game))
                }
            }

            if (page != GameDrawerPage.List) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    IconButton(
                        onClick = {
                            onPageChange(
                                if (page == GameDrawerPage.EditGamepad ||
                                    page == GameDrawerPage.EditKeyboard
                                ) {
                                    GameDrawerPage.Controls
                                } else {
                                    GameDrawerPage.List
                                },
                            )
                        },
                    ) {
                        Icon(Icons.Filled.ArrowBack, contentDescription = stringResource(R.string.action_back))
                    }
                    Text(
                        text = drawerPageTitle(page),
                        style = MaterialTheme.typography.titleLarge,
                    )
                }
            }

            when (page) {
                GameDrawerPage.List -> DrawerCategoryList(onPageChange)
                GameDrawerPage.Performance -> {
                    if (game != null) {
                        GamePerformanceOverrideCard(
                            currentOverride = currentOverride,
                            onSave = { viewModel.setGameOverride(game, it) },
                        )
                    }
                }
                GameDrawerPage.Controls -> ControlsDrawerPage(
                    settings = settings,
                    effective = effective,
                    game = game,
                    currentOverride = currentOverride,
                    viewModel = viewModel,
                    onPageChange = onPageChange,
                )
                GameDrawerPage.Video -> VideoDrawerPage(
                    settings = settings,
                    viewModel = viewModel,
                )
                GameDrawerPage.Game -> GameDrawerPageContent(
                    effective = effective,
                    game = game,
                    currentOverride = currentOverride,
                    viewModel = viewModel,
                )
                GameDrawerPage.System -> SystemDrawerPage(
                    settings = settings,
                    viewModel = viewModel,
                )
                GameDrawerPage.EditGamepad -> {
                    if (game != null) {
                        ControlEditorScreen(
                            mode = ControlMode.GAMEPAD,
                            keyboardLayout = effective.keyboardLayout,
                            gamepadLayout = effective.gamepadLayout,
                            perGame = currentOverride.gamepadLayout != null,
                            onPerGameChange = { enabled ->
                                viewModel.setGameGamepadLayout(
                                    game,
                                    if (enabled) effective.gamepadLayout else null,
                                )
                            },
                            onSaveKeyboardGlobal = viewModel::setKeyboardLayout,
                            onSaveKeyboardOverride = { layout ->
                                viewModel.setGameKeyboardLayout(game, layout)
                            },
                            onSaveGamepadGlobal = viewModel::setGamepadLayout,
                            onSaveGamepadOverride = { layout ->
                                viewModel.setGameGamepadLayout(game, layout)
                            },
                        )
                    }
                }
                GameDrawerPage.EditKeyboard -> {
                    if (game != null) {
                        ControlEditorScreen(
                            mode = ControlMode.KEYBOARD,
                            keyboardLayout = effective.keyboardLayout,
                            gamepadLayout = effective.gamepadLayout,
                            perGame = currentOverride.keyboardLayout != null,
                            onPerGameChange = { enabled ->
                                viewModel.setGameKeyboardLayout(
                                    game,
                                    if (enabled) effective.keyboardLayout else null,
                                )
                            },
                            onSaveKeyboardGlobal = viewModel::setKeyboardLayout,
                            onSaveKeyboardOverride = { layout ->
                                viewModel.setGameKeyboardLayout(game, layout)
                            },
                            onSaveGamepadGlobal = viewModel::setGamepadLayout,
                            onSaveGamepadOverride = { layout ->
                                viewModel.setGameGamepadLayout(game, layout)
                            },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun drawerPageTitle(page: GameDrawerPage): String = when (page) {
    GameDrawerPage.List -> ""
    GameDrawerPage.Performance -> stringResource(R.string.drawer_category_performance)
    GameDrawerPage.Controls -> stringResource(R.string.drawer_category_controls)
    GameDrawerPage.Video -> stringResource(R.string.drawer_category_video)
    GameDrawerPage.Game -> stringResource(R.string.drawer_category_game)
    GameDrawerPage.System -> stringResource(R.string.drawer_category_system)
    GameDrawerPage.EditGamepad -> stringResource(R.string.drawer_edit_gamepad)
    GameDrawerPage.EditKeyboard -> stringResource(R.string.drawer_edit_keyboard)
}

/**
 * Cabeçalho do drawer: nome do jogo, status (FPS/instruções/modo/
 * resolução) e a nota de que mudanças de CPU/resolução valem no próximo
 * início. Lê os stats aqui dentro para o tick de 500 ms recompor só o
 * cabeçalho, não o drawer inteiro (o mesmo padrão do StatsPill).
 */
@Composable
private fun DrawerHeader(
    session: GameSession,
    state: GameRuntimeState,
    gameName: String?,
    surfaceWidth: Int,
    surfaceHeight: Int,
) {
    val stats = session.stats
    Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = gameName ?: stringResource(R.string.app_name),
                style = MaterialTheme.typography.headlineSmall,
                modifier = Modifier.weight(1f),
            )
            InfoPill(
                text = if (stats.mode == CpuMode.JIT) {
                    stringResource(R.string.stats_mode_jit)
                } else {
                    stringResource(R.string.stats_mode_interp)
                },
                icon = Icons.Filled.Speed,
            )
        }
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
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Text(
            text = stringResource(R.string.overlay_fps_format, stats.fps) +
                " · ${surfaceWidth}x${surfaceHeight}",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        if (state is GameRuntimeState.Paused) {
            Text(
                text = stringResource(R.string.game_paused),
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.primary,
            )
        }
        Text(
            text = stringResource(R.string.settings_apply_restart_hint),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun DrawerCategoryList(onPageChange: (GameDrawerPage) -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm)) {
        NavigationDrawerItem(
            label = { Text(stringResource(R.string.drawer_category_performance)) },
            selected = false,
            icon = { Icon(Icons.Filled.Speed, contentDescription = null) },
            onClick = { onPageChange(GameDrawerPage.Performance) },
        )
        NavigationDrawerItem(
            label = { Text(stringResource(R.string.drawer_category_controls)) },
            selected = false,
            icon = { Icon(Icons.Filled.Gamepad, contentDescription = null) },
            onClick = { onPageChange(GameDrawerPage.Controls) },
        )
        NavigationDrawerItem(
            label = { Text(stringResource(R.string.drawer_category_video)) },
            selected = false,
            icon = { Icon(Icons.Filled.Movie, contentDescription = null) },
            onClick = { onPageChange(GameDrawerPage.Video) },
        )
        NavigationDrawerItem(
            label = { Text(stringResource(R.string.drawer_category_game)) },
            selected = false,
            icon = { Icon(Icons.Filled.SportsEsports, contentDescription = null) },
            onClick = { onPageChange(GameDrawerPage.Game) },
        )
        NavigationDrawerItem(
            label = { Text(stringResource(R.string.drawer_category_system)) },
            selected = false,
            icon = { Icon(Icons.Filled.Build, contentDescription = null) },
            onClick = { onPageChange(GameDrawerPage.System) },
        )
    }
}

/**
 * Controles: troca de modo (Global/Gamepad/Teclado) + seções do modo
 * efetivo. A troca vale ao vivo: o overlay recompõe a partir da
 * configuração efetiva, sem reiniciar o jogo. O mapeamento do analógico
 * e os layouts editados seguem o mesmo padrão de override por jogo dos
 * outros settings (`null` = herdar o global).
 */
@Composable
private fun ControlsDrawerPage(
    settings: AppSettings,
    effective: EffectiveSettings,
    game: GameEntry?,
    currentOverride: GameOverrides,
    viewModel: AppViewModel,
    onPageChange: (GameDrawerPage) -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl)) {
        SectionCard(title = stringResource(R.string.drawer_control_mode)) {
            Column(Modifier.padding(MaterialTheme.spacing.xl)) {
                val globalLabel = stringResource(R.string.game_settings_global)
                val gamepadLabel = stringResource(R.string.drawer_control_gamepad)
                val keyboardLabel = stringResource(R.string.drawer_control_keyboard)
                ButtonGroup(
                    overflowIndicator = { ButtonGroupDefaults.OverflowIndicator(it) },
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    toggleableItem(
                        checked = currentOverride.controlMode == null,
                        label = globalLabel,
                        onCheckedChange = {
                            if (it && game != null) viewModel.setGameControlMode(game, null)
                        },
                        weight = 1f,
                    )
                    toggleableItem(
                        checked = currentOverride.controlMode == ControlMode.GAMEPAD,
                        label = gamepadLabel,
                        onCheckedChange = {
                            if (it && game != null) {
                                viewModel.setGameControlMode(game, ControlMode.GAMEPAD)
                            }
                        },
                        icon = {
                            Icon(Icons.Filled.Gamepad, contentDescription = null)
                        },
                        weight = 1f,
                    )
                    toggleableItem(
                        checked = currentOverride.controlMode == ControlMode.KEYBOARD,
                        label = keyboardLabel,
                        onCheckedChange = {
                            if (it && game != null) {
                                viewModel.setGameControlMode(game, ControlMode.KEYBOARD)
                            }
                        },
                        icon = {
                            Icon(Icons.Filled.Keyboard, contentDescription = null)
                        },
                        weight = 1f,
                    )
                }
                Spacer(Modifier.height(MaterialTheme.spacing.sm))
                Text(
                    text = stringResource(R.string.drawer_control_mode_summary),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }

        if (effective.controlMode == ControlMode.GAMEPAD) {
            GamepadControlsSections(
                settings = settings,
                game = game,
                currentOverride = currentOverride,
                viewModel = viewModel,
                onPageChange = onPageChange,
            )
        } else {
            KeyboardControlsSections(
                settings = settings,
                game = game,
                currentOverride = currentOverride,
                viewModel = viewModel,
                onPageChange = onPageChange,
            )
        }
    }
}

@Composable
private fun GamepadControlsSections(
    settings: AppSettings,
    game: GameEntry?,
    currentOverride: GameOverrides,
    viewModel: AppViewModel,
    onPageChange: (GameDrawerPage) -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl)) {
        SectionCard(title = stringResource(R.string.settings_controls)) {
            SwitchRow(
                title = stringResource(R.string.settings_controls_enabled),
                summary = stringResource(R.string.settings_controls_enabled_summary),
                checked = settings.touchControlsEnabled,
                onCheckedChange = viewModel::setTouchControlsEnabled,
            )
            SettingsDivider()
            var opacity by remember(settings.touchOpacity) {
                mutableFloatStateOf(settings.touchOpacity)
            }
            LabeledSlider(
                label = stringResource(R.string.settings_touch_opacity),
                valueLabel = "${(opacity * 100).toInt()}%",
            ) {
                Slider(
                    value = opacity,
                    onValueChange = { opacity = it },
                    onValueChangeFinished = { viewModel.setTouchOpacity(opacity) },
                    valueRange = 0.15f..1f,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            SettingsDivider()
            SwitchRow(
                title = stringResource(R.string.settings_left_handed),
                summary = stringResource(R.string.settings_left_handed_summary),
                checked = settings.leftHanded,
                onCheckedChange = viewModel::setLeftHanded,
            )
            SettingsDivider()
            SwitchRow(
                title = stringResource(R.string.settings_haptics),
                summary = stringResource(R.string.settings_haptics_summary),
                checked = settings.haptics,
                onCheckedChange = viewModel::setHaptics,
            )
            SettingsDivider()
            SwitchRow(
                title = stringResource(R.string.settings_analog_sticks),
                summary = stringResource(R.string.settings_analog_sticks_summary),
                checked = settings.analogSticksEnabled,
                onCheckedChange = viewModel::setAnalogSticksEnabled,
            )
        }

        if (game != null) {
            var touchScale by remember(settings.touchScale, currentOverride.touchScale) {
                mutableFloatStateOf(currentOverride.touchScale ?: settings.touchScale)
            }
            GameTouchOverrideCard(
                settings = settings,
                currentOverride = currentOverride,
                touchScale = touchScale,
                onTouchScaleChange = { touchScale = it },
                onSave = { viewModel.setGameOverride(game, it) },
            )
        }

        SectionCard(title = stringResource(R.string.drawer_stick_keys)) {
            Column(Modifier.padding(MaterialTheme.spacing.xl)) {
                Text(
                    text = stringResource(R.string.drawer_stick_keys_summary),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(MaterialTheme.spacing.md))
                val stickOptions = listOf(
                    stringResource(R.string.game_settings_global),
                    stringResource(R.string.drawer_stick_off),
                    stringResource(R.string.drawer_stick_wasd),
                    stringResource(R.string.drawer_stick_arrows),
                )
                val stickValues = listOf<StickKeyMap?>(
                    null, StickKeyMap.OFF, StickKeyMap.WASD, StickKeyMap.ARROWS,
                )
                OptionPillRow(
                    options = stickOptions,
                    selectedIndex = stickValues.indexOf(currentOverride.leftStickKeys)
                        .coerceAtLeast(0),
                    onSelected = { index ->
                        if (game != null) {
                            viewModel.setGameLeftStickKeys(game, stickValues[index])
                        }
                    },
                )
            }
        }

        SectionCard(title = stringResource(R.string.settings_gamepad)) {
            val gamepads = remember { connectedGamepads() }
            if (gamepads.isEmpty()) {
                Row(
                    modifier = Modifier.padding(MaterialTheme.spacing.xl),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Filled.Gamepad, contentDescription = null)
                    Spacer(Modifier.padding(horizontal = MaterialTheme.spacing.sm))
                    Text(
                        text = stringResource(R.string.controls_gamepad_none),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            } else {
                gamepads.forEach { name ->
                    Row(
                        modifier = Modifier.padding(
                            horizontal = MaterialTheme.spacing.xl,
                            vertical = MaterialTheme.spacing.md,
                        ),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Filled.Gamepad, contentDescription = null)
                        Spacer(Modifier.padding(horizontal = MaterialTheme.spacing.sm))
                        Text(
                            text = stringResource(R.string.controls_gamepad_connected, name),
                            style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                }
            }
            SettingsDivider()
            ValueRow(
                title = stringResource(R.string.drawer_edit_gamepad),
                value = "",
                trailingIcon = Icons.Filled.ChevronRight,
                onClick = { onPageChange(GameDrawerPage.EditGamepad) },
            )
        }

        Surface(
            shape = MaterialTheme.shapes.large,
            color = MaterialTheme.colorScheme.secondaryContainer,
            contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
        ) {
            Row(Modifier.padding(MaterialTheme.spacing.lg), verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Filled.Info, contentDescription = null)
                Spacer(Modifier.padding(horizontal = MaterialTheme.spacing.sm))
                Text(
                    text = stringResource(R.string.controls_input_limitation),
                    style = MaterialTheme.typography.bodySmall,
                )
            }
        }
    }
}

@Composable
private fun KeyboardControlsSections(
    settings: AppSettings,
    game: GameEntry?,
    currentOverride: GameOverrides,
    viewModel: AppViewModel,
    onPageChange: (GameDrawerPage) -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl)) {
        SectionCard(title = stringResource(R.string.settings_controls)) {
            SwitchRow(
                title = stringResource(R.string.settings_controls_enabled),
                summary = stringResource(R.string.settings_controls_enabled_summary),
                checked = settings.touchControlsEnabled,
                onCheckedChange = viewModel::setTouchControlsEnabled,
            )
            SettingsDivider()
            var opacity by remember(settings.touchOpacity) {
                mutableFloatStateOf(settings.touchOpacity)
            }
            LabeledSlider(
                label = stringResource(R.string.settings_touch_opacity),
                valueLabel = "${(opacity * 100).toInt()}%",
            ) {
                Slider(
                    value = opacity,
                    onValueChange = { opacity = it },
                    onValueChangeFinished = { viewModel.setTouchOpacity(opacity) },
                    valueRange = 0.15f..1f,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }

        if (game != null) {
            var touchScale by remember(settings.touchScale, currentOverride.touchScale) {
                mutableFloatStateOf(currentOverride.touchScale ?: settings.touchScale)
            }
            GameTouchOverrideCard(
                settings = settings,
                currentOverride = currentOverride,
                touchScale = touchScale,
                onTouchScaleChange = { touchScale = it },
                onSave = { viewModel.setGameOverride(game, it) },
            )
        }

        SectionCard(title = stringResource(R.string.drawer_control_keyboard)) {
            Column(Modifier.padding(MaterialTheme.spacing.xl)) {
                Text(
                    text = stringResource(R.string.drawer_keyboard_note),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            SettingsDivider()
            ValueRow(
                title = stringResource(R.string.drawer_edit_keyboard),
                value = "",
                trailingIcon = Icons.Filled.ChevronRight,
                onClick = { onPageChange(GameDrawerPage.EditKeyboard) },
            )
        }
    }
}

/** Vídeo: só o mostrar FPS — a resolução fica em Desempenho. */
@Composable
private fun VideoDrawerPage(
    settings: AppSettings,
    viewModel: AppViewModel,
) {
    Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl)) {
        SectionCard(title = stringResource(R.string.drawer_category_video)) {
            SwitchRow(
                title = stringResource(R.string.settings_show_fps),
                summary = stringResource(R.string.settings_show_fps_summary),
                checked = settings.showFps,
                onCheckedChange = viewModel::setShowFps,
            )
            SettingsDivider()
            Text(
                text = stringResource(R.string.drawer_video_resolution_note),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(MaterialTheme.spacing.xl),
            )
        }
    }
}

/** Jogo: executável, argumentos de linha de comando, resumo efetivo e redefinir. */
@Composable
private fun GameDrawerPageContent(
    effective: EffectiveSettings,
    game: GameEntry?,
    currentOverride: GameOverrides,
    viewModel: AppViewModel,
) {
    var argsText by remember(game?.key, currentOverride.cmdlineArgs) {
        mutableStateOf(currentOverride.cmdlineArgs ?: "")
    }
    Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl)) {
        if (game != null && game.allExecutables.size > 1) {
            GameExecutableCard(game, viewModel)
        }
        if (game != null) {
            GameCmdlineCard(
                argsText = argsText,
                onArgsChange = { argsText = it },
                onSaveArgs = {
                    viewModel.setGameOverride(
                        game,
                        currentOverride.copy(
                            cmdlineArgs = argsText.takeIf { it.isNotBlank() },
                        ),
                    )
                },
            )
        }
        Column {
            Text(
                text = stringResource(
                    R.string.game_settings_effective,
                    cpuLabel(effective.cpuMode),
                    fpsLabel(effective.fpsLimit),
                    resolutionLabel(effective.resolution),
                ),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(MaterialTheme.spacing.lg))
            if (game != null) {
                TextButton(
                    onClick = { viewModel.clearGameOverride(game) },
                ) {
                    Icon(Icons.Filled.RestartAlt, contentDescription = null)
                    Spacer(Modifier.padding(horizontal = MaterialTheme.spacing.xs))
                    Text(stringResource(R.string.game_settings_reset))
                }
            }
        }
    }
}

/** Sistema: driver Vulkan personalizado + diagnóstico nativo. */
@Composable
private fun SystemDrawerPage(
    settings: AppSettings,
    viewModel: AppViewModel,
) {
    val context = LocalContext.current
    var diagnostic by remember { mutableStateOf<String?>(null) }
    Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl)) {
        DriverSection(settings, viewModel)
        SectionCard {
            ValueRow(
                title = stringResource(R.string.settings_diagnostic),
                value = stringResource(R.string.action_test),
                summary = stringResource(R.string.settings_diagnostic_summary),
                leadingContent = { Icon(Icons.Filled.Build, contentDescription = null) },
                onClick = { diagnostic = runNativeDiagnostic(context, settings) },
            )
        }
    }
    diagnostic?.let { report ->
        AlertDialog(
            onDismissRequest = { diagnostic = null },
            title = { Text(stringResource(R.string.settings_diagnostic_title)) },
            text = { Text(report) },
            confirmButton = {
                TextButton(onClick = { diagnostic = null }) {
                    Text(stringResource(R.string.action_close))
                }
            },
        )
    }
}
