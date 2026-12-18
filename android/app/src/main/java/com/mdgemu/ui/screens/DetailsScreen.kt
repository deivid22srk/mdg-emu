@file:OptIn(
    androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class,
    androidx.compose.material3.ExperimentalMaterial3Api::class,
)

package com.mdgemu.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.FavoriteBorder
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Gamepad
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Save
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeFlexibleTopAppBar
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SplitButtonDefaults
import androidx.compose.material3.SplitButtonLayout
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.rememberTopAppBarState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.core.net.toUri
import com.mdgemu.AppViewModel
import com.mdgemu.GameEntry
import com.mdgemu.GameFolder
import com.mdgemu.NativeBridge
import com.mdgemu.R
import com.mdgemu.data.CpuMode
import com.mdgemu.data.Resolution
import com.mdgemu.ui.components.ErrorState
import com.mdgemu.ui.components.GameCover
import com.mdgemu.ui.components.InfoPill
import com.mdgemu.ui.components.SectionCard
import com.mdgemu.ui.components.SettingsDivider
import com.mdgemu.ui.components.ValueRow
import com.mdgemu.ui.theme.spacing

@Composable
fun DetailsScreen(
    viewModel: AppViewModel,
    wide: Boolean,
    onBack: () -> Unit,
    onPlay: (GameEntry) -> Unit,
    onOpenGameSettings: () -> Unit,
    onOpenControls: () -> Unit,
    onOpenSaves: () -> Unit,
    onOpenFolders: () -> Unit,
) {
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    val game = viewModel.selectedGame
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior(
        rememberTopAppBarState(),
    )
    val favorite = game != null && game.key in settings.favorites
    val effective = settings.effectiveFor(game?.key)
    var menuOpen by remember { mutableStateOf(false) }

    Scaffold(
        topBar = {
            LargeFlexibleTopAppBar(
                title = {
                    Text(
                        text = game?.name ?: stringResource(R.string.details_title),
                        modifier = Modifier.semantics { heading() },
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                subtitle = { Text(stringResource(R.string.details_subtitle)) },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = stringResource(R.string.action_back))
                    }
                },
                actions = {
                    if (game != null) {
                        IconButton(onClick = { viewModel.toggleFavorite(game) }) {
                            Icon(
                                imageVector = if (favorite) Icons.Filled.Favorite else Icons.Filled.FavoriteBorder,
                                contentDescription = stringResource(
                                    if (favorite) R.string.game_unfavorite else R.string.game_favorite,
                                ),
                                tint = if (favorite) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
                            )
                        }
                    }
                },
                scrollBehavior = scrollBehavior,
            )
        },
    ) { inner ->
        if (game == null) {
            // Sem jogo selecionado (ex.: processo recriado com a rota
            // órfã): estado de erro com saída, não um texto solto sem ação.
            Box(Modifier.fillMaxSize().padding(inner), contentAlignment = Alignment.Center) {
                ErrorState(
                    title = stringResource(R.string.error_generic_title),
                    body = stringResource(R.string.details_no_game_body),
                    onRetry = onBack,
                    retryLabel = stringResource(R.string.action_back),
                )
            }
            return@Scaffold
        }

        val body: @Composable () -> Unit = {
            if (wide) {
                Row(
                    modifier = Modifier.fillMaxSize().padding(inner).padding(MaterialTheme.spacing.xxl),
                    horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xxxl),
                ) {
                    Column(
                        // Largura fixa da coluna lateral no layout largo (dimensão de layout, não espaçamento).
                        modifier = Modifier.width(320.dp).verticalScroll(rememberScrollState()),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        HeroSection(game, effective, favorite)
                        Spacer(Modifier.height(MaterialTheme.spacing.xl))
                        PlayActions(
                            game = game,
                            favorite = favorite,
                            nativeAvailable = NativeBridge.isAvailable,
                            menuOpen = menuOpen,
                            onMenuOpenChange = { menuOpen = it },
                            onPlay = { onPlay(game) },
                            onOpenGameSettings = onOpenGameSettings,
                            onOpenControls = onOpenControls,
                            onOpenSaves = onOpenSaves,
                            onOpenFolders = onOpenFolders,
                            onToggleFavorite = { viewModel.toggleFavorite(game) },
                        )
                    }
                    Column(
                        modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()),
                    ) {
                        DetailsBody(
                            game = game,
                            settings = settings,
                            effective = effective,
                            onOpenGameSettings = onOpenGameSettings,
                            onOpenSaves = onOpenSaves,
                            onOpenFolders = onOpenFolders,
                        )
                    }
                }
            } else {
                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .padding(inner)
                        .verticalScroll(rememberScrollState())
                        .padding(horizontal = MaterialTheme.spacing.xl, vertical = MaterialTheme.spacing.lg),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    HeroSection(game, effective, favorite)
                    Spacer(Modifier.height(MaterialTheme.spacing.xl))
                    PlayActions(
                        game = game,
                        favorite = favorite,
                        nativeAvailable = NativeBridge.isAvailable,
                        menuOpen = menuOpen,
                        onMenuOpenChange = { menuOpen = it },
                        onPlay = { onPlay(game) },
                        onOpenGameSettings = onOpenGameSettings,
                        onOpenControls = onOpenControls,
                        onOpenSaves = onOpenSaves,
                        onOpenFolders = onOpenFolders,
                        onToggleFavorite = { viewModel.toggleFavorite(game) },
                    )
                    Spacer(Modifier.height(MaterialTheme.spacing.xxl))
                    DetailsBody(
                        game = game,
                        settings = settings,
                        effective = effective,
                        onOpenGameSettings = onOpenGameSettings,
                        onOpenSaves = onOpenSaves,
                        onOpenFolders = onOpenFolders,
                    )
                    // Sem Spacer aqui: o DetailsBody já termina com a folga inferior.
                }
            }
        }
        body()
    }
}

