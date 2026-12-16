@file:OptIn(
    androidx.compose.material3.ExperimentalMaterial3Api::class,
    androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class,
)

package com.mdgemu.ui.screens

import android.content.res.Configuration
import android.net.Uri
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Archive
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.FolderOpen
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonGroup
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.FloatingActionButtonMenu
import androidx.compose.material3.FloatingActionButtonMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeFlexibleTopAppBar
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.ToggleFloatingActionButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.rememberTopAppBarState
import androidx.compose.material3.carousel.HorizontalMultiBrowseCarousel
import androidx.compose.material3.carousel.rememberCarouselState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.mdgemu.AppViewModel
import com.mdgemu.GameEntry
import com.mdgemu.NativeBridge
import com.mdgemu.R
import com.mdgemu.data.LibraryError
import com.mdgemu.data.LibraryState
import com.mdgemu.install.GameInstaller
import com.mdgemu.install.InstallKind
import com.mdgemu.install.InstallPhase
import com.mdgemu.install.InstallState
import com.mdgemu.install.InstallableGame
import com.mdgemu.ui.components.EmptyState
import com.mdgemu.ui.components.ErrorState
import com.mdgemu.ui.components.GameCover
import com.mdgemu.ui.components.LoadingState
import com.mdgemu.ui.components.OptionPillRow
import com.mdgemu.ui.rememberFolderPicker
import com.mdgemu.ui.theme.MdgTheme
import com.mdgemu.ui.theme.spacing
import com.mdgemu.data.AppSettings
import com.mdgemu.data.ThemeMode
import java.util.Locale

private enum class SortMode { NAME, RECENT }

