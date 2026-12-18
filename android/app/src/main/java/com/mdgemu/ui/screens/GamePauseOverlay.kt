@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.mdgemu.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.ExitToApp
import androidx.compose.material.icons.filled.Gamepad
import androidx.compose.material.icons.filled.Movie
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.RestartAlt
import androidx.compose.material.icons.filled.Save
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material.icons.filled.SportsEsports
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import com.mdgemu.AppViewModel
import com.mdgemu.GameRuntimeState
import com.mdgemu.GameSession
import com.mdgemu.R
import com.mdgemu.SAVE_SLOT_COUNT
import com.mdgemu.SaveSlotInfo
import com.mdgemu.ui.components.SavePreviewImage
import com.mdgemu.ui.theme.PaperDark
import com.mdgemu.ui.theme.PaperLight
import com.mdgemu.ui.theme.spacing
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * Tela de pausa no estilo PPSSPP: preenche a tela inteira por cima do jogo
 * (que fica visível atrás com opacidade moderada), num papel quente com
 * textura de fibras/grãos, sombra nas bordas e layout organizado.
 *
 * Home: à esquerda os 5 save states (miniatura, data, Salvar/Carregar) e à
 * direita o menu curto (Continuar/Configurações do jogo/Reiniciar/Sair).
 * Configurações: painel de duas colunas — categorias à esquerda, opções da
 * categoria selecionada à direita — sem poluir a pausa.
 */
@Composable
fun GamePauseOverlay(
    viewModel: AppViewModel,
    session: GameSession,
    state: GameRuntimeState,
    settingsPage: GameDrawerPage?,
    onPageChange: (GameDrawerPage?) -> Unit,
    onResume: () -> Unit,
    onRestart: () -> Unit,
    onExit: () -> Unit,
    onOpenControlProfiles: () -> Unit,
    resumeFocusRequester: FocusRequester?,
    modifier: Modifier = Modifier,
) {
    val dark = MaterialTheme.colorScheme.surface.luminance() < 0.5f
    val blocker = remember { MutableInteractionSource() }
    Box(
        modifier = modifier
            .fillMaxSize()
            .paperBackdrop(dark)
            .clickable(
                interactionSource = blocker,
                indication = null,
                onClick = {},
            ),
    ) {
        BoxWithConstraints(
            modifier = Modifier
                .fillMaxSize()
                .windowInsetsPadding(WindowInsets.displayCutout)
                .padding(
                    horizontal = MaterialTheme.spacing.xl,
                    vertical = MaterialTheme.spacing.lg,
                ),
        ) {
            val wide = maxWidth > maxHeight
            val page = settingsPage
            if (page != null) {
                PauseSettingsTwoPane(
                    viewModel = viewModel,
                    page = page,
                    onPageChange = onPageChange,
                    onOpenControlProfiles = onOpenControlProfiles,
                )
            } else if (wide) {
                Row(
                    modifier = Modifier.fillMaxSize(),
                    horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.lg),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    PauseSaveStatesPanel(
                        session = session,
                        state = state,
                        fillHeight = true,
                        modifier = Modifier
                            .weight(1.35f)
                            .fillMaxHeight(),
                    )
                    VerticalDivider(
                        modifier = Modifier
                            .fillMaxHeight()
                            .padding(vertical = MaterialTheme.spacing.sm),
                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f),
                    )
                    PauseMenuPanel(
                        gameName = viewModel.selectedGame?.name,
                        state = state,
                        onResume = onResume,
                        onOpenSettings = { onPageChange(GameDrawerPage.Performance) },
                        onRestart = onRestart,
                        onExit = onExit,
                        resumeFocusRequester = resumeFocusRequester,
                        modifier = Modifier
                            .weight(0.85f)
                            .fillMaxHeight(),
                    )
                }
            } else {
                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.lg),
                ) {
                    PauseMenuPanel(
                        gameName = viewModel.selectedGame?.name,
                        state = state,
                        onResume = onResume,
                        onOpenSettings = { onPageChange(GameDrawerPage.Performance) },
                        onRestart = onRestart,
                        onExit = onExit,
                        resumeFocusRequester = resumeFocusRequester,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    PauseSaveStatesPanel(
                        session = session,
                        state = state,
                        fillHeight = false,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
        }
    }
}

