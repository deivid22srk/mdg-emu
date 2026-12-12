package com.mdgemu.ui.screens

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ArrowBack
import androidx.compose.material.icons.filled.FileUpload
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.mdgemu.AppViewModel
import com.mdgemu.R
import com.mdgemu.data.ControlMode
import com.mdgemu.data.ControlProfile
import com.mdgemu.data.defaultProfileFor
import com.mdgemu.data.isDefaultControlProfileId
import com.mdgemu.ui.theme.spacing
import kotlinx.coroutines.launch

/**
 * Tela de perfis de controles (frente 2): lista de perfis nomeados no
 * estilo Winlator — criar (nome + modo + a partir do padrão ou de um
 * existente), duplicar, renomear, apagar, importar/exportar via SAF e
 * definir o ativo por jogo ou global. Tocar num perfil abre o editor
 * ([onOpenEditor] → rota `controlEditor/{profileId}`, tela cheia da
 * frente 3).
 *
 * O editor embutido no drawer morreu: esta é a única entrada para os
 * perfis (daqui e de [ControlsScreen]). Os padrões (um por modo) sempre
 * existem e nunca são apagados/renomeados/exportados; apagar o ativo
 * volta ao padrão do modo. O overlay ainda lê KeyboardLayout/GamepadLayout
 * — a frente 4 liga o perfil ativo ao overlay.
 *
 * Visual: lista simples com divisórias, sem excesso de card, só tokens
 * do tema, nenhum token novo.
 */
@Composable
fun ControlProfilesScreen(
    viewModel: AppViewModel,
    onBack: () -> Unit,
    onOpenEditor: (String) -> Unit,
) {
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    val profiles by viewModel.controlProfiles.collectAsStateWithLifecycle()
    val game = viewModel.selectedGame
    val gameKey = game?.key
    val activeFlow = remember(gameKey) { viewModel.activeProfileFor(gameKey) }
    val activeProfile by activeFlow.collectAsStateWithLifecycle()
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val snackbarHostState = remember { SnackbarHostState() }
    var exportPending by remember { mutableStateOf<ControlProfile?>(null) }

    val importError = stringResource(R.string.profiles_import_error)
    val imported = stringResource(R.string.profiles_imported)
    val exported = stringResource(R.string.profiles_exported)
    val exportError = stringResource(R.string.profiles_export_error)

    val importLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocument(),
    ) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            val ok = runCatching {
                context.contentResolver.openInputStream(uri)?.bufferedReader()
                    ?.use { it.readText() }?.let { viewModel.importProfile(it) }
                    ?: false
            }.getOrDefault(false)
            snackbarHostState.showSnackbar(if (ok) imported else importError)
        }
    }
    val exportLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.CreateDocument("application/json"),
    ) { uri ->
        val pending = exportPending
        exportPending = null
        if (uri == null || pending == null) return@rememberLauncherForActivityResult
        scope.launch {
            val ok = runCatching {
                val json = viewModel.exportProfile(pending.id) ?: return@runCatching false
                context.contentResolver.openOutputStream(uri)?.use { out ->
                    out.write(json.toByteArray(Charsets.UTF_8))
                } != null
            }.getOrDefault(false)
            snackbarHostState.showSnackbar(if (ok) exported else exportError)
        }
    }

    Scaffold(
        contentWindowInsets = WindowInsets(0, 0, 0, 0),
        snackbarHost = { SnackbarHost(snackbarHostState) },
        topBar = {
            TopAppBar(
                title = {
                    Text(
                        stringResource(R.string.profiles_title),
                        modifier = Modifier.semantics { heading() },
                    )
                },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(
                            Icons.Filled.ArrowBack,
                            contentDescription = stringResource(R.string.action_back),
                        )
                    }
                },
                actions = {
                    IconButton(onClick = { importLauncher.launch(arrayOf("application/json")) }) {
                        Icon(
                            Icons.Filled.FileUpload,
                            contentDescription = stringResource(R.string.profiles_import),
                        )
                    }
                },
            )
        },
        // O FAB (criar perfil) vive no conteúdo: o diálogo de criar é
        // estado dele, e o teste de Compose o alcança sem ViewModel.
    ) { inner ->
        // O conteúdo recebe o estado e os callbacks; o FAB e os diálogos
        // vivem nele para o teste de Compose alcançar tudo sem ViewModel.
        ControlProfilesContent(
            profiles = profiles,
            activeProfileId = activeProfile?.id,
            activeByMode = settings.activeControlProfileByMode,
            activeByGame = settings.controlProfileByGame,
            gameKey = gameKey,
            gameName = game?.name,
            onOpenEditor = onOpenEditor,
            onCreate = { name, mode, source -> viewModel.createProfile(name, mode, source) },
            onDuplicate = viewModel::duplicateProfile,
            onRename = viewModel::renameProfile,
            onDelete = viewModel::deleteProfile,
            onUseForGame = { id -> viewModel.setActiveProfile(id, gameKey) },
            onUseGlobal = { id -> viewModel.setActiveProfile(id, null) },
            onClearGame = { if (gameKey != null) viewModel.clearGameActiveProfile(gameKey) },
            onExportClick = { profile ->
                exportPending = profile
                exportLauncher.launch(
                    profile.name.replace('/', '-').ifBlank { "perfil" } + ".json",
                )
            },
            modifier = Modifier.padding(inner),
        )
    }
}