@Composable
private fun HeroSection(
    game: GameEntry,
    effective: com.mdgemu.data.EffectiveSettings,
    favorite: Boolean,
) {
    // Só a capa: a forma decorativa atrás dela não ajudava a usar nada —
    // era enfeite sobre enfeite (a capa já carrega a identidade do jogo).
    GameCover(
        game = game,
        // Largura da capa do herói (dimensão de componente, não espaçamento).
        modifier = Modifier.width(220.dp),
        aspectRatio = 3f / 4f,
        cornerRadius = 30,
    )
    Spacer(Modifier.height(MaterialTheme.spacing.lg))
    Row(
        modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
    ) {
        InfoPill(
            text = if (effective.cpuMode == CpuMode.JIT) {
                stringResource(R.string.settings_cpu_jit)
            } else {
                stringResource(R.string.settings_cpu_interp)
            },
            icon = Icons.Filled.Tune,
        )
        InfoPill(
            text = resolutionLabel(effective.resolution),
            icon = Icons.Filled.Info,
            containerColor = MaterialTheme.colorScheme.tertiaryContainer,
            contentColor = MaterialTheme.colorScheme.onTertiaryContainer,
        )
        if (favorite) {
            InfoPill(
                text = stringResource(R.string.filter_favorites),
                icon = Icons.Filled.Favorite,
                // Favorito é estado positivo: primaryContainer, não a cor
                // de erro (antes, a pílula era vermelha como um alerta).
                containerColor = MaterialTheme.colorScheme.primaryContainer,
                contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
            )
        }
    }
}

@Composable
private fun PlayActions(
    game: GameEntry,
    favorite: Boolean,
    nativeAvailable: Boolean,
    menuOpen: Boolean,
    onMenuOpenChange: (Boolean) -> Unit,
    onPlay: () -> Unit,
    onOpenGameSettings: () -> Unit,
    onOpenControls: () -> Unit,
    onOpenSaves: () -> Unit,
    onOpenFolders: () -> Unit,
    onToggleFavorite: () -> Unit,
) {
    Column(Modifier.fillMaxWidth()) {
        if (!nativeAvailable) {
            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = MaterialTheme.shapes.large,
                color = MaterialTheme.colorScheme.errorContainer,
                contentColor = MaterialTheme.colorScheme.onErrorContainer,
            ) {
                Text(
                    text = stringResource(R.string.game_native_missing_body),
                    modifier = Modifier.padding(MaterialTheme.spacing.lg),
                    style = MaterialTheme.typography.bodySmall,
                )
            }
            Spacer(Modifier.height(MaterialTheme.spacing.md))
        }
        SplitButtonLayout(
            modifier = Modifier.fillMaxWidth(),
            leadingButton = {
                SplitButtonDefaults.LeadingButton(
                    onClick = onPlay,
                    enabled = nativeAvailable,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Icon(Icons.Filled.PlayArrow, contentDescription = null)
                    Spacer(Modifier.width(MaterialTheme.spacing.sm))
                    Text(stringResource(R.string.game_play))
                }
            },
            trailingButton = {
                Box {
                    SplitButtonDefaults.TrailingButton(
                        onClick = { onMenuOpenChange(true) },
                        enabled = nativeAvailable,
                    ) {
                        Icon(Icons.Filled.MoreVert, contentDescription = stringResource(R.string.action_more))
                    }
                    DropdownMenu(
                        expanded = menuOpen,
                        onDismissRequest = { onMenuOpenChange(false) },
                    ) {
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.game_settings)) },
                            onClick = {
                                onMenuOpenChange(false)
                                onOpenGameSettings()
                            },
                            leadingIcon = { Icon(Icons.Filled.Tune, contentDescription = null) },
                        )
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.nav_controls)) },
                            onClick = {
                                onMenuOpenChange(false)
                                onOpenControls()
                            },
                            leadingIcon = { Icon(Icons.Filled.Gamepad, contentDescription = null) },
                        )
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.game_save_states)) },
                            onClick = {
                                onMenuOpenChange(false)
                                onOpenSaves()
                            },
                            leadingIcon = { Icon(Icons.Filled.Save, contentDescription = null) },
                        )
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.game_folder)) },
                            onClick = {
                                onMenuOpenChange(false)
                                onOpenFolders()
                            },
                            leadingIcon = { Icon(Icons.Filled.Folder, contentDescription = null) },
                        )
                        DropdownMenuItem(
                            text = {
                                Text(
                                    stringResource(
                                        if (favorite) R.string.game_unfavorite else R.string.game_favorite,
                                    ),
                                )
                            },
                            onClick = {
                                onMenuOpenChange(false)
                                onToggleFavorite()
                            },
                            leadingIcon = {
                                Icon(
                                    if (favorite) Icons.Filled.Favorite else Icons.Filled.FavoriteBorder,
                                    contentDescription = null,
                                )
                            },
                        )
                    }
                }
            },
        )
        Spacer(Modifier.height(MaterialTheme.spacing.md))
        // Sem RestartBadge aqui: o jogo ainda nem começou nesta tela, então
        // "reiniciar" não se aplica — o texto abaixo já diz que CPU e
        // resolução valem no próximo início. A pílula só repetia isso.
        Text(
            text = stringResource(R.string.details_apply_hint),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(top = MaterialTheme.spacing.sm),
        )
    }
}