/**
 * Papel de tela cheia: cor quente de papel com opacidade moderada (o jogo
 * aparece atrás), gradiente de luz, fibras, grãos e vinheta nas bordas.
 */
@Composable
private fun Modifier.paperBackdrop(dark: Boolean): Modifier {
    val paper = if (dark) PaperDark else PaperLight
    val grain = if (dark) Color.White else Color.Black
    val fiber = if (dark) Color.White else Color.Black
    return drawBehind {
        val w = size.width
        val h = size.height
        // Papel semitransparente (deixa o jogo visível atrás).
        drawRect(color = paper.copy(alpha = 0.84f))
        // Luz suave de cima para baixo (papel envelhecido).
        drawRect(
            brush = Brush.verticalGradient(
                listOf(
                    Color.White.copy(alpha = if (dark) 0.05f else 0.20f),
                    Color.Transparent,
                    Color.Black.copy(alpha = if (dark) 0.10f else 0.06f),
                ),
            ),
        )
        // Fibras longas (horizontais e algumas diagonais).
        for (i in 0 until 90) {
            val y = (((i * 37 + 13) % 101) / 101f) * h
            val x0 = (((i * 53 + 7) % 97) / 97f) * w
            val len = (0.08f + ((i * 29 + 3) % 23) / 110f) * w
            val dy = if (i % 7 == 0) (((i * 11) % 13) - 6) / 240f * h else 0f
            drawLine(
                color = fiber.copy(alpha = if (dark) 0.07f else 0.10f),
                start = Offset(x0, y),
                end = Offset((x0 + len).coerceAtMost(w), y + dy),
                strokeWidth = if (i % 5 == 0) 1.6f else 1f,
            )
        }
        // Grãos de papel.
        for (i in 0 until 220) {
            val x = (((i * 73 + 11) % 103) / 103f) * w
            val y = (((i * 41 + 5) % 97) / 97f) * h
            drawCircle(
                color = grain.copy(alpha = if (dark) 0.07f else 0.09f),
                radius = (0.6f + ((i * 17) % 5) / 5f) * density,
                center = Offset(x, y),
            )
        }
        // Vinheta discreta nas bordas (profundidade de folha).
        drawRect(
            brush = Brush.radialGradient(
                colors = listOf(
                    Color.Transparent,
                    Color.Black.copy(alpha = if (dark) 0.30f else 0.10f),
                ),
                center = Offset(w / 2f, h / 2f),
                radius = maxOf(w, h) * 0.72f,
            ),
        )
    }
}

