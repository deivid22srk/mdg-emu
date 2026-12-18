@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.mdgemu.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.ExitToApp
import androidx.compose.material.icons.filled.Gamepad
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.Movie
import androidx.compose.material.icons.filled.Mouse
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.RestartAlt
import androidx.compose.material.icons.filled.Save
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material.icons.filled.SportsEsports
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.mdgemu.AppViewModel
import com.mdgemu.GameEntry
import com.mdgemu.GameRuntimeState
import com.mdgemu.GameSession
import com.mdgemu.R
import com.mdgemu.SAVE_SLOT_COUNT
import com.mdgemu.data.AppSettings
import com.mdgemu.data.ControlMode
import com.mdgemu.data.CpuMode
import com.mdgemu.data.EffectiveSettings
import com.mdgemu.data.GameOverrides
import com.mdgemu.data.StickKeyMap
import com.mdgemu.ui.components.InfoPill
import com.mdgemu.ui.components.LabeledSlider
import com.mdgemu.ui.components.OptionPillRow
import com.mdgemu.ui.components.SaveSlotCard
import com.mdgemu.ui.components.SectionCard
import com.mdgemu.ui.components.SettingsDivider
import com.mdgemu.ui.components.SwitchRow
import com.mdgemu.ui.components.ValueRow
import com.mdgemu.ui.theme.spacing

/** Páginas do drawer do jogo: lista de categorias + um nível por categoria. */
enum class GameDrawerPage {
    List,
    SaveStates,
    Performance,
    Controls,
    Video,
    Game,
    System,
}

/**
 * Para onde o voltar vai com o drawer aberto: `null` = fechar o drawer
 * (nível 1); qualquer outra página volta para a lista. Função pura para
 * o teste de unidade fixar a ordem. O editor embutido morreu (frente 2):
 * não há mais páginas de edição aqui — os perfis vivem na rota
 * `controlProfiles`, fora do jogo.
 */
internal fun drawerBackTarget(page: GameDrawerPage): GameDrawerPage? = when (page) {
    GameDrawerPage.List -> null
    else -> GameDrawerPage.List
}

