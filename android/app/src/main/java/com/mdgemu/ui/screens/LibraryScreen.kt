@file:OptIn(
    androidx.compose.material3.ExperimentalMaterial3Api::class,
    androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class,
)

// Tela Biblioteca — vitrine do app. O esqueleto vem de ui/layout:
// MdgScreenScaffold (barra hero com subtítulo que colapsa com o scroll) e
// SectionHeader (o grupo é anunciado fora do card). O conteúdo é um
// LazyVerticalGrid cujas seções são itens de linha inteira: busca/filtros →
// aviso de núcleo ausente →
// "Continuar jogando" (carrossel) → "Para instalar" (linhas com ações à
// direita) → "Todos os jogos" (grade adaptativa). Nenhum valor de
// espaçamento/cor/forma vive aqui: tudo vem dos tokens, conforme
// DESIGN_RULES.md.

package com.mdgemu.ui.screens

import android.content.res.Configuration
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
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
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.core.net.toUri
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
import com.mdgemu.ui.layout.MdgScreenScaffold
import com.mdgemu.ui.layout.SectionHeader
import com.mdgemu.ui.layout.mdgContentWidth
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

    // O subtítulo acompanha o estado da biblioteca: contagem quando pronta,
    // varredura enquanto carrega, dica antes da primeira leitura.
    val subtitle = when (val state = library) {
        is LibraryState.Ready -> pluralStringResource(
            R.plurals.library_count,
            state.games.size,
            state.games.size,
        )
        is LibraryState.Loading -> stringResource(R.string.library_scanning)
        else -> stringResource(R.string.library_subtitle)
    }

    MdgScreenScaffold(
        title = stringResource(R.string.library_title),
        subtitle = subtitle,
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
        snackbarHostState = snackbar,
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
                        pickFolder(settings.gameFolderUri?.toUri())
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
        // A grade é o esqueleto do conteúdo (padrão da rodada 3, mantido):
        // seções viram itens de linha inteira (GridItemSpan(maxLineSpan)) e os
        // jogos seguem LAZY — a variante "coluna + verticalScroll com grade
        // não-lazy" composaria tudo de uma vez e decodificaria todas as capas
        // (regressão de performance em biblioteca grande; achado C1-04 do
        // crítico na rodada 4).
        Box(
            modifier = Modifier
                .fillMaxSize()
                .padding(inner)
                .nestedScroll(scrollBehavior.nestedScrollConnection),
            contentAlignment = Alignment.TopCenter,
        ) {
            LazyVerticalGrid(
                columns = GridCells.Adaptive(minSize = if (wide) 190.dp else 154.dp),
                // Mínimos de célula do grid adaptativo (154/190dp) — exceção
                // documentada em DESIGN_RULES.md.
                modifier = Modifier.mdgContentWidth(),
                contentPadding = PaddingValues(
                    start = MaterialTheme.spacing.xl,
                    end = MaterialTheme.spacing.xl,
                    // Topo curto (lg) para não criar zona morta sob a barra;
                    // sectionXl é a folga INFERIOR (acima de barra/FAB).
                    top = MaterialTheme.spacing.lg,
                    bottom = MaterialTheme.spacing.sectionXl,
                ),
                horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
                verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.lg),
            ) {
                item(key = "search", span = { GridItemSpan(maxLineSpan) }) {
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
                    item(key = "banner", span = { GridItemSpan(maxLineSpan) }) {
                        NativeMissingBanner()
                    }
                }

                if (recents.isNotEmpty() && query.isBlank() && !favoritesOnly) {
                    item(key = "continue_header", span = { GridItemSpan(maxLineSpan) }) {
                        SectionHeader(title = stringResource(R.string.library_continue_playing))
                    }
                    item(key = "continue", span = { GridItemSpan(maxLineSpan) }) {
                        RecentCarousel(games = recents, onOpenGame = onOpenGame)
                    }
                }

                when (val state = library) {
                    LibraryState.Idle -> item(key = "state", span = { GridItemSpan(maxLineSpan) }) {
                        EmptyState(
                            icon = Icons.Filled.Folder,
                            title = stringResource(R.string.library_empty_title),
                            body = stringResource(R.string.library_empty_body),
                            actionLabel = stringResource(R.string.action_choose_folder),
                            onAction = { pickFolder(settings.gameFolderUri?.toUri()) },
                        )
                    }
                    LibraryState.Loading -> item(key = "state", span = { GridItemSpan(maxLineSpan) }) {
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
                    is LibraryState.Empty -> item(key = "state", span = { GridItemSpan(maxLineSpan) }) {
                        EmptyState(
                            icon = Icons.Filled.FolderOpen,
                            title = stringResource(R.string.library_empty_title),
                            body = stringResource(
                                R.string.library_empty_folder,
                                state.folderLabel ?: stringResource(R.string.folders_unknown),
                            ),
                            actionLabel = stringResource(R.string.action_change_folder),
                            onAction = { pickFolder(settings.gameFolderUri?.toUri()) },
                        )
                    }
                    is LibraryState.Error -> item(key = "state", span = { GridItemSpan(maxLineSpan) }) {
                        LibraryErrorState(
                            state,
                            onChooseFolder = {
                                pickFolder(settings.gameFolderUri?.toUri())
                            },
                            onRescan = { viewModel.refreshLibrary() },
                        )
                    }
                    is LibraryState.Ready -> {
                        if (filteredInstallables.isNotEmpty()) {
                            item(key = "install_header", span = { GridItemSpan(maxLineSpan) }) {
                                SectionHeader(title = stringResource(R.string.install_section_title))
                            }
                            items(
                                filteredInstallables,
                                key = { "install_${it.key}" },
                                span = { GridItemSpan(maxLineSpan) },
                            ) { item ->
                                InstallableCard(
                                    item = item,
                                    onInstall = { viewModel.requestInstall(item) },
                                    onConvert = { onConvert(item) },
                                )
                            }
                        }
                        if (filtered.isEmpty() && filteredInstallables.isEmpty()) {
                            item(key = "no_results", span = { GridItemSpan(maxLineSpan) }) {
                                EmptyState(
                                    icon = Icons.Filled.Search,
                                    title = stringResource(R.string.library_no_results_title),
                                    body = stringResource(R.string.library_no_results_body),
                                )
                            }
                        } else if (filtered.isNotEmpty()) {
                            item(key = "all_header", span = { GridItemSpan(maxLineSpan) }) {
                                SectionHeader(title = stringResource(R.string.library_all_games))
                            }
                            items(filtered, key = { it.key }) { game ->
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
    }

    InstallDialogs(state = installState, viewModel = viewModel)
}

/**
 * Linha de um jogo para instalar: ícone à esquerda, nome (titleMedium) e
 * tipo/tamanho (bodySmall) empilhados no meio, ações à direita. Instalar é
 * só pelo botão — tocar no card não dispara instalação (toque acidental num
 * item da lista não pode custar espaço no aparelho). Para BIN/CUE e ISO há
 * também "Converter" (a conversão embute nome e capa no ISO, que depois
 * aparece na biblioteca — ZIP não converte).
 */
@Composable
private fun InstallableCard(
    item: InstallableGame,
    onInstall: () -> Unit,
    onConvert: () -> Unit,
) {
    Card(
        shape = MaterialTheme.shapes.largeIncreased,
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        ),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(MaterialTheme.spacing.lg),
            horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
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
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xs),
            ) {
                Text(
                    text = item.name,
                    style = MaterialTheme.typography.titleMedium,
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
            Column(
                horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
            ) {
                Button(onClick = onInstall) {
                    Icon(Icons.Filled.Download, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(MaterialTheme.spacing.sm))
                    Text(stringResource(R.string.install_button))
                }
                if (item.kind == InstallKind.BIN_CUE || item.kind == InstallKind.ISO) {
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

/**
 * Carrossel "Continuar jogando" (sem cabeçalho próprio: o SectionHeader da
 * seção vem do chamador). Geometria do carrossel (132/184/196dp) — exceção
 * documentada em DESIGN_RULES.md. A capa tem teto de altura (132dp): o
 * MultiBrowse expande o item principal além do preferredItemWidth, e sem o
 * teto a capa consumiria o card de 184dp inteiro, empurrando o título para
 * fora do recorte (achado C2-01 do crítico, rodada 4).
 */
@Composable
private fun RecentCarousel(games: List<GameEntry>, onOpenGame: (GameEntry) -> Unit) {
    val state = rememberCarouselState(itemCount = { games.size })
    // Geometria do carrossel: 132dp de item (exceção documentada em
    // DESIGN_RULES.md). O MESMO valor é o teto da capa: com o card de 184dp,
    // sobram ~28dp para o título de 1 linha (achado C2-01 do crítico).
    val itemWidth = 132.dp
    HorizontalMultiBrowseCarousel(
        state = state,
        preferredItemWidth = itemWidth,
        modifier = Modifier.fillMaxWidth().height(196.dp),
        itemSpacing = MaterialTheme.spacing.md,
        contentPadding = PaddingValues(horizontal = MaterialTheme.spacing.xs),
    ) { index ->
        val game = games[index]
        Card(
            onClick = { onOpenGame(game) },
            shape = MaterialTheme.shapes.largeIncreased,
            colors = CardDefaults.cardColors(
                containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
            ),
            modifier = Modifier.fillMaxWidth().height(184.dp),
        ) {
            GameCover(
                game = game,
                modifier = Modifier.fillMaxWidth().heightIn(max = itemWidth),
                aspectRatio = 1.05f,
                cornerRadius = 28,
            )
            Text(
                text = game.name,
                modifier = Modifier.padding(horizontal = MaterialTheme.spacing.lg, vertical = MaterialTheme.spacing.md),
                style = MaterialTheme.typography.titleMedium,
                // Uma linha: o bloco reservado ao título no card de 184dp
                // (184 − 132 de capa − md×2 de padding ≈ 28dp) não cabe em
                // duas linhas de titleMedium; o nome completo está no card
                // da grade (achado C1-05/C2-01 do crítico, rodada 4).
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

/**
 * Card de jogo da grade "Todos os jogos": capa no topo (mesma forma
 * largeIncreased do card) e título (titleMedium, até 2 linhas) + pasta
 * (labelMedium, onSurfaceVariant) embaixo, com padding lg (regra de
 * densidade do projeto). Card único nível, container surfaceContainerLow
 * (receita única de card do app — sem misturar elevado + outlined):
 * o relevo vem do container, não de borda nem de sombra custom.
 */
@Composable
private fun GameCard(
    game: GameEntry,
    favorite: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val favoriteState = stringResource(
        if (favorite) R.string.state_favorite_on else R.string.state_favorite_off,
    )
    // Card não-clicável + clickable no modifier: assim o semantics com
    // stateDescription entra no nó MESCLÁVEL do card (o overload Card(onClick)
    // aplica o modifier antes do clickable interno e o estado viraria um nó
    // solto no TalkBack — achado C2-02 do crítico, rodada 4). Ripple e alvo
    // de toque vêm do clickable padrão.
    Card(
        modifier = modifier
            .clickable(onClick = onClick)
            .semantics { stateDescription = favoriteState },
        shape = MaterialTheme.shapes.largeIncreased,
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        ),
    ) {
        Box {
            GameCover(game = game, modifier = Modifier.fillMaxWidth(), cornerRadius = 28)
            if (favorite) {
                Surface(
                    modifier = Modifier.align(Alignment.TopEnd).padding(MaterialTheme.spacing.sm),
                    shape = CircleShape,
                    // Decorativo: o estado "favoritado" é anunciado no card
                    // via stateDescription (acima) — repetir aqui em todo
                    // card favoritado era ruído no TalkBack.
                    color = MaterialTheme.colorScheme.primaryContainer,
                ) {
                    Icon(
                        Icons.Filled.Favorite,
                        contentDescription = null,
                        modifier = Modifier.padding(MaterialTheme.spacing.sm).size(18.dp),
                        tint = MaterialTheme.colorScheme.onPrimaryContainer,
                    )
                }
            }
        }
        Column(
            modifier = Modifier.padding(MaterialTheme.spacing.lg),
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xs),
        ) {
            Text(
                text = game.name,
                style = MaterialTheme.typography.titleMedium,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = game.relativeExe.substringBeforeLast('/')
                    .ifBlank { stringResource(R.string.folders_root) },
                style = MaterialTheme.typography.labelMedium,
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
            Box(Modifier.padding(MaterialTheme.spacing.xl)) {
                GameCard(
                    game = GameEntry(name = "Madagascar", relativeExe = "Game Files/Game/Game.exe"),
                    favorite = true,
                    onClick = {},
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
    }
}