@Composable
private fun PauseMenuPanel(
    gameName: String?,
    state: GameRuntimeState,
    onResume: () -> Unit,
    onOpenSettings: () -> Unit,
    onRestart: () -> Unit,
    onExit: () -> Unit,
    resumeFocusRequester: FocusRequester?,
    modifier: Modifier = Modifier,
) {
    val canRestart = state is GameRuntimeState.Running ||
        state is GameRuntimeState.Paused
    Column(
        modifier = modifier,
        verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
    ) {
        Text(
            text = stringResource(R.string.game_paused),
            style = MaterialTheme.typography.labelLarge,
            color = MaterialTheme.colorScheme.primary,
        )
        Text(
            text = gameName ?: stringResource(R.string.app_name),
            style = MaterialTheme.typography.headlineSmall,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        Spacer(Modifier.height(MaterialTheme.spacing.xs))
        val continueModifier = Modifier
            .fillMaxWidth()
            .then(
                if (resumeFocusRequester != null) {
                    Modifier.focusRequester(resumeFocusRequester)
                } else {
                    Modifier
                },
            )
        PauseActionButton(
            title = stringResource(R.string.action_continue),
            icon = Icons.Filled.PlayArrow,
            primary = true,
            onClick = onResume,
            modifier = continueModifier,
        )
        PauseActionButton(
            title = stringResource(R.string.game_settings),
            icon = Icons.Filled.Tune,
            onClick = onOpenSettings,
            modifier = Modifier.fillMaxWidth(),
        )
        PauseActionButton(
            title = stringResource(R.string.drawer_restart_game),
            icon = Icons.Filled.RestartAlt,
            enabled = canRestart,
            onClick = onRestart,
            modifier = Modifier.fillMaxWidth(),
        )
        PauseActionButton(
            title = stringResource(R.string.action_quit_game),
            icon = Icons.Filled.ExitToApp,
            onClick = onExit,
            modifier = Modifier.fillMaxWidth(),
        )
    }
}

@Composable
private fun PauseActionButton(
    title: String,
    icon: ImageVector,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    primary: Boolean = false,
    enabled: Boolean = true,
) {
    val shape = MaterialTheme.shapes.large
    val container = if (primary) {
        MaterialTheme.colorScheme.primary
    } else {
        MaterialTheme.colorScheme.surfaceContainerLow.copy(alpha = 0.78f)
    }
    val content = if (primary) {
        MaterialTheme.colorScheme.onPrimary
    } else {
        MaterialTheme.colorScheme.onSurface
    }
    val iconContainer = if (primary) {
        MaterialTheme.colorScheme.onPrimary.copy(alpha = 0.16f)
    } else {
        MaterialTheme.colorScheme.secondaryContainer
    }
    val iconContent = if (primary) {
        MaterialTheme.colorScheme.onPrimary
    } else {
        MaterialTheme.colorScheme.onSecondaryContainer
    }
    Surface(
        modifier = modifier
            .clip(shape)
            .clickable(
                enabled = enabled,
                role = Role.Button,
                onClick = onClick,
            ),
        shape = shape,
        color = container,
        contentColor = content,
        shadowElevation = MaterialTheme.spacing.xs,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = MaterialTheme.spacing.touchTarget)
                .padding(
                    horizontal = MaterialTheme.spacing.md,
                    vertical = MaterialTheme.spacing.xs,
                ),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
        ) {
            Surface(
                shape = CircleShape,
                color = iconContainer,
                contentColor = iconContent,
            ) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    modifier = Modifier
                        .padding(MaterialTheme.spacing.sm)
                        .size(MaterialTheme.spacing.xxl),
                )
            }
            Text(
                text = title,
                style = MaterialTheme.typography.titleMedium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
        }
    }
}

@Composable
private fun PauseSaveStatesPanel(
    session: GameSession,
    state: GameRuntimeState,
    fillHeight: Boolean,
    modifier: Modifier = Modifier,
) {
    val slots = session.saveSlots
    val busySlot = session.saveBusySlot
    val canOperate = state is GameRuntimeState.Running ||
        state is GameRuntimeState.Paused
    val used = slots.count { it.exists }
    LaunchedEffect(Unit) { session.refreshSaveSlots() }
    Column(modifier = modifier) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(
                    start = MaterialTheme.spacing.sm,
                    end = MaterialTheme.spacing.sm,
                    bottom = MaterialTheme.spacing.sm,
                ),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = stringResource(R.string.drawer_category_save_states),
                style = MaterialTheme.typography.titleMedium,
            )
            Surface(
                shape = CircleShape,
                color = MaterialTheme.colorScheme.secondaryContainer,
                contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
            ) {
                Text(
                    text = stringResource(R.string.saves_usage, used, SAVE_SLOT_COUNT),
                    style = MaterialTheme.typography.labelMedium,
                    modifier = Modifier.padding(
                        horizontal = MaterialTheme.spacing.md,
                        vertical = MaterialTheme.spacing.xs,
                    ),
                )
            }
        }
        val listModifier = if (fillHeight) {
            Modifier
                .fillMaxWidth()
                .weight(1f)
                .verticalScroll(rememberScrollState())
        } else {
            Modifier.fillMaxWidth()
        }
        Column(
            modifier = listModifier,
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xs),
        ) {
            slots.forEach { slot ->
                val isBusy = busySlot == slot.slot
                PauseSlotRow(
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
                )
            }
        }
    }
}