/**
 * Conteúdo do drawer do jogo ([ModalNavigationDrawer], aberto pela
 * [GameScreen]). Nível 1 é a lista de categorias; nível 2 é a tela da
 * categoria, com seta de voltar para a lista. O cabeçalho mostra nome do
 * jogo, status e as ações Retomar / Reiniciar / Sair — o que era a sheet
 * de pausa.
 *
 * Abrir o drawer pausa o jogo; fechar não retoma sozinho — só Retomar
 * retoma (o mesmo comportamento da sheet antiga). O editor de controles
 * embutido morreu: a categoria Controles tem um item "Perfis de
 * controles" que sai do jogo e abre a lista de perfis ([onOpenControlProfiles]);
 * o editor volta como tela cheia na frente 3.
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
    onRestart: () -> Unit,
    onExit: () -> Unit,
    modifier: Modifier = Modifier,
    // Abrir a lista de perfis (sai do jogo — ver App.kt).
    onOpenControlProfiles: () -> Unit = {},
    // Foco inicial do drawer (Retomar), pedido pelo GameScreen quando o
    // drawer abre — sem ele, o D-pad do gamepad não opera o drawer até
    // um primeiro toque na tela.
    resumeFocusRequester: FocusRequester? = null,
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
                modifier = Modifier.fillMaxWidth().heightIn(min = MaterialTheme.spacing.touchTarget).then(
                    if (resumeFocusRequester != null) {
                        Modifier.focusRequester(resumeFocusRequester)
                    } else {
                        Modifier
                    },
                ),
            ) {
                Icon(Icons.Filled.PlayArrow, contentDescription = null)
                Spacer(Modifier.padding(horizontal = MaterialTheme.spacing.xs))
                Text(stringResource(R.string.action_resume))
            }
            Row(horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md)) {
                FilledTonalButton(
                    // Reiniciar fecha o drawer e recomeça o jogo: antes, o
                    // drawer ficava aberto sobre o jogo já rodando e só o
                    // Retomar o fechava. Sem jogo, ou fora de rodando/
                    // pausado (ex.: preparando), não há o que reiniciar.
                    onClick = onRestart,
                    enabled = game != null &&
                        (state is GameRuntimeState.Running || state is GameRuntimeState.Paused),
                    // V2-02 do crítico (rodada 6): alvo de toque mínimo de
                    // 48dp (token spacing.touchTarget) nos botões do painel.
                    modifier = Modifier.weight(1f).heightIn(min = MaterialTheme.spacing.touchTarget),
                ) {
                    // Sem ícone: em botão de meia largura, ícone + rótulo
                    // elipsava ("Reini…" na gravação do dono — achado V-05
                    // do crítico, rodada 5). O rótulo é autoexplicativo.
                    Text(
                        text = stringResource(R.string.drawer_restart_game),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        softWrap = false,
                    )
                }
                OutlinedButton(
                    onClick = onExit,
                    modifier = Modifier.weight(1f).heightIn(min = MaterialTheme.spacing.touchTarget),
                ) {
                    Text(
                        text = stringResource(R.string.action_quit_game),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        softWrap = false,
                    )
                }
            }

            // Entrada para a página de save states (estilo PPSSPP): 5
            // slots com miniatura, data/hora e ações Salvar/Carregar. Antes
            // eram dois botões soltos de slot único, com o texto preso em
            // "Carregando estado…" até tocar em Retomar.
            val usedSlots = session.saveSlots.count { it.exists }
            FilledTonalButton(
                onClick = { onPageChange(GameDrawerPage.SaveStates) },
                enabled = game != null,
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = MaterialTheme.spacing.touchTarget),
            ) {
                Icon(Icons.Filled.Save, contentDescription = null)
                Spacer(Modifier.padding(horizontal = MaterialTheme.spacing.xs))
                Text(
                    text = stringResource(R.string.drawer_category_save_states),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    text = stringResource(R.string.saves_usage, usedSlots, SAVE_SLOT_COUNT),
                    style = MaterialTheme.typography.labelMedium,
                    maxLines = 1,
                )
            }

            if (page != GameDrawerPage.List) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    IconButton(
                        onClick = { onPageChange(GameDrawerPage.List) },
                    ) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = stringResource(R.string.action_back))
                    }
                    Text(
                        text = drawerPageTitle(page),
                        style = MaterialTheme.typography.titleLarge,
                    )
                }
            }

            when (page) {
                GameDrawerPage.List -> DrawerCategoryList(onPageChange)
                GameDrawerPage.SaveStates -> SaveStatesDrawerPage(
                    session = session,
                    state = state,
                )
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
                    onOpenControlProfiles = onOpenControlProfiles,
                )
                GameDrawerPage.Video -> VideoDrawerPage(
                    settings = settings,
                    viewModel = viewModel,
                )
                GameDrawerPage.Game -> GameCategoryPage(
                    effective = effective,
                    game = game,
                    currentOverride = currentOverride,
                    viewModel = viewModel,
                )
                GameDrawerPage.System -> SystemDrawerPage(
                    settings = settings,
                    viewModel = viewModel,
                )
            }
        }
    }
}

@Composable
private fun drawerPageTitle(page: GameDrawerPage): String = when (page) {
    GameDrawerPage.List -> ""
    GameDrawerPage.SaveStates -> stringResource(R.string.drawer_category_save_states)
    GameDrawerPage.Performance -> stringResource(R.string.drawer_category_performance)
    GameDrawerPage.Controls -> stringResource(R.string.drawer_category_controls)
    GameDrawerPage.Video -> stringResource(R.string.drawer_category_video)
    GameDrawerPage.Game -> stringResource(R.string.drawer_category_game)
    GameDrawerPage.System -> stringResource(R.string.drawer_category_system)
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
            text = stringResource(
                R.string.overlay_fps_resolution_format,
                stats.fps,
                surfaceWidth,
                surfaceHeight,
            ),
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

/**
 * Página "Estados salvos" do drawer: lista os [SAVE_SLOT_COUNT] slots do
 * jogo ativo no estilo PPSSPP — miniatura do instante salvo, número do
 * slot, data/hora, tamanho e botões Salvar estado / Carregar estado por
 * slot. Enquanto um pedido roda, o card do slot mostra spinner + texto e
 * os demais ficam desabilitados; ao terminar, o resultado aparece no card.
 * Um load bem-sucedido fecha o drawer e retoma o jogo sozinho (GameScreen
 * observa `session.loadCompletedToken`).
 */