@Composable
fun LibraryScreen(
    viewModel: AppViewModel,
    wide: Boolean,
    onOpenGame: (GameEntry) -> Unit,
    onOpenSettings: () -> Unit,
    onOpenFolders: () -> Unit,
    onOpenControls: () -> Unit,
    onConvert: (InstallableGame) -> Unit,
) {
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    val library by viewModel.library.collectAsStateWithLifecycle()
    val snackbar = remember { SnackbarHostState() }
    val pickFolder = rememberFolderPicker { viewModel.onFolderChosen(it) }

    var query by rememberSaveable { mutableStateOf("") }
    var favoritesOnly by rememberSaveable { mutableStateOf(false) }
    var sortMode by rememberSaveable { mutableStateOf(SortMode.NAME) }
    var fabExpanded by rememberSaveable { mutableStateOf(false) }

    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior(
        rememberTopAppBarState(),
    )
    val gridState = rememberLazyGridState()

    val allGames = (library as? LibraryState.Ready)?.games.orEmpty()
    val allInstallables = (library as? LibraryState.Ready)?.installables.orEmpty()
    val installState = viewModel.installState
    val favorites = settings.favorites
    val recentKeys = settings.recentGames
    val recents = remember(allGames, recentKeys) {
        if (recentKeys.isEmpty()) {
            emptyList()
        } else {
            val byKey = allGames.associateBy { it.key }
            recentKeys.mapNotNull { key -> byKey[key] }
        }
    }

    val filtered = remember(allGames, query, favoritesOnly, sortMode, favorites, recentKeys) {
        val base = allGames
            .filter { game ->
                !favoritesOnly || game.key in favorites
            }
            .filter { game ->
                query.isBlank() ||
                    game.name.contains(query, ignoreCase = true) ||
                    game.relativeExe.contains(query, ignoreCase = true) ||
                    game.allExecutables.any { it.contains(query, ignoreCase = true) }
            }
        when (sortMode) {
            // Locale.ROOT: lowercase() sem locale depende do locale do
            // aparelho (o "I" turco ordenaria errado).
            SortMode.NAME -> base.sortedBy { it.name.lowercase(Locale.ROOT) }
            SortMode.RECENT -> base.sortedByDescending { game ->
                recentKeys.indexOf(game.key).let { if (it < 0) Int.MAX_VALUE else it }
            }
        }
    }

    val filteredInstallables = remember(allInstallables, query) {
        allInstallables.filter { item ->
            query.isBlank() || item.name.contains(query, ignoreCase = true)
        }
    }

    LaunchedEffect(settings.gameFolderUri) {
        if (settings.loaded && settings.gameFolderUri != null && library is LibraryState.Idle) {
            viewModel.refreshLibrary()
        }
    }

    // Instalação concluída: avisa e limpa o estado (a biblioteca já foi re-varrida).
    val installDoneMessage = stringResource(R.string.install_done, (installState as? InstallState.Done)?.item?.name.orEmpty())
    LaunchedEffect(installState) {
        if (installState is InstallState.Done) {
            snackbar.showSnackbar(installDoneMessage)
            viewModel.dismissInstallState()
        }
    }

    Scaffold(
        contentWindowInsets = WindowInsets(0, 0, 0, 0),
        modifier = Modifier.nestedScroll(scrollBehavior.nestedScrollConnection),
        topBar = {
            LargeFlexibleTopAppBar(
                title = { Text(stringResource(R.string.library_title), modifier = Modifier.semantics { heading() }) },
                subtitle = {
                    Text(
                        text = when (val state = library) {
                            is LibraryState.Ready -> pluralStringResource(
                                R.plurals.library_count,
                                state.games.size,
                                state.games.size,
                            )
                            is LibraryState.Loading -> stringResource(R.string.library_scanning)
                            else -> stringResource(R.string.library_subtitle)
                        },
                    )
                },
                actions = {
                    IconButton(onClick = onOpenControls) {
                        Icon(
                            Icons.Filled.Tune,
                            contentDescription = stringResource(R.string.nav_controls),
                        )
                    }
                    IconButton(onClick = onOpenSettings) {
                        Icon(
                            Icons.Filled.Settings,
                            contentDescription = stringResource(R.string.nav_settings),
                        )
                    }
                },
                scrollBehavior = scrollBehavior,
            )
        },
        snackbarHost = { SnackbarHost(snackbar) },
        floatingActionButton = {
            FloatingActionButtonMenu(
                expanded = fabExpanded,
                button = {
                    ToggleFloatingActionButton(
                        checked = fabExpanded,
                        onCheckedChange = { fabExpanded = it },
                    ) {
                        Icon(
                            imageVector = if (fabExpanded) Icons.Filled.Close else Icons.Filled.Add,
                            // O rótulo segue o estado: aberto, o botão fecha o menu.
                            contentDescription = stringResource(
                                if (fabExpanded) R.string.action_close else R.string.library_fab_add_folder,
                            ),
                        )
                    }
                },
            ) {
                FloatingActionButtonMenuItem(
                    onClick = {
                        fabExpanded = false
                        pickFolder(settings.gameFolderUri?.let(Uri::parse))
                    },
                    text = { Text(stringResource(R.string.library_fab_add_folder)) },
                    icon = { Icon(Icons.Filled.Folder, contentDescription = null) },
                )
                FloatingActionButtonMenuItem(
                    onClick = {
                        fabExpanded = false
                        viewModel.refreshLibrary()
                    },
                    text = { Text(stringResource(R.string.action_rescan)) },
                    icon = { Icon(Icons.Filled.Refresh, contentDescription = null) },
                )
                FloatingActionButtonMenuItem(
                    onClick = {
                        fabExpanded = false
                        onOpenFolders()
                    },
                    text = { Text(stringResource(R.string.nav_folders)) },
                    icon = { Icon(Icons.Filled.FolderOpen, contentDescription = null) },
                )
            }
        },
    ) { inner ->
        LazyVerticalGrid(
            columns = GridCells.Adaptive(if (wide) 190.dp else 154.dp),
            state = gridState,
            modifier = Modifier.fillMaxSize().padding(inner),
            contentPadding = PaddingValues(
                start = MaterialTheme.spacing.lg,
                end = MaterialTheme.spacing.lg,
                // Folga para o FAB — 120.dp é intencional, não é espaçamento da grade de 4dp.
                bottom = 120.dp,
                top = MaterialTheme.spacing.sm,
            ),
            horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.lg),
        ) {
            item(key = "library_search", span = { GridItemSpan(maxLineSpan) }) {
                LibrarySearchAndFilters(
                    query = query,
                    onQueryChange = { query = it },
                    favoritesOnly = favoritesOnly,
                    onFavoritesOnlyChange = { favoritesOnly = it },
                    sortMode = sortMode,
                    onSortModeChange = { sortMode = it },
                )
            }

            if (!NativeBridge.isAvailable) {
                item(key = "library_native_missing", span = { GridItemSpan(maxLineSpan) }) {
                    NativeMissingBanner()
                }
            }

            if (recents.isNotEmpty() && query.isBlank() && !favoritesOnly) {
                item(key = "library_recents", span = { GridItemSpan(maxLineSpan) }) {
                    RecentCarousel(recents, onOpenGame)
                }
            }

            when (val state = library) {
                LibraryState.Idle -> {
                    item(key = "library_idle", span = { GridItemSpan(maxLineSpan) }) {
                        EmptyState(
                            icon = Icons.Filled.Folder,
                            title = stringResource(R.string.library_empty_title),
                            body = stringResource(R.string.library_empty_body),
                            actionLabel = stringResource(R.string.action_choose_folder),
                            onAction = { pickFolder(settings.gameFolderUri?.let(Uri::parse)) },
                        )
                    }
                }
                LibraryState.Loading -> {
                    item(key = "library_loading", span = { GridItemSpan(maxLineSpan) }) {
                        Column(Modifier.padding(MaterialTheme.spacing.xxl)) {
                            LoadingState(message = stringResource(R.string.library_scanning))
                            // Um só indicador: o LoadingState já gira; a
                            // linha ondulada extra era um segundo spinner.
                            Text(
                                text = stringResource(R.string.library_scanning_hint),
                                style = MaterialTheme.typography.bodyMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                textAlign = TextAlign.Center,
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }
                    }
                }
                is LibraryState.Empty -> {
                    item(key = "library_empty", span = { GridItemSpan(maxLineSpan) }) {
                        EmptyState(
                            icon = Icons.Filled.FolderOpen,
                            title = stringResource(R.string.library_empty_title),
                            body = stringResource(
                                R.string.library_empty_folder,
                                state.folderLabel ?: stringResource(R.string.folders_unknown),
                            ),
                            actionLabel = stringResource(R.string.action_change_folder),
                            onAction = { pickFolder(settings.gameFolderUri?.let(Uri::parse)) },
                        )
                    }
                }
                is LibraryState.Error -> {
                    item(key = "library_error", span = { GridItemSpan(maxLineSpan) }) {
                        LibraryErrorState(
                            state,
                            onChooseFolder = {
                                pickFolder(settings.gameFolderUri?.let(Uri::parse))
                            },
                            onRescan = { viewModel.refreshLibrary() },
                        )
                    }
                }
                is LibraryState.Ready -> {
                    if (filteredInstallables.isNotEmpty()) {
                        item(key = "library_installables", span = { GridItemSpan(maxLineSpan) }) {
                            InstallablesSection(
                                installables = filteredInstallables,
                                onInstall = { viewModel.requestInstall(it) },
                                onConvert = onConvert,
                            )
                        }
                    }
                    if (filtered.isEmpty() && filteredInstallables.isEmpty()) {
                        item(key = "library_no_results", span = { GridItemSpan(maxLineSpan) }) {
                            EmptyState(
                                icon = Icons.Filled.Search,
                                title = stringResource(R.string.library_no_results_title),
                                body = stringResource(R.string.library_no_results_body),
                            )
                        }
                    } else {
                        items(filtered, key = { it.key }, contentType = { "game_card" }) { game ->
                            GameCard(
                                game = game,
                                favorite = game.key in favorites,
                                onClick = { onOpenGame(game) },
                            )
                        }
                    }
                }
            }
        }
    }

    InstallDialogs(state = installState, viewModel = viewModel)
}