/** Rótulo falado/visível de um modo de controle. */
@Composable
internal fun controlModeLabel(mode: ControlMode): String = when (mode) {
    ControlMode.GAMEPAD -> stringResource(R.string.profiles_mode_gamepad)
    ControlMode.KEYBOARD -> stringResource(R.string.profiles_mode_keyboard)
    ControlMode.KEYBOARD_AS_GAMEPAD -> stringResource(R.string.profiles_mode_keyboard_as_gamepad)
}

/**
 * Conteúdo sem ViewModel (puro estado + callbacks), para o teste de
 * Compose cobrir lista, diálogos e menus sem DataStore.
 *
 * [activeProfileId] é o ativo resolvido para o jogo (ou o global, sem
 * jogo); os selos usam [activeByGame]/[activeByMode] para distinguir
 * "ativo neste jogo" de "ativo (global)".
 */
@Composable
fun ControlProfilesContent(
    profiles: List<ControlProfile>,
    activeProfileId: String?,
    activeByMode: Map<ControlMode, String>,
    activeByGame: Map<String, String>,
    gameKey: String?,
    gameName: String?,
    onOpenEditor: (String) -> Unit,
    onCreate: (String, ControlMode, ControlProfile?) -> Unit,
    onDuplicate: (String) -> Unit,
    onRename: (String, String) -> Unit,
    onDelete: (String) -> Unit,
    onUseForGame: (String) -> Unit,
    onUseGlobal: (String) -> Unit,
    onClearGame: () -> Unit,
    onExportClick: (ControlProfile) -> Unit,
    modifier: Modifier = Modifier,
) {
    var createOpen by remember { mutableStateOf(false) }
    var renameTarget by remember { mutableStateOf<ControlProfile?>(null) }
    var deleteTarget by remember { mutableStateOf<ControlProfile?>(null) }
    var menuFor by remember { mutableStateOf<String?>(null) }

    Box(modifier.fillMaxSize()) {
        LazyColumn(Modifier.fillMaxSize()) {
            item {
                Column(Modifier.padding(MaterialTheme.spacing.xl)) {
                    Text(
                        text = stringResource(R.string.profiles_subtitle),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Spacer(Modifier.height(MaterialTheme.spacing.md))
                    if (gameName != null) {
                        Text(
                            text = stringResource(R.string.profiles_for_game, gameName),
                            style = MaterialTheme.typography.titleSmall,
                        )
                        val perGameActive = gameKey?.let { activeByGame[it] }
                        if (perGameActive != null) {
                            TextButton(onClick = onClearGame) {
                                Text(stringResource(R.string.profiles_clear_game))
                            }
                        }
                    } else {
                        Text(
                            text = stringResource(R.string.profiles_global_scope),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
            // Só o padrão: o empty state explica e convida a criar — a
            // lista em si continua visível (o padrão é o ativo).
            if (profiles.size <= 1) {
                item {
                    Column(
                        Modifier
                            .fillMaxWidth()
                            .padding(MaterialTheme.spacing.xl),
                        verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
                    ) {
                        Text(
                            text = stringResource(R.string.profiles_empty_title),
                            style = MaterialTheme.typography.titleMedium,
                        )
                        Text(
                            text = stringResource(R.string.profiles_empty_body),
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
            items(profiles, key = { it.id }) { profile ->
                val isDefault = isDefaultControlProfileId(profile.id)
                val badge = when {
                    gameKey != null && activeByGame[gameKey] == profile.id ->
                        stringResource(R.string.profiles_active_game)
                    activeByMode[profile.mode] == profile.id ->
                        stringResource(R.string.profiles_active_global)
                    isDefault -> stringResource(R.string.profiles_default_badge)
                    else -> null
                }
                val isActiveHere = profile.id == activeProfileId
                ProfileRow(
                    profile = profile,
                    badge = badge,
                    isActiveHere = isActiveHere,
                    menuOpen = menuFor == profile.id,
                    onMenuOpen = { menuFor = profile.id },
                    onMenuClose = { menuFor = null },
                    onOpenEditor = { onOpenEditor(profile.id) },
                    onDuplicate = {
                        menuFor = null
                        onDuplicate(profile.id)
                    },
                    onRename = {
                        menuFor = null
                        renameTarget = profile
                    },
                    onDelete = {
                        menuFor = null
                        deleteTarget = profile
                    },
                    onExport = {
                        menuFor = null
                        onExportClick(profile)
                    },
                    onUseForGame = if (gameKey != null && activeByGame[gameKey] != profile.id) {
                        { menuFor = null; onUseForGame(profile.id) }
                    } else {
                        null
                    },
                    onUseGlobal = if (activeByMode[profile.mode] != profile.id) {
                        { menuFor = null; onUseGlobal(profile.id) }
                    } else {
                        null
                    },
                )
            }
            item { Spacer(Modifier.height(MaterialTheme.spacing.sectionLg)) }
        }
        FloatingActionButton(
            onClick = { createOpen = true },
            modifier = Modifier
                .align(Alignment.BottomEnd)
                .padding(MaterialTheme.spacing.xl),
        ) {
            Icon(Icons.Filled.Add, contentDescription = stringResource(R.string.profiles_create))
        }
    }

    if (createOpen) {
        CreateProfileDialog(
            profiles = profiles,
            onDismiss = { createOpen = false },
            onConfirm = { name, mode, source ->
                createOpen = false
                onCreate(name, mode, source)
            },
        )
    }
    renameTarget?.let { target ->
        RenameProfileDialog(
            profile = target,
            onDismiss = { renameTarget = null },
            onConfirm = { name ->
                renameTarget = null
                onRename(target.id, name)
            },
        )
    }
    deleteTarget?.let { target ->
        AlertDialog(
            onDismissRequest = { deleteTarget = null },
            title = { Text(stringResource(R.string.profiles_delete_title)) },
            text = { Text(stringResource(R.string.profiles_delete_body, target.name)) },
            confirmButton = {
                TextButton(onClick = {
                    deleteTarget = null
                    onDelete(target.id)
                }) {
                    Text(stringResource(R.string.profiles_delete))
                }
            },
            dismissButton = {
                TextButton(onClick = { deleteTarget = null }) {
                    Text(stringResource(R.string.action_cancel))
                }
            },
        )
    }
}

/**
 * Uma fileira da lista: tocar abre o editor; o menu (⋮) traz editar,
 * usar (neste jogo/global), duplicar, renomear, exportar e apagar. O
 * TalkBack lê nome + modo + nº de elementos + selo, e duplicar/apagar
 * também existem como ações personalizadas da fileira (sem abrir o menu).
 */
@Composable
private fun ProfileRow(
    profile: ControlProfile,
    badge: String?,
    isActiveHere: Boolean,
    menuOpen: Boolean,
    onMenuOpen: () -> Unit,
    onMenuClose: () -> Unit,
    onOpenEditor: () -> Unit,
    onDuplicate: () -> Unit,
    onRename: () -> Unit,
    onDelete: () -> Unit,
    onExport: () -> Unit,
    onUseForGame: (() -> Unit)?,
    onUseGlobal: (() -> Unit)?,
) {
    val modeLabel = controlModeLabel(profile.mode)
    val elementsText = pluralStringResource(
        R.plurals.profiles_elements,
        profile.elements.size,
        profile.elements.size,
    )
    val duplicateLabel = stringResource(R.string.profiles_duplicate)
    val deleteLabel = stringResource(R.string.profiles_delete)
    val editLabel = stringResource(R.string.profiles_edit)
    val isDefault = isDefaultControlProfileId(profile.id)
    val rowDescription = buildString {
        append(profile.name)
        append(", ")
        append(modeLabel)
        append(", ")
        append(elementsText)
        if (badge != null) {
            append(", ")
            append(badge)
        }
    }
    ListItem(
        headlineContent = {
            Text(
                text = profile.name,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        },
        supportingContent = {
            Text(
                text = "$modeLabel · $elementsText",
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        },
        trailingContent = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (badge != null) {
                    Text(
                        text = badge,
                        style = MaterialTheme.typography.labelMedium,
                        color = if (isActiveHere) {
                            MaterialTheme.colorScheme.primary
                        } else {
                            MaterialTheme.colorScheme.onSurfaceVariant
                        },
                    )
                }
                Box {
                    IconButton(onClick = onMenuOpen) {
                        Icon(
                            Icons.Filled.MoreVert,
                            contentDescription = stringResource(
                                R.string.action_more,
                            ),
                        )
                    }
                    DropdownMenu(expanded = menuOpen, onDismissRequest = onMenuClose) {
                        DropdownMenuItem(
                            text = { Text(editLabel) },
                            onClick = onOpenEditor,
                        )
                        onUseForGame?.let { action ->
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.profiles_use_for_game)) },
                                onClick = action,
                            )
                        }
                        onUseGlobal?.let { action ->
                            DropdownMenuItem(
                                text = {
                                    Text(
                                        stringResource(
                                            R.string.profiles_use_global_for_mode,
                                            modeLabel,
                                        ),
                                    )
                                },
                                onClick = action,
                            )
                        }
                        DropdownMenuItem(
                            text = { Text(duplicateLabel) },
                            onClick = onDuplicate,
                        )
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.profiles_rename)) },
                            onClick = onRename,
                            enabled = !isDefault,
                        )
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.profiles_export)) },
                            onClick = onExport,
                            enabled = !isDefault,
                        )
                        DropdownMenuItem(
                            text = { Text(deleteLabel) },
                            onClick = onDelete,
                            enabled = !isDefault,
                        )
                    }
                }
            }
        },
        modifier = Modifier
            .fillMaxWidth()
            // Sem altura mínima explícita: o ListItem de duas linhas do M3
            // já tem altura mínima própria, acima do piso de 48dp.
            .semantics {
                // O TalkBack lê a fileira como um elemento só (nome, modo,
                // nº de elementos e selo); os textos internos continuam
                // navegáveis, e o botão ⋮ mantém a ação própria.
                contentDescription = rowDescription
                customActions = listOf(
                    CustomAccessibilityAction(duplicateLabel) {
                        onDuplicate()
                        true
                    },
                    CustomAccessibilityAction(deleteLabel) {
                        if (!isDefault) onDelete()
                        true
                    },
                )
            }
            .clickable(onClickLabel = editLabel) { onOpenEditor() },
    )
}