@Composable
private fun SaveStatesDrawerPage(
    session: GameSession,
    state: GameRuntimeState,
) {
    val slots = session.saveSlots
    val busySlot = session.saveBusySlot
    val canOperate = state is GameRuntimeState.Running ||
        state is GameRuntimeState.Paused
    var deleteSlot by remember { mutableStateOf<Int?>(null) }
    LaunchedEffect(Unit) { session.refreshSaveSlots() }
    Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md)) {
        Text(
            text = stringResource(R.string.saves_drawer_hint),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        slots.forEach { slot ->
            val isBusy = busySlot == slot.slot
            SaveSlotCard(
                slot = slot,
                enabled = canOperate && busySlot == null,
                busyLabel = if (isBusy) {
                    stringResource(
                        if (session.saveBusyIsLoad) {
                            R.string.drawer_load_pending
                        } else {
                            R.string.drawer_save_pending
                        },
                    )
                } else {
                    null
                },
                feedback = if (session.saveFeedbackSlot == slot.slot) {
                    session.saveFeedback
                } else {
                    null
                },
                feedbackError = session.saveFeedbackError,
                onSave = { session.saveState(slot.slot) },
                onLoad = { session.loadState(slot.slot) },
                onDelete = { deleteSlot = slot.slot },
            )
        }
    }
    deleteSlot?.let { slot ->
        AlertDialog(
            onDismissRequest = { deleteSlot = null },
            title = { Text(stringResource(R.string.saves_delete_title, slot)) },
            text = { Text(stringResource(R.string.saves_delete_body)) },
            confirmButton = {
                TextButton(
                    onClick = {
                        session.deleteSlot(slot)
                        deleteSlot = null
                    },
                ) {
                    Text(stringResource(R.string.action_delete))
                }
            },
            dismissButton = {
                TextButton(onClick = { deleteSlot = null }) {
                    Text(stringResource(R.string.action_cancel))
                }
            },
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
 * segue o mesmo padrão de override por jogo dos outros settings
 * (`null` = herdar o global). O layout do overlay não se edita mais
 * aqui: o item "Perfis de controles" abre a lista de perfis, fora do
 * jogo ([onOpenControlProfiles]).
 */
@Composable
private fun ControlsDrawerPage(
    settings: AppSettings,
    effective: EffectiveSettings,
    game: GameEntry?,
    currentOverride: GameOverrides,
    viewModel: AppViewModel,
    onOpenControlProfiles: () -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl)) {
        SectionCard(title = stringResource(R.string.drawer_control_mode)) {
            Column(Modifier.padding(MaterialTheme.spacing.xl)) {
                val globalLabel = stringResource(R.string.game_settings_global)
                val gamepadLabel = stringResource(R.string.drawer_control_gamepad)
                val keyboardLabel = stringResource(R.string.drawer_control_keyboard)
                val keyboardPadLabel = stringResource(R.string.drawer_control_keyboard_as_gamepad)
                val mouseLabel = stringResource(R.string.drawer_control_touch_mouse)
                // Pílulas que quebram em linhas: o ButtonGroup com peso
                // igual espremia "Gamepad"/"Teclado" com ícone em 1/3 da
                // largura do drawer; aqui nada trunca nem some.
                val modeOptions =
                    listOf(globalLabel, gamepadLabel, keyboardLabel, keyboardPadLabel, mouseLabel)
                val modeValues = listOf<ControlMode?>(
                    null, ControlMode.GAMEPAD, ControlMode.KEYBOARD,
                    ControlMode.KEYBOARD_AS_GAMEPAD, ControlMode.TOUCH_MOUSE,
                )
                OptionPillRow(
                    options = modeOptions,
                    selectedIndex = modeValues.indexOf(currentOverride.controlMode)
                        .coerceAtLeast(0),
                    onSelected = { index ->
                        if (game != null) {
                            viewModel.setGameControlMode(game, modeValues[index])
                        }
                    },
                    icons = listOf(
                        null, Icons.Filled.Gamepad, Icons.Filled.Keyboard,
                        Icons.Filled.Keyboard, Icons.Filled.Mouse,
                    ),
                )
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
                onOpenControlProfiles = onOpenControlProfiles,
            )
        } else if (effective.controlMode == ControlMode.KEYBOARD_AS_GAMEPAD) {
            KeyboardAsGamepadControlsSections(
                settings = settings,
                game = game,
                currentOverride = currentOverride,
                viewModel = viewModel,
            )
        } else if (effective.controlMode == ControlMode.TOUCH_MOUSE) {
            TouchMouseControlsSections(
                viewModel = viewModel,
                settings = settings,
            )
        } else {
            KeyboardControlsSections(
                settings = settings,
                game = game,
                currentOverride = currentOverride,
                viewModel = viewModel,
                onOpenControlProfiles = onOpenControlProfiles,
            )
        }
    }
}

/**
 * Cabeça comum do card "Controles" das seções de gamepad e teclado:
 * ligar/desligar + opacidade. O resto do card é específico do modo
 * (canhoto/vibração/analógicos só existem no gamepad) e fica em cada
 * seção — antes, este trecho vivia copiado nas duas. É uma extensão de
 * [ColumnScope] porque o conteúdo do [SectionCard] é um `ColumnScope`.
 */
@Composable
private fun ColumnScope.TouchEnabledAndOpacity(
    settings: AppSettings,
    viewModel: AppViewModel,
) {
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

/**
 * Card de override do tamanho do touch, igual nas seções de gamepad e
 * teclado (antes, o `remember` + a chamada viviam copiados nas duas).
 * Sem jogo não há override — não renderiza nada.
 */
@Composable
private fun GameTouchOverrideSection(
    settings: AppSettings,
    currentOverride: GameOverrides,
    game: GameEntry?,
    viewModel: AppViewModel,
) {
    if (game == null) return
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

@Composable
private fun GamepadControlsSections(
    settings: AppSettings,
    game: GameEntry?,
    currentOverride: GameOverrides,
    viewModel: AppViewModel,
    onOpenControlProfiles: () -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl)) {
        SectionCard(title = stringResource(R.string.settings_controls)) {
            TouchEnabledAndOpacity(settings, viewModel)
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

        GameTouchOverrideSection(
            settings = settings,
            currentOverride = currentOverride,
            game = game,
            viewModel = viewModel,
        )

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
            // Lista ao vivo (fluxo do ViewModel): conectar/desconectar um
            // controle atualiza aqui sem reabrir o drawer. Antes era um
            // `remember { connectedGamepads() }` — foto do momento em que
            // a página abriu.
            val gamepads by viewModel.connectedGamepadNames.collectAsStateWithLifecycle()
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
                title = stringResource(R.string.profiles_title),
                value = "",
                trailingIcon = Icons.Filled.ChevronRight,
                onClick = onOpenControlProfiles,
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
    onOpenControlProfiles: () -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl)) {
        SectionCard(title = stringResource(R.string.settings_controls)) {
            TouchEnabledAndOpacity(settings, viewModel)
        }

        GameTouchOverrideSection(
            settings = settings,
            currentOverride = currentOverride,
            game = game,
            viewModel = viewModel,
        )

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
                title = stringResource(R.string.profiles_title),
                value = "",
                trailingIcon = Icons.Filled.ChevronRight,
                onClick = onOpenControlProfiles,
            )
        }
    }
}

