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
import androidx.compose.foundation.layout.padding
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
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.mdgemu.AppViewModel
import com.mdgemu.GameFolder
import com.mdgemu.R
import com.mdgemu.data.LibraryState
import com.mdgemu.ui.components.SectionCard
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
    // displayName faz Uri.parse + I/O de SAF; cacheia por URI.
    val currentName = remember(current) {
        current?.let { GameFolder.displayName(Uri.parse(it)) }
    }
    val scanning = library is LibraryState.Loading

    Scaffold(
        contentWindowInsets = WindowInsets(0, 0, 0, 0),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.folders_title)) },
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
                .verticalScroll(rememberScrollState())
                .padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = MaterialTheme.shapes.extraLarge,
                color = MaterialTheme.colorScheme.primaryContainer,
                contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
            ) {
                Column(Modifier.padding(22.dp)) {
                    Text(
                        text = stringResource(R.string.folders_current),
                        style = MaterialTheme.typography.labelLarge,
                    )
                    Spacer(Modifier.height(6.dp))
                    Text(
                        text = currentName
                            ?: stringResource(R.string.folders_none),
                        style = MaterialTheme.typography.headlineSmall,
                    )
                    Spacer(Modifier.height(8.dp))
                    Text(
                        text = stringResource(R.string.folders_subtitle),
                        style = MaterialTheme.typography.bodyMedium,
                    )
                    Spacer(Modifier.height(16.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        Button(
                            onClick = { pickFolder(current?.let(Uri::parse)) },
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Filled.CreateNewFolder, contentDescription = null)
                            Spacer(Modifier.padding(horizontal = 4.dp))
                            Text(stringResource(R.string.action_change_folder))
                        }
                        FilledTonalButton(
                            onClick = { viewModel.refreshLibrary() },
                            enabled = current != null && !scanning,
                        ) {
                            Icon(Icons.Filled.Refresh, contentDescription = null)
                        }
                    }
                }
            }

            if (settings.recentFolders.isNotEmpty()) {
                SectionCard(title = stringResource(R.string.folders_recent)) {
                    settings.recentFolders.forEachIndexed { index, uri ->
                        key(index, uri) {
                            val folderName = remember(uri) {
                                GameFolder.displayName(Uri.parse(uri))
                            }
                            ValueRow(
                                title = folderName,
                                value = if (uri == current) {
                                    stringResource(R.string.folders_in_use)
                                } else {
                                    stringResource(R.string.folders_use)
                                },
                                leadingContent = { Icon(Icons.Filled.Folder, contentDescription = null) },
                                onClick = { viewModel.onFolderChosen(Uri.parse(uri)) },
                            )
                            if (index != settings.recentFolders.lastIndex) SettingsDivider()
                        }
                    }
                }
            }

            SectionCard(title = stringResource(R.string.folders_howto)) {
                Column(Modifier.padding(20.dp)) {
                    Text(
                        text = stringResource(R.string.folders_howto_body),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Spacer(Modifier.height(12.dp))
                    Text(
                        text = stringResource(R.string.folders_permission_note),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Spacer(Modifier.height(8.dp))
                    TextButton(onClick = { viewModel.refreshLibrary() }) {
                        Icon(Icons.Filled.FolderOpen, contentDescription = null)
                        Spacer(Modifier.padding(horizontal = 4.dp))
                        Text(stringResource(R.string.action_rescan))
                    }
                }
            }
            Spacer(Modifier.height(80.dp))
        }
    }
}