/** Diálogo de criar: nome + modo + a partir do padrão ou de um existente. */
@Composable
private fun CreateProfileDialog(
    profiles: List<ControlProfile>,
    onDismiss: () -> Unit,
    onConfirm: (String, ControlMode, ControlProfile?) -> Unit,
) {
    var name by remember { mutableStateOf("") }
    var mode by remember { mutableStateOf(ControlMode.GAMEPAD) }
    // `null` = a partir do padrão do modo (os elementos do padrão);
    // senão, o perfil base escolhido.
    var sourceId by remember { mutableStateOf<String?>(null) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.profiles_create_title)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md)) {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text(stringResource(R.string.profiles_name_label)) },
                    placeholder = { Text(stringResource(R.string.profiles_name_hint)) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Text(
                    text = stringResource(R.string.profiles_mode_label),
                    style = MaterialTheme.typography.labelLarge,
                    modifier = Modifier.semantics { heading() },
                )
                Column(Modifier.selectableGroup()) {
                    ControlMode.entries.forEach { option ->
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = MaterialTheme.spacing.sectionMd)
                                // Funde rótulo + botão de rádio no item:
                                // o TalkBack lê "Gamepad, selecionado" e
                                // o toque no texto seleciona.
                                .semantics(mergeDescendants = true) {}
                                .selectable(
                                    selected = mode == option,
                                    onClick = { mode = option },
                                ),
                        ) {
                            RadioButton(
                                selected = mode == option,
                                onClick = null,
                            )
                            Text(controlModeLabel(option))
                        }
                    }
                }
                Text(
                    text = stringResource(R.string.profiles_from_label),
                    style = MaterialTheme.typography.labelLarge,
                    modifier = Modifier.semantics { heading() },
                )
                Column(Modifier.selectableGroup()) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = MaterialTheme.spacing.sectionMd)
                            .semantics(mergeDescendants = true) {}
                            .selectable(
                                selected = sourceId == null,
                                onClick = { sourceId = null },
                            ),
                    ) {
                        RadioButton(selected = sourceId == null, onClick = null)
                        Text(stringResource(R.string.profiles_from_default))
                    }
                    profiles.filterNot { isDefaultControlProfileId(it.id) }.forEach { base ->
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = MaterialTheme.spacing.sectionMd)
                                .semantics(mergeDescendants = true) {}
                                .selectable(
                                    selected = sourceId == base.id,
                                    onClick = { sourceId = base.id },
                                ),
                        ) {
                            RadioButton(selected = sourceId == base.id, onClick = null)
                            Text(
                                text = "${base.name} (${controlModeLabel(base.mode)})",
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = name.isNotBlank(),
                onClick = {
                    onConfirm(
                        name.trim(),
                        mode,
                        sourceId?.let { id -> profiles.firstOrNull { it.id == id } }
                            ?: defaultProfileFor(mode),
                    )
                },
            ) {
                Text(stringResource(R.string.profiles_create))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(stringResource(R.string.action_cancel))
            }
        },
    )
}