/** Seção "Para instalar": os arquivos (ZIP / BIN+CUE / ISO) da biblioteca. */
@Composable
private fun InstallablesSection(
    installables: List<InstallableGame>,
    onInstall: (InstallableGame) -> Unit,
    onConvert: (InstallableGame) -> Unit,
) {
    Column(Modifier.fillMaxWidth()) {
        Text(
            text = stringResource(R.string.install_section_title),
            style = MaterialTheme.typography.titleMedium,
            modifier = Modifier.padding(start = MaterialTheme.spacing.xs, bottom = MaterialTheme.spacing.sm),
        )
        Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md)) {
            installables.forEach { item ->
                InstallableCard(
                    item = item,
                    onInstall = { onInstall(item) },
                    onConvert = { onConvert(item) },
                )
            }
        }
        Spacer(Modifier.height(MaterialTheme.spacing.sm))
    }
}

/**
 * Card de um jogo para instalar: nome, tipo/tamanho, botão "Instalar" e,
 * para BIN/CUE e ISO, "Converter para ISO" (a conversão embute nome e
 * capa no ISO, que depois aparece na biblioteca — ZIP não converte).
 */
@Composable
private fun InstallableCard(
    item: InstallableGame,
    onInstall: () -> Unit,
    onConvert: () -> Unit,
) {
    // Sem onClick no card: instalar é só pelo botão. Antes, tocar em
    // qualquer lugar do card instalava — um toque acidental num item da
    // lista não pode disparar uma instalação.
    Card(
        shape = MaterialTheme.shapes.large,
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        ),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.fillMaxWidth().padding(MaterialTheme.spacing.lg)) {
            Row(
                Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Surface(
                    shape = CircleShape,
                    color = MaterialTheme.colorScheme.primaryContainer,
                ) {
                    Icon(
                        Icons.Filled.Archive,
                        contentDescription = null,
                        modifier = Modifier.padding(MaterialTheme.spacing.md).size(24.dp),
                        tint = MaterialTheme.colorScheme.onPrimaryContainer,
                    )
                }
                Spacer(Modifier.width(MaterialTheme.spacing.md))
                Column(Modifier.weight(1f)) {
                    Text(
                        text = item.name,
                        style = MaterialTheme.typography.titleSmall,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = stringResource(
                            when (item.kind) {
                                InstallKind.ZIP -> R.string.install_kind_zip
                                InstallKind.BIN_CUE -> R.string.install_kind_cd
                                InstallKind.ISO -> R.string.install_kind_iso
                            },
                        ) + " · " + GameInstaller.formatBytes(item.sizeBytes),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Spacer(Modifier.width(MaterialTheme.spacing.sm))
                Button(onClick = onInstall) {
                    Icon(Icons.Filled.Download, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(MaterialTheme.spacing.sm))
                    Text(stringResource(R.string.install_button))
                }
            }
            if (item.kind == InstallKind.BIN_CUE || item.kind == InstallKind.ISO) {
                Spacer(Modifier.height(MaterialTheme.spacing.xs))
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.End,
                ) {
                    TextButton(onClick = onConvert) {
                        Text(
                            stringResource(
                                if (item.kind == InstallKind.ISO) {
                                    R.string.convert_button_iso
                                } else {
                                    R.string.convert_button
                                },
                            ),
                        )
                    }
                }
            }
        }
    }
}