@Composable
private fun PauseSettingsTwoPane(
    viewModel: AppViewModel,
    page: GameDrawerPage,
    onPageChange: (GameDrawerPage?) -> Unit,
    onOpenControlProfiles: () -> Unit,
) {
    val categories = remember {
        listOf(
            GameDrawerPage.Performance to Icons.Filled.Speed,
            GameDrawerPage.Controls to Icons.Filled.Gamepad,
            GameDrawerPage.Video to Icons.Filled.Movie,
            GameDrawerPage.Game to Icons.Filled.SportsEsports,
            GameDrawerPage.System to Icons.Filled.Build,
        )
    }
    Row(
        modifier = Modifier.fillMaxSize(),
        horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.lg),
    ) {
        // Esquerda: cabeçalho com voltar + categorias.
        Column(
            modifier = Modifier
                .weight(0.34f)
                .fillMaxHeight(),
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xs),
            ) {
                IconButton(onClick = { onPageChange(null) }) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Filled.ArrowBack,
                        contentDescription = stringResource(R.string.action_back),
                    )
                }
                Text(
                    text = stringResource(R.string.game_settings),
                    style = MaterialTheme.typography.titleLarge,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xs),
            ) {
                categories.forEach { (category, icon) ->
                    PauseCategoryItem(
                        title = drawerPageTitle(category),
                        icon = icon,
                        selected = category == page,
                        onClick = { onPageChange(category) },
                    )
                }
            }
        }
        VerticalDivider(
            modifier = Modifier
                .fillMaxHeight()
                .padding(vertical = MaterialTheme.spacing.sm),
            color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f),
        )
        // Direita: configurações da categoria selecionada.
        Column(
            modifier = Modifier
                .weight(0.66f)
                .fillMaxHeight(),
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
        ) {
            Text(
                text = drawerPageTitle(page),
                style = MaterialTheme.typography.headlineSmall,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(
                    start = MaterialTheme.spacing.sm,
                    top = MaterialTheme.spacing.sm,
                ),
            )
            GameSettingsContent(
                viewModel = viewModel,
                page = page,
                onPageChange = { onPageChange(it) },
                onOpenControlProfiles = onOpenControlProfiles,
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f),
            )
        }
    }
}

@Composable
private fun PauseCategoryItem(
    title: String,
    icon: ImageVector,
    selected: Boolean,
    onClick: () -> Unit,
) {
    val shape = MaterialTheme.shapes.large
    val container = if (selected) {
        MaterialTheme.colorScheme.primaryContainer
    } else {
        MaterialTheme.colorScheme.surfaceContainerLow.copy(alpha = 0.55f)
    }
    val content = if (selected) {
        MaterialTheme.colorScheme.onPrimaryContainer
    } else {
        MaterialTheme.colorScheme.onSurface
    }
    Surface(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .clickable(role = Role.Tab, onClick = onClick),
        shape = shape,
        color = container,
        contentColor = content,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = MaterialTheme.spacing.touchTarget)
                .padding(
                    horizontal = MaterialTheme.spacing.sm,
                    vertical = MaterialTheme.spacing.xs,
                ),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                modifier = Modifier.size(MaterialTheme.spacing.xxl),
            )
            Text(
                text = title,
                style = MaterialTheme.typography.titleSmall,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun PauseSlotRow(
    slot: SaveSlotInfo,
    enabled: Boolean,
    busyLabel: String?,
    feedback: String?,
    feedbackError: Boolean,
    onSave: () -> Unit,
    onLoad: () -> Unit,
) {
    val busy = busyLabel != null
    val actionsEnabled = enabled && !busy
    val dateFormat = remember { SimpleDateFormat("dd/MM/yyyy HH:mm", Locale.getDefault()) }
    val savedAtText = remember(slot.savedAt) {
        if (slot.exists && slot.savedAt > 0L) {
            dateFormat.format(Date(slot.savedAt))
        } else {
            ""
        }
    }
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = MaterialTheme.shapes.large,
        color = if (busy) {
            MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = 0.78f)
        } else {
            MaterialTheme.colorScheme.surfaceContainerLow.copy(alpha = 0.78f)
        },
        shadowElevation = MaterialTheme.spacing.xs,
    ) {
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            val stacked = maxWidth < MaterialTheme.spacing.sectionXl * 3f
            if (stacked) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(MaterialTheme.spacing.md),
                    verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
                ) {
                    PauseSlotHeader(
                        slot = slot,
                        savedAtText = savedAtText,
                        busy = busy,
                        busyLabel = busyLabel,
                        feedback = feedback,
                        feedbackError = feedbackError,
                    )
                    SlotActionButtons(
                        actionsEnabled = actionsEnabled,
                        canLoad = slot.exists,
                        onSave = onSave,
                        onLoad = onLoad,
                        fill = true,
                    )
                }
            } else {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(
                            horizontal = MaterialTheme.spacing.md,
                            vertical = MaterialTheme.spacing.xs,
                        ),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
                ) {
                    PauseSlotHeader(
                        slot = slot,
                        savedAtText = savedAtText,
                        busy = busy,
                        busyLabel = busyLabel,
                        feedback = feedback,
                        feedbackError = feedbackError,
                        modifier = Modifier.weight(1f),
                    )
                    SlotActionButtons(
                        actionsEnabled = actionsEnabled,
                        canLoad = slot.exists,
                        onSave = onSave,
                        onLoad = onLoad,
                        fill = false,
                    )
                }
            }
        }
    }
}