@Composable
private fun DetailsBody(
    game: GameEntry,
    settings: com.mdgemu.data.AppSettings,
    effective: com.mdgemu.data.EffectiveSettings,
    onOpenGameSettings: () -> Unit,
    onOpenSaves: () -> Unit,
    onOpenFolders: () -> Unit,
) {
    SectionCard(
        title = stringResource(R.string.details_quick_settings),
        modifier = Modifier.fillMaxWidth(),
    ) {
        ValueRow(
            title = stringResource(R.string.settings_cpu_mode),
            value = if (effective.cpuMode == CpuMode.JIT) {
                stringResource(R.string.settings_cpu_jit)
            } else {
                stringResource(R.string.settings_cpu_interp)
            },
            summary = stringResource(R.string.settings_cpu_summary_short),
            onClick = onOpenGameSettings,
        )
        SettingsDivider()
        ValueRow(
            title = stringResource(R.string.settings_fps_limit),
            value = fpsLabel(effective.fpsLimit),
            summary = stringResource(R.string.settings_fps_summary_short),
            onClick = onOpenGameSettings,
        )
        SettingsDivider()
        ValueRow(
            title = stringResource(R.string.settings_resolution),
            value = resolutionLabel(effective.resolution),
            summary = stringResource(R.string.settings_resolution_summary_short),
            onClick = onOpenGameSettings,
        )
        SettingsDivider()
        ValueRow(
            title = stringResource(R.string.details_per_game),
            value = if (settings.gameOverrides.containsKey(game.key)) {
                stringResource(R.string.game_override_active)
            } else {
                stringResource(R.string.game_global)
            },
            onClick = onOpenGameSettings,
        )
    }

    Spacer(Modifier.height(MaterialTheme.spacing.xl))
    SectionCard(
        title = stringResource(R.string.details_about_game),
        modifier = Modifier.fillMaxWidth(),
    ) {
        ValueRow(
            title = stringResource(R.string.details_file),
            value = game.relativeExe,
            summary = game.name,
        )
        SettingsDivider()
        ValueRow(
            title = stringResource(R.string.details_folder),
            value = settings.gameFolderUri?.let { GameFolder.displayName(it.toUri()) }
                ?: stringResource(R.string.folders_none),
            summary = stringResource(R.string.details_folder_summary),
            leadingContent = { Icon(Icons.Filled.Folder, contentDescription = null) },
            onClick = onOpenFolders,
        )
        SettingsDivider()
        ValueRow(
            title = stringResource(R.string.game_save_states),
            value = stringResource(R.string.saves_available_short),
            summary = stringResource(R.string.saves_available_body),
            leadingContent = { Icon(Icons.Filled.Save, contentDescription = null) },
            onClick = onOpenSaves,
        )
    }
    Spacer(Modifier.height(MaterialTheme.spacing.sectionLg))
}

@Composable
fun aspectRatioLabel(mode: com.mdgemu.data.AspectRatioMode): String = when (mode) {
    com.mdgemu.data.AspectRatioMode.FILL -> stringResource(R.string.settings_aspect_ratio_fill)
    com.mdgemu.data.AspectRatioMode.RATIO_16_9 -> stringResource(R.string.settings_aspect_ratio_16_9)
    com.mdgemu.data.AspectRatioMode.RATIO_4_3 -> stringResource(R.string.settings_aspect_ratio_4_3)
    com.mdgemu.data.AspectRatioMode.RATIO_21_9 -> stringResource(R.string.settings_aspect_ratio_21_9)
}

@Composable
fun resolutionLabel(resolution: Resolution): String = when (resolution) {
    Resolution.NATIVE -> stringResource(R.string.settings_resolution_native)
    Resolution.P720 -> stringResource(R.string.settings_resolution_720)
    Resolution.P540 -> stringResource(R.string.settings_resolution_540)
    Resolution.P480 -> stringResource(R.string.settings_resolution_480)
}

@Composable
fun fpsLabel(fps: Int): String =
    if (fps <= 0) stringResource(R.string.settings_fps_unlimited)
    else stringResource(R.string.settings_fps_value, fps)