/** Diálogos do fluxo de instalação (estimativa, confirmação, progresso, falha). */
@Composable
private fun InstallDialogs(state: InstallState, viewModel: AppViewModel) {
    when (state) {
        is InstallState.Estimating -> {
            AlertDialog(
                onDismissRequest = { viewModel.dismissInstallState() },
                title = { Text(stringResource(R.string.install_calculating_title, state.item.name)) },
                text = {
                    Column {
                        Text(stringResource(R.string.install_calculating))
                        Spacer(Modifier.height(MaterialTheme.spacing.lg))
                        LinearProgressIndicator(Modifier.fillMaxWidth())
                    }
                },
                confirmButton = {
                    // Sem botão de confirmação: a estimativa ainda está
                    // sendo calculada, não há o que confirmar. O Cancelar
                    // é dismiss, não confirm (antes ocupava o slot errado).
                },
                dismissButton = {
                    TextButton(onClick = { viewModel.dismissInstallState() }) {
                        Text(stringResource(R.string.action_cancel))
                    }
                },
            )
        }
        is InstallState.Confirming -> {
            val estimate = state.estimate
            AlertDialog(
                onDismissRequest = { viewModel.dismissInstallState() },
                icon = { Icon(Icons.Filled.Download, contentDescription = null) },
                title = { Text(stringResource(R.string.install_confirm_title, state.item.name)) },
                text = {
                    Column {
                        Text(
                            stringResource(
                                R.string.install_confirm_body,
                                GameInstaller.formatBytes(estimate.gameBytes),
                                GameInstaller.formatBytes(estimate.needsBytes),
                                GameInstaller.formatBytes(estimate.freeBytes),
                                estimate.dirName,
                            ),
                        )
                        Spacer(Modifier.height(MaterialTheme.spacing.md))
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            modifier = Modifier.fillMaxWidth()
                                .toggleable(
                                    value = state.keepSource,
                                    onValueChange = { viewModel.setInstallKeepSource(it) },
                                )
                                .semantics(mergeDescendants = true) {},
                        ) {
                            Checkbox(
                                checked = state.keepSource,
                                onCheckedChange = null,
                            )
                            Text(
                                text = stringResource(R.string.install_keep_source),
                                style = MaterialTheme.typography.bodyMedium,
                            )
                        }
                    }
                },
                confirmButton = {
                    Button(onClick = { viewModel.confirmInstall() }) {
                        Text(stringResource(R.string.install_button))
                    }
                },
                dismissButton = {
                    TextButton(onClick = { viewModel.dismissInstallState() }) {
                        Text(stringResource(R.string.action_cancel))
                    }
                },
            )
        }
        is InstallState.Running -> {
            val progress = state.progress
            AlertDialog(
                // Sem dismiss por fora: só o botão Cancelar interrompe.
                onDismissRequest = {},
                title = { Text(stringResource(R.string.install_progress_title, state.item.name)) },
                text = {
                    Column {
                        Text(
                            text = stringResource(
                                when (progress.phase) {
                                    InstallPhase.ZIP -> R.string.install_phase_zip
                                    InstallPhase.CD -> R.string.install_phase_cd
                                    InstallPhase.CAB -> R.string.install_phase_cab
                                    InstallPhase.FINISHING -> R.string.install_phase_finishing
                                },
                            ),
                            style = MaterialTheme.typography.bodyMedium,
                        )
                        Spacer(Modifier.height(MaterialTheme.spacing.md))
                        LinearProgressIndicator(
                            progress = { progress.fraction },
                            modifier = Modifier.fillMaxWidth(),
                        )
                        Spacer(Modifier.height(MaterialTheme.spacing.sm))
                        Text(
                            text = if (progress.filesTotal > 0) {
                                stringResource(
                                    R.string.install_progress_summary,
                                    stringResource(
                                        R.string.install_progress_bytes,
                                        GameInstaller.formatBytes(progress.writtenBytes),
                                        GameInstaller.formatBytes(progress.totalBytes),
                                    ),
                                    progress.filesDone,
                                    progress.filesTotal,
                                    stringResource(R.string.install_progress_files),
                                )
                            } else {
                                stringResource(
                                    R.string.install_progress_bytes,
                                    GameInstaller.formatBytes(progress.writtenBytes),
                                    GameInstaller.formatBytes(progress.totalBytes),
                                )
                            },
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        progress.currentFile?.let { file ->
                            Text(
                                text = file,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                },
                confirmButton = {
                    TextButton(onClick = { viewModel.cancelInstall() }) {
                        Text(stringResource(R.string.action_cancel))
                    }
                },
            )
        }
        is InstallState.Failed -> {
            AlertDialog(
                onDismissRequest = { viewModel.dismissInstallState() },
                title = { Text(stringResource(R.string.install_failed_title)) },
                text = { Text(state.message) },
                confirmButton = {
                    TextButton(onClick = { viewModel.dismissInstallState() }) {
                        Text(stringResource(R.string.action_close))
                    }
                },
            )
        }
        InstallState.Idle, is InstallState.Done -> {
            // Done: a snackbar avisa (ver LaunchedEffect) e o estado é limpo.
        }
    }
}

@Composable
private fun LibrarySearchAndFilters(
    query: String,
    onQueryChange: (String) -> Unit,
    favoritesOnly: Boolean,
    onFavoritesOnlyChange: (Boolean) -> Unit,
    sortMode: SortMode,
    onSortModeChange: (SortMode) -> Unit,
) {
    val focusManager = LocalFocusManager.current
    Column(Modifier.fillMaxWidth()) {
        // Campo de busca em linha, sem overlay: a SearchBar do M3, quando
        // ativa, cobre a tela com o seu próprio conteúdo — e o conteúdo só
        // mostrava uma dica com a busca vazia. Com texto, a busca exibia
        // um overlay vazio e os resultados ficavam escondidos atrás dele.
        // Aqui os resultados continuam sendo a grade abaixo, que filtra
        // a cada tecla; o teclado fecha com a ação de busca.
        // O stringResource fica fora do bloco semantics: ele não é
        // contexto @Composable.
        val searchDescription = stringResource(R.string.library_search_hint)
        TextField(
            value = query,
            onValueChange = onQueryChange,
            modifier = Modifier
                .fillMaxWidth()
                .semantics { contentDescription = searchDescription },
            placeholder = { Text(stringResource(R.string.library_search_hint)) },
            leadingIcon = { Icon(Icons.Filled.Search, contentDescription = null) },
            trailingIcon = {
                if (query.isNotEmpty()) {
                    IconButton(onClick = { onQueryChange("") }) {
                        Icon(Icons.Filled.Close, contentDescription = stringResource(R.string.action_clear))
                    }
                }
            },
            singleLine = true,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { focusManager.clearFocus() }),
            shape = MaterialTheme.shapes.extraLarge,
            colors = TextFieldDefaults.colors(
                focusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                disabledContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                focusedIndicatorColor = Color.Transparent,
                unfocusedIndicatorColor = Color.Transparent,
                disabledIndicatorColor = Color.Transparent,
            ),
        )
        Spacer(Modifier.height(MaterialTheme.spacing.md))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val allLabel = stringResource(R.string.filter_all)
            val favoritesLabel = stringResource(R.string.filter_favorites)
            ButtonGroup(
                overflowIndicator = { ButtonGroupDefaults.OverflowIndicator(it) },
                modifier = Modifier.weight(1f),
            ) {
                toggleableItem(
                    checked = !favoritesOnly,
                    label = allLabel,
                    onCheckedChange = { if (it) onFavoritesOnlyChange(false) },
                    weight = 1f,
                )
                toggleableItem(
                    checked = favoritesOnly,
                    label = favoritesLabel,
                    onCheckedChange = { if (it) onFavoritesOnlyChange(true) },
                    icon = {
                        Icon(Icons.Filled.Favorite, contentDescription = null, modifier = Modifier.size(18.dp))
                    },
                    weight = 1f,
                )
            }
        }
        Spacer(Modifier.height(MaterialTheme.spacing.sm))
        OptionPillRow(
            options = listOf(
                stringResource(R.string.sort_name),
                stringResource(R.string.sort_recent),
            ),
            selectedIndex = if (sortMode == SortMode.NAME) 0 else 1,
            onSelected = { index ->
                onSortModeChange(if (index == 0) SortMode.NAME else SortMode.RECENT)
            },
        )
    }
}

@Composable
private fun NativeMissingBanner() {
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = MaterialTheme.shapes.large,
        color = MaterialTheme.colorScheme.errorContainer,
        contentColor = MaterialTheme.colorScheme.onErrorContainer,
    ) {
        Row(Modifier.padding(MaterialTheme.spacing.lg), verticalAlignment = Alignment.CenterVertically) {
            Icon(Icons.Filled.FolderOpen, contentDescription = null)
            Spacer(Modifier.width(MaterialTheme.spacing.md))
            Column {
                Text(
                    text = stringResource(R.string.game_native_missing_title),
                    style = MaterialTheme.typography.titleSmall,
                )
                Text(
                    text = stringResource(R.string.game_native_missing_body),
                    style = MaterialTheme.typography.bodySmall,
                )
            }
        }
    }
}