@Composable
private fun PauseSlotHeader(
    slot: SaveSlotInfo,
    savedAtText: String,
    busy: Boolean,
    busyLabel: String?,
    feedback: String?,
    feedbackError: Boolean,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = modifier,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
    ) {
        Box(
            modifier = Modifier
                .width(MaterialTheme.spacing.sectionLg)
                .aspectRatio(16f / 9f)
                .clip(MaterialTheme.shapes.medium)
                .background(MaterialTheme.colorScheme.surfaceContainerHighest),
            contentAlignment = Alignment.Center,
        ) {
            if (slot.exists && slot.previewFile.isFile) {
                SavePreviewImage(
                    file = slot.previewFile,
                    version = slot.savedAt,
                )
            } else {
                Icon(
                    imageVector = Icons.Filled.Save,
                    contentDescription = null,
                    modifier = Modifier.size(MaterialTheme.spacing.xxl),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Surface(
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .padding(MaterialTheme.spacing.xs),
                shape = MaterialTheme.shapes.small,
                color = MaterialTheme.colorScheme.primary,
                contentColor = MaterialTheme.colorScheme.onPrimary,
            ) {
                Text(
                    text = slot.slot.toString(),
                    modifier = Modifier.padding(
                        horizontal = MaterialTheme.spacing.sm,
                        vertical = MaterialTheme.spacing.xs,
                    ),
                    style = MaterialTheme.typography.labelSmall,
                )
            }
        }
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xs),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
            ) {
                Text(
                    text = stringResource(R.string.saves_slot_title, slot.slot),
                    style = MaterialTheme.typography.titleSmall,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (busy) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(MaterialTheme.spacing.lg),
                        color = MaterialTheme.colorScheme.primary,
                    )
                }
            }
            val secondary = when {
                busy && busyLabel != null -> busyLabel to MaterialTheme.colorScheme.primary
                feedback != null -> feedback to if (feedbackError) {
                    MaterialTheme.colorScheme.error
                } else {
                    MaterialTheme.colorScheme.onSurfaceVariant
                }
                slot.exists -> savedAtText to MaterialTheme.colorScheme.onSurfaceVariant
                else -> stringResource(R.string.saves_slot_empty) to
                    MaterialTheme.colorScheme.onSurfaceVariant
            }
            Text(
                text = secondary.first,
                style = MaterialTheme.typography.bodySmall,
                color = secondary.second,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun SlotActionButtons(
    actionsEnabled: Boolean,
    canLoad: Boolean,
    onSave: () -> Unit,
    onLoad: () -> Unit,
    fill: Boolean,
) {
    Row(
        modifier = if (fill) Modifier.fillMaxWidth() else Modifier,
        horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val baseModifier = Modifier.heightIn(min = MaterialTheme.spacing.touchTarget)
        FilledTonalButton(
            onClick = onSave,
            enabled = actionsEnabled,
            modifier = if (fill) baseModifier.weight(1f) else baseModifier,
            contentPadding = PaddingValues(
                horizontal = MaterialTheme.spacing.md,
                vertical = MaterialTheme.spacing.xs,
            ),
        ) {
            Text(
                text = stringResource(R.string.action_save),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        OutlinedButton(
            onClick = onLoad,
            enabled = actionsEnabled && canLoad,
            modifier = if (fill) baseModifier.weight(1f) else baseModifier,
            contentPadding = PaddingValues(
                horizontal = MaterialTheme.spacing.md,
                vertical = MaterialTheme.spacing.xs,
            ),
        ) {
            Text(
                text = stringResource(R.string.action_load),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}
