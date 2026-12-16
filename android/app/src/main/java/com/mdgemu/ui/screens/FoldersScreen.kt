package com.mdgemu.ui.screens

import android.net.Uri
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ArrowBack
import androidx.compose.material.icons.filled.CreateNewFolder
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.FolderOpen
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.core.net.toUri
import com.mdgemu.AppViewModel
import com.mdgemu.GameFolder
import com.mdgemu.R
import com.mdgemu.data.LibraryState
import com.mdgemu.ui.components.SectionCard
import com.mdgemu.ui.theme.spacing
import com.mdgemu.ui.components.SettingsDivider
import com.mdgemu.ui.components.ValueRow
import com.mdgemu.ui.rememberFolderPicker

@Composable
fun FoldersScreen(
    viewModel: AppViewModel,
    onBack: () -> Unit,
) {
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    val library by viewModel.library.collectAsStateWithLifecycle()
    val pickFolder = rememberFolderPicker { viewModel.onFolderChosen(it) }
    val current = settings.gameFolderUri
    // displayName faz toUri + I/O de SAF; cacheia por URI.
    val currentName = remember(current) {
        current?.let { GameFolder.displayName(it.toUri()) }
    }
    val scanning = library is LibraryState.Loading

    Scaffold(
        contentWindowInsets = WindowInsets(0, 0, 0, 0),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.folders_title), modifier = Modifier.semantics { heading() }) },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.Filled.ArrowBack, contentDescription = stringResource(R.string.action_back))
                    }
                },
            )
        },
    ) { inner ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(inner)
                // Conteúdo limitado a 840dp em telas largas (tablet) e
                // centralizado — mesmo padrão de SettingsScreen.
                .widthIn(max = 840.dp)
                .wrapContentWidth(Alignment.CenterHorizontally)
                .verticalScroll(rememberScrollState())
                .padding(MaterialTheme.spacing.xl),
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.lg),
        ) {
            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = MaterialTheme.shapes.extraLarge,
                color = MaterialTheme.colorScheme.primaryContainer,
                contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
            ) {
                Column(Modifier.padding(MaterialTheme.spacing.xl)) {
                    Text(
                        text = stringResource(R.string.folders_current),
                        style = MaterialTheme.typography.labelLarge,
                    )
                    Spacer(Modifier.height(MaterialTheme.spacing.sm))
                    Text(
                        text = currentName
                            ?: stringResource(R.string.folders_none),
                        style = MaterialTheme.typography.headlineSmall,
                    )
                    Spacer(Modifier.height(MaterialTheme.spacing.sm))
                    Text(
                        text = stringResource(R.string.folders_subtitle),
                        style = MaterialTheme.typography.bodyMedium,
                    )
                    Spacer(Modifier.height(MaterialTheme.spacing.lg))
                    Row(horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md)) {
                        Button(
                            onClick = { pickFolder(current?.toUri()) },
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Filled.CreateNewFolder, contentDescription = null)
                            Spacer(Modifier.width(MaterialTheme.spacing.sm))
                            Text(stringResource(R.string.action_change_folder))
                        }
                        FilledTonalButton(
                            onClick = { viewModel.refreshLibrary() },
                            enabled = current != null && !scanning,
                        ) {
                            // Botão só-ícone: o nome acessível é obrigatório
                            // (TalkBack); o rótulo visível ficaria apertado
                            // ao lado de "Trocar pasta".
                            Icon(
                                Icons.Filled.Refresh,
                                contentDescription = stringResource(R.string.action_rescan),
                            )
                        }
                    }
                }
            }

            if (settings.recentFolders.isNotEmpty()) {
                SectionCard(title = stringResource(R.string.folders_recent)) {
                    settings.recentFolders.forEachIndexed { index, uri ->
                        key(index, uri) {
                            val folderName = remember(uri) {
                                GameFolder.displayName(uri.toUri())
                            }
                            ValueRow(
                                title = folderName,
                                value = if (uri == current) {
                                    stringResource(R.string.folders_in_use)
                                } else {
                                    stringResource(R.string.folders_use)
                                },
                                leadingContent = { Icon(Icons.Filled.Folder, contentDescription = null) },
                                onClick = { viewModel.onFolderChosen(uri.toUri()) },
                            )
                            if (index != settings.recentFolders.lastIndex) SettingsDivider()
                        }
                    }
                }
            }

            SectionCard(title = stringResource(R.string.folders_howto)) {
                Column(Modifier.padding(MaterialTheme.spacing.xl)) {
                    Text(
                        text = stringResource(R.string.folders_howto_body),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Spacer(Modifier.height(MaterialTheme.spacing.md))
                    Text(
                        text = stringResource(R.string.folders_permission_note),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Spacer(Modifier.height(MaterialTheme.spacing.sm))
                    TextButton(onClick = { viewModel.refreshLibrary() }) {
                        Icon(Icons.Filled.FolderOpen, contentDescription = null)
                        Spacer(Modifier.width(MaterialTheme.spacing.sm))
                        Text(stringResource(R.string.action_rescan))
                    }
                }
            }
            Spacer(Modifier.height(MaterialTheme.spacing.sectionLg))
        }
    }
}