@Composable
private fun RecentCarousel(games: List<GameEntry>, onOpenGame: (GameEntry) -> Unit) {
    val state = rememberCarouselState(itemCount = { games.size })
    Column(Modifier.fillMaxWidth()) {
        Text(
            text = stringResource(R.string.library_recent),
            style = MaterialTheme.typography.titleMedium,
            modifier = Modifier.padding(start = MaterialTheme.spacing.xs, bottom = MaterialTheme.spacing.sm),
        )
        HorizontalMultiBrowseCarousel(
            state = state,
            preferredItemWidth = 132.dp,
            modifier = Modifier.fillMaxWidth().height(196.dp),
            itemSpacing = MaterialTheme.spacing.md,
            contentPadding = PaddingValues(horizontal = MaterialTheme.spacing.xs),
        ) { index ->
            val game = games[index]
            Card(
                onClick = { onOpenGame(game) },
                shape = MaterialTheme.shapes.large,
                colors = CardDefaults.cardColors(
                    containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                ),
                modifier = Modifier.fillMaxWidth().height(184.dp),
            ) {
                GameCover(
                    game = game,
                    modifier = Modifier.fillMaxWidth(),
                    aspectRatio = 1.05f,
                    cornerRadius = 18,
                )
                Text(
                    text = game.name,
                    modifier = Modifier.padding(horizontal = MaterialTheme.spacing.md, vertical = MaterialTheme.spacing.sm),
                    style = MaterialTheme.typography.titleSmall,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun GameCard(
    game: GameEntry,
    favorite: Boolean,
    onClick: () -> Unit,
) {
    Card(
        onClick = onClick,
        shape = MaterialTheme.shapes.large,
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        ),
    ) {
        Box {
            GameCover(game = game, modifier = Modifier.fillMaxWidth(), cornerRadius = 22)
            if (favorite) {
                Surface(
                    modifier = Modifier.align(Alignment.TopEnd).padding(MaterialTheme.spacing.sm),
                    shape = CircleShape,
                    color = MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.92f),
                ) {
                    Icon(
                        Icons.Filled.Favorite,
                        contentDescription = stringResource(R.string.filter_favorites),
                        modifier = Modifier.padding(MaterialTheme.spacing.sm).size(18.dp),
                        tint = MaterialTheme.colorScheme.onPrimaryContainer,
                    )
                }
            }
        }
        Column(Modifier.padding(horizontal = MaterialTheme.spacing.md, vertical = MaterialTheme.spacing.md)) {
            Text(
                text = game.name,
                style = MaterialTheme.typography.titleSmall,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = game.relativeExe.substringBeforeLast('/')
                    .ifBlank { stringResource(R.string.folders_root) },
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun LibraryErrorState(
    state: LibraryState.Error,
    onChooseFolder: () -> Unit,
    onRescan: () -> Unit,
) {
    when (state.reason) {
        LibraryError.NATIVE_MISSING -> ErrorState(
            title = stringResource(R.string.game_native_missing_title),
            body = stringResource(R.string.game_native_missing_body),
            onRetry = null,
        )
        LibraryError.NO_FOLDER -> EmptyState(
            icon = Icons.Filled.Folder,
            title = stringResource(R.string.library_empty_title),
            body = stringResource(R.string.library_empty_body),
            actionLabel = stringResource(R.string.action_choose_folder),
            onAction = onChooseFolder,
        )
        LibraryError.PERMISSION_LOST -> ErrorState(
            title = stringResource(R.string.folders_permission_title),
            body = stringResource(R.string.folders_permission_body),
            onRetry = onChooseFolder,
            retryLabel = stringResource(R.string.action_change_folder),
        )
        LibraryError.READ_FAILED -> ErrorState(
            title = stringResource(R.string.library_error_title),
            body = state.detail ?: stringResource(R.string.library_error_body),
            // "Tentar de novo" re-varre a pasta, não abre o seletor: a
            // falha foi de leitura, e a pasta pode já estar legível de
            // novo. Antes, o botão abria o seletor de pasta com o rótulo
            // de tentar de novo — recuperação errada.
            onRetry = onRescan,
        )
    }
}

@Preview(name = "Biblioteca — card", widthDp = 390, heightDp = 844)
@Preview(name = "Dark", uiMode = Configuration.UI_MODE_NIGHT_YES, widthDp = 390, heightDp = 844)
@Composable
private fun GameCardPreview() {
    MdgTheme(AppSettings(themeMode = ThemeMode.DARK, dynamicColor = false)) {
        Surface {
            androidx.compose.foundation.layout.Box(Modifier.padding(MaterialTheme.spacing.xl)) {
                GameCard(
                    game = GameEntry(name = "Madagascar", relativeExe = "Game Files/Game/Game.exe"),
                    favorite = true,
                    onClick = {},
                )
            }
        }
    }
}