/**
 * Seções do perfil teclado-como-gamepad: liga/opacidade + tamanho do touch
 * (iguais aos dos outros modos) e o keymap fixo — este perfil não tem
 * editor de layout (ainda); o mapa é [KEYBOARD_AS_GAMEPAD_KEYS].
 */
@Composable
private fun KeyboardAsGamepadControlsSections(
    settings: AppSettings,
    game: GameEntry?,
    currentOverride: GameOverrides,
    viewModel: AppViewModel,
) {
    Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl)) {
        SectionCard(title = stringResource(R.string.settings_controls)) {
            TouchEnabledAndOpacity(settings, viewModel)
        }

        GameTouchOverrideSection(
            settings = settings,
            currentOverride = currentOverride,
            game = game,
            viewModel = viewModel,
        )

        SectionCard(title = stringResource(R.string.drawer_control_keyboard_as_gamepad)) {
            Column(Modifier.padding(MaterialTheme.spacing.xl)) {
                Text(
                    text = stringResource(R.string.drawer_keyboard_as_gamepad_note),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

/** Seções de controles do modo mouse por toque (drawer do jogo). */
@Composable
private fun TouchMouseControlsSections(
    settings: AppSettings,
    viewModel: AppViewModel,
) {
    Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl)) {
        SectionCard(title = stringResource(R.string.settings_controls)) {
            TouchEnabledAndOpacity(settings, viewModel)
        }
        SectionCard(title = stringResource(R.string.drawer_control_touch_mouse)) {
            Column(Modifier.padding(MaterialTheme.spacing.xl)) {
                Text(
                    text = stringResource(R.string.touch_mouse_drawer_note),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                SettingsDivider()
                TouchMouseRows(settings, viewModel)
            }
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
private fun GameCategoryPage(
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