/** Diálogo de renomear: o nome atual já vem preenchido. */
@Composable
private fun RenameProfileDialog(
    profile: ControlProfile,
    onDismiss: () -> Unit,
    onConfirm: (String) -> Unit,
) {
    var name by remember(profile.id) { mutableStateOf(profile.name) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.profiles_rename_title)) },
        text = {
            OutlinedTextField(
                value = name,
                onValueChange = { name = it },
                label = { Text(stringResource(R.string.profiles_name_label)) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
        },
        confirmButton = {
            TextButton(
                enabled = name.isNotBlank() && name.trim() != profile.name,
                onClick = { onConfirm(name.trim()) },
            ) {
                Text(stringResource(R.string.profiles_rename))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(stringResource(R.string.action_cancel))
            }
        },
    )
}

// --- Placeholders da frente 3 (rotas declaradas; telas chegam lá) -----------

/**
 * PLACEHOLDER — frente 3 (`ui/control-editor-winlator-canvas`).
 * Destino `controlEditor/{profileId}`: o editor de tela cheia (canvas de
 * arrastar + propriedades do elemento). Existe só para a rota ser
 * navegável a partir da lista; a frente 3 substitui o corpo.
 */
@Composable
fun ControlEditorPlaceholderScreen(
    profileId: String,
    profileName: String?,
    onBack: () -> Unit,
) {
    Scaffold(
        contentWindowInsets = WindowInsets(0, 0, 0, 0),
        topBar = {
            TopAppBar(
                title = { Text(profileName ?: profileId) },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(
                            Icons.Filled.ArrowBack,
                            contentDescription = stringResource(R.string.action_back),
                        )
                    }
                },
            )
        },
    ) { inner ->
        Box(
            Modifier.fillMaxSize().padding(inner).padding(MaterialTheme.spacing.xl),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = stringResource(
                    R.string.profiles_editor_placeholder_body,
                    profileName ?: profileId,
                ),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/**
 * PLACEHOLDER — frente 3 (`ui/control-editor-winlator-canvas`).
 * Destino `controlElement/{profileId}/{elementId}`: a tela de um elemento
 * (propriedades, ligações). Existe só para a rota ser navegável; a frente
 * 3 liga os toques do canvas a ela e substitui o corpo.
 */
@Composable
fun ControlElementPlaceholderScreen(
    profileId: String,
    elementId: String,
    onBack: () -> Unit,
) {
    Scaffold(
        contentWindowInsets = WindowInsets(0, 0, 0, 0),
        topBar = {
            TopAppBar(
                title = { Text(elementId) },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(
                            Icons.Filled.ArrowBack,
                            contentDescription = stringResource(R.string.action_back),
                        )
                    }
                },
            )
        },
    ) { inner ->
        Box(
            Modifier.fillMaxSize().padding(inner).padding(MaterialTheme.spacing.xl),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = stringResource(
                    R.string.profiles_element_placeholder_body,
                    elementId,
                    profileId,
                ),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}
