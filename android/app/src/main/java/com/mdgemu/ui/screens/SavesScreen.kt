package com.mdgemu.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.Save
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.rememberTopAppBarState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import com.mdgemu.AppViewModel
import com.mdgemu.R
import com.mdgemu.SAVE_SLOT_COUNT
import com.mdgemu.SaveSlotInfo
import com.mdgemu.deleteSaveSlot
import com.mdgemu.readSaveSlots
import com.mdgemu.ui.components.EmptyState
import com.mdgemu.ui.components.SaveSlotCard
import com.mdgemu.ui.layout.MdgContentColumn
import com.mdgemu.ui.layout.MdgScreenScaffold
import com.mdgemu.ui.theme.spacing

@Composable
fun SavesScreen(
    viewModel: AppViewModel,
    onBack: () -> Unit,
) {
    val scrollBehavior = TopAppBarDefaults.pinnedScrollBehavior(rememberTopAppBarState())
    MdgScreenScaffold(
        title = stringResource(R.string.saves_title),
        onBack = onBack,
        scrollBehavior = scrollBehavior,
    ) { inner ->
        MdgContentColumn(inner = inner, scrollBehavior = scrollBehavior) {
            val context = LocalContext.current
            val game = viewModel.selectedGame
            var refreshTick by remember { mutableIntStateOf(0) }
            var deleteSlot by remember { mutableStateOf<Int?>(null) }
            val slots = remember(game?.key, refreshTick) {
                if (game == null) emptyList<SaveSlotInfo>() else readSaveSlots(context, game)
            }
            if (game == null) {
                EmptyState(
                    icon = Icons.Filled.Save,
                    title = stringResource(R.string.saves_empty_title),
                    body = stringResource(R.string.saves_empty_body),
                )
            } else {
                val used = slots.count { it.exists }
                Text(
                    text = stringResource(R.string.saves_outside_hint),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(MaterialTheme.spacing.sm))
                Text(
                    text = stringResource(R.string.saves_usage, used, SAVE_SLOT_COUNT),
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.primary,
                )
                Spacer(Modifier.height(MaterialTheme.spacing.lg))
                Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md)) {
                    slots.forEach { slot ->
                        SaveSlotCard(
                            slot = slot,
                            enabled = true,
                            onDelete = { deleteSlot = slot.slot },
                        )
                    }
                }
            }
            Spacer(Modifier.height(MaterialTheme.spacing.xl))
            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = MaterialTheme.shapes.extraLarge,
                color = MaterialTheme.colorScheme.secondaryContainer,
                contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
            ) {
                Row(Modifier.padding(MaterialTheme.spacing.xl), verticalAlignment = Alignment.Top) {
                    Icon(Icons.Filled.Info, contentDescription = null)
                    Spacer(Modifier.width(MaterialTheme.spacing.lg))
                    Column {
                        Text(
                            text = stringResource(R.string.saves_why_title),
                            style = MaterialTheme.typography.titleSmall,
                        )
                        Text(
                            // C3-05 (rodada 7): texto longo de apoio em bodyMedium.
                            text = stringResource(R.string.saves_why_body),
                            style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                }
            }
            Spacer(Modifier.height(MaterialTheme.spacing.lg))
            deleteSlot?.let { slot ->
                val currentGame = game
                AlertDialog(
                    onDismissRequest = { deleteSlot = null },
                    title = { Text(stringResource(R.string.saves_delete_title, slot)) },
                    text = { Text(stringResource(R.string.saves_delete_body)) },
                    confirmButton = {
                        TextButton(
                            onClick = {
                                if (currentGame != null) {
                                    deleteSaveSlot(context, currentGame, slot)
                                }
                                refreshTick += 1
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
    }
}
