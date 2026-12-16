@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)

package com.mdgemu.ui.screens

import android.graphics.BitmapFactory
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ArrowBack
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Image
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.mdgemu.AppViewModel
import com.mdgemu.R
import com.mdgemu.install.ConvertState
import com.mdgemu.install.GameInstaller
import com.mdgemu.install.InstallKind
import com.mdgemu.install.IsoConverter
import com.mdgemu.ui.theme.spacing
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * Tela de conversão CUE/BIN → ISO.
 *
 * Fluxo: a biblioteca chama `viewModel.requestConvert(item)` e navega para
 * cá; a tela observa `viewModel.convertState`:
 * - [ConvertState.Editing]: nome editável, capa da galeria (preview),
 *   arquivo de saída e botão Converter;
 * - [ConvertState.Running]: progresso (fases READING/WRITING) e Cancelar;
 * - [ConvertState.Done]: sucesso + voltar para a biblioteca (o jogo já
 *   foi re-varrido e aparece com capa e nome);
 * - [ConvertState.Failed]: erro + voltar;
 * - [ConvertState.Idle]: nada para converter — volta sozinha.
 *
 * Voltar no meio da conversão pede confirmação e cancela (o conversor
 * apaga o ISO parcial), como o Cancelar; com nome/capa editados, pede
 * confirmação antes de descartar. O voltar do sistema e o botão da barra
 * passam pelo mesmo caminho — sem isso, o gesto voltava direto e a
 * conversão continuava rodando em segundo plano.
 */
@Composable
fun ConvertScreen(
    viewModel: AppViewModel,
    onBack: () -> Unit,
) {
    val convertState = viewModel.convertState

    // Sem estado de conversão (ex.: voltou e entrou de novo): volta.
    LaunchedEffect(convertState) {
        if (convertState is ConvertState.Idle) onBack()
    }

    var showCancelDialog by remember { mutableStateOf(false) }
    var showDiscardDialog by remember { mutableStateOf(false) }

    val onBackPressed: () -> Unit = {
        when (convertBackAction(convertState)) {
            ConvertBackAction.CONFIRM_CANCEL -> showCancelDialog = true
            ConvertBackAction.CONFIRM_DISCARD -> showDiscardDialog = true
            ConvertBackAction.BACK -> {
                viewModel.dismissConvertState()
                onBack()
            }
        }
    }

    // Sem isto, o gesto de voltar (e o predictive back) saía da tela sem
    // cancelar a conversão nem avisar da edição descartada.
    BackHandler(enabled = convertState !is ConvertState.Idle) {
        onBackPressed()
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.convert_title), modifier = Modifier.semantics { heading() }) },
                navigationIcon = {
                    IconButton(onClick = onBackPressed) {
                        Icon(Icons.Filled.ArrowBack, contentDescription = stringResource(R.string.action_back))
                    }
                },
            )
        },
    ) { inner ->
        when (val state = convertState) {
            is ConvertState.Editing -> ConvertEditing(
                state = state,
                coverResizing = viewModel.convertCoverResizing,
                viewModel = viewModel,
                modifier = Modifier.fillMaxSize().padding(inner),
            )
            is ConvertState.Running -> ConvertRunning(
                state = state,
                onCancel = {
                    viewModel.cancelConvert()
                    onBack()
                },
                modifier = Modifier.fillMaxSize().padding(inner),
            )
            is ConvertState.Done -> ConvertDone(
                state = state,
                onBack = onBackPressed,
                modifier = Modifier.fillMaxSize().padding(inner),
            )
            is ConvertState.Failed -> ConvertFailed(
                state = state,
                viewModel = viewModel,
                onBack = onBackPressed,
                modifier = Modifier.fillMaxSize().padding(inner),
            )
            ConvertState.Idle -> {
                // Volta via LaunchedEffect.
            }
        }
    }

    if (showCancelDialog) {
        ConfirmCancelConvertDialog(
            onConfirm = {
                showCancelDialog = false
                viewModel.cancelConvert()
                onBack()
            },
            onDismiss = { showCancelDialog = false },
        )
    }
    if (showDiscardDialog) {
        ConfirmDiscardConvertDialog(
            onConfirm = {
                showDiscardDialog = false
                viewModel.dismissConvertState()
                onBack()
            },
            onDismiss = { showDiscardDialog = false },
        )
    }
}

@Composable
private fun ConvertEditing(
    state: ConvertState.Editing,
    coverResizing: Boolean,
    viewModel: AppViewModel,
    modifier: Modifier = Modifier,
) {
    val pickCover = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocument(),
    ) { uri ->
        if (uri != null) viewModel.setConvertCover(uri)
    }

    LazyColumn(
        modifier = modifier,
        contentPadding = androidx.compose.foundation.layout.PaddingValues(
            start = MaterialTheme.spacing.xl,
            end = MaterialTheme.spacing.xl,
            top = MaterialTheme.spacing.sm,
            bottom = MaterialTheme.spacing.sectionXl,
        ),
        verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl),
    ) {
        item(key = "convert_source") {
            Column {
                Text(
                    text = state.item.name,
                    style = MaterialTheme.typography.headlineSmall,
                )
                Text(
                    text = stringResource(
                        when (state.item.kind) {
                            InstallKind.ZIP -> R.string.install_kind_zip
                            InstallKind.BIN_CUE -> R.string.install_kind_cd
                            InstallKind.ISO -> R.string.install_kind_iso
                        },
                    ) + " · " + GameInstaller.formatBytes(state.item.sizeBytes),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Text(
                    text = stringResource(R.string.convert_source_detected, state.detectedName),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        item(key = "convert_name") {
            Column {
                OutlinedTextField(
                    value = state.gameName,
                    onValueChange = { viewModel.setConvertName(it) },
                    modifier = Modifier.fillMaxWidth(),
                    singleLine = true,
                    label = { Text(stringResource(R.string.convert_name_label)) },
                    placeholder = { Text(state.detectedName) },
                )
                Spacer(Modifier.height(MaterialTheme.spacing.xs))
                Text(
                    text = stringResource(R.string.convert_name_hint),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        item(key = "convert_cover") {
            Column {
                Text(
                    text = stringResource(R.string.convert_cover_label),
                    style = MaterialTheme.typography.titleMedium,
                )
                Spacer(Modifier.height(MaterialTheme.spacing.sm))
                Row(verticalAlignment = Alignment.Top) {
                    if (state.coverUri != null) {
                        ConvertCoverPreview(
                            uri = state.coverUri,
                            modifier = Modifier.width(120.dp), // Largura do preview da capa (dimensão de componente, proporção 3:4) — não é espaçamento.
                        )
                        Spacer(Modifier.width(MaterialTheme.spacing.md))
                    }
                    Column {
                        OutlinedButton(
                            onClick = { pickCover.launch(arrayOf("image/*")) },
                            enabled = !coverResizing,
                        ) {
                            Text(stringResource(R.string.convert_cover_choose))
                        }
                        if (state.coverUri != null) {
                            Spacer(Modifier.height(MaterialTheme.spacing.sm))
                            TextButton(
                                onClick = { viewModel.setConvertCover(null) },
                                enabled = !coverResizing,
                            ) {
                                Text(stringResource(R.string.convert_cover_remove))
                            }
                        }
                        if (coverResizing) {
                            Spacer(Modifier.height(MaterialTheme.spacing.sm))
                            Text(
                                text = stringResource(R.string.convert_cover_resizing),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
                Spacer(Modifier.height(MaterialTheme.spacing.xs))
                Text(
                    text = stringResource(R.string.convert_cover_hint),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        item(key = "convert_output") {
            Column {
                Text(
                    text = stringResource(R.string.convert_output_label),
                    style = MaterialTheme.typography.titleMedium,
                )
                Spacer(Modifier.height(MaterialTheme.spacing.sm))
                Text(
                    text = state.outputIso.name,
                    style = MaterialTheme.typography.bodyMedium,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = state.outputIso.parentFile?.name
                        ?: stringResource(R.string.folders_root),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        state.error?.let { error ->
            item(key = "convert_error") {
                Text(
                    text = error,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.error,
                )
            }
        }
        item(key = "convert_action") {
            Button(
                onClick = { viewModel.confirmConvert() },
                enabled = state.gameName.isNotBlank() && !coverResizing,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(
                    stringResource(
                        if (state.item.kind == InstallKind.ISO) {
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

@Composable
private fun ConvertRunning(
    state: ConvertState.Running,
    onCancel: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val progress = state.progress
    LazyColumn(
        modifier = modifier,
        contentPadding = androidx.compose.foundation.layout.PaddingValues(
            start = MaterialTheme.spacing.xl,
            end = MaterialTheme.spacing.xl,
            top = MaterialTheme.spacing.sm,
            bottom = MaterialTheme.spacing.sectionXl,
        ),
        verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl),
    ) {
        item(key = "convert_running") {
            Column {
                Text(
                    text = stringResource(R.string.convert_running_title, state.item.name),
                    style = MaterialTheme.typography.headlineSmall,
                )
                Spacer(Modifier.height(MaterialTheme.spacing.md))
                Text(
                    text = stringResource(
                        when (progress.phase) {
                            IsoConverter.ConvertPhase.READING -> R.string.convert_phase_reading
                            IsoConverter.ConvertPhase.WRITING -> R.string.convert_phase_writing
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
                Spacer(Modifier.height(MaterialTheme.spacing.lg))
                OutlinedButton(onClick = onCancel, modifier = Modifier.fillMaxWidth()) {
                    Text(stringResource(R.string.action_cancel))
                }
            }
        }
    }
}

@Composable
private fun ConvertDone(
    state: ConvertState.Done,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    LazyColumn(
        modifier = modifier,
        contentPadding = androidx.compose.foundation.layout.PaddingValues(
            start = MaterialTheme.spacing.xl,
            end = MaterialTheme.spacing.xl,
            top = MaterialTheme.spacing.sm,
            bottom = MaterialTheme.spacing.sectionXl,
        ),
        verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl),
    ) {
        item(key = "convert_done") {
            Column {
                Icon(
                    Icons.Filled.CheckCircle,
                    contentDescription = null,
                    modifier = Modifier.size(48.dp), // Ícone de estado vazio (48dp — exceção documentada em DESIGN_RULES.md).
                    tint = MaterialTheme.colorScheme.primary,
                )
                Spacer(Modifier.height(MaterialTheme.spacing.md))
                Text(
                    text = stringResource(R.string.convert_done, state.item.name),
                    style = MaterialTheme.typography.headlineSmall,
                )
                Spacer(Modifier.height(MaterialTheme.spacing.sm))
                Text(
                    text = state.outputIso.name,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(MaterialTheme.spacing.lg))
                Button(onClick = onBack, modifier = Modifier.fillMaxWidth()) {
                    Text(stringResource(R.string.convert_back_to_library))
                }
            }
        }
    }
}

@Composable
private fun ConvertFailed(
    state: ConvertState.Failed,
    viewModel: AppViewModel,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    LazyColumn(
        modifier = modifier,
        contentPadding = androidx.compose.foundation.layout.PaddingValues(
            start = MaterialTheme.spacing.xl,
            end = MaterialTheme.spacing.xl,
            top = MaterialTheme.spacing.sm,
            bottom = MaterialTheme.spacing.sectionXl,
        ),
        verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl),
    ) {
        item(key = "convert_failed") {
            Column {
                Text(
                    text = stringResource(R.string.convert_failed_title),
                    style = MaterialTheme.typography.headlineSmall,
                )
                Spacer(Modifier.height(MaterialTheme.spacing.sm))
                Text(
                    text = state.message,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(MaterialTheme.spacing.lg))
                // Tentar de novo sem perder o trabalho: retryConvert volta
                // à edição com o nome e a capa escolhidos e recomeça.
                Button(
                    onClick = { viewModel.retryConvert() },
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(stringResource(R.string.action_retry))
                }
                Spacer(Modifier.height(MaterialTheme.spacing.sm))
                OutlinedButton(onClick = onBack, modifier = Modifier.fillMaxWidth()) {
                    Text(stringResource(R.string.action_back))
                }
            }
        }
    }
}

/** Preview da capa escolhida (decodificada fora da main thread, como o GameCover). */
@Composable
private fun ConvertCoverPreview(uri: Uri, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val bitmap by produceState<ImageBitmap?>(initialValue = null, key1 = uri) {
        value = withContext(Dispatchers.IO) {
            runCatching {
                context.contentResolver.openInputStream(uri)?.use { stream ->
                    BitmapFactory.decodeStream(stream)?.asImageBitmap()
                }
            }.getOrNull()
        }
    }
    Box(
        modifier = modifier
            .aspectRatio(3f / 4f)
            .clip(MaterialTheme.shapes.medium)
            .background(MaterialTheme.colorScheme.surfaceContainerHigh),
        contentAlignment = Alignment.Center,
    ) {
        if (bitmap != null) {
            Image(
                bitmap = bitmap!!,
                contentDescription = null,
                modifier = Modifier.fillMaxSize(),
                contentScale = ContentScale.Crop,
            )
        } else {
            Icon(
                Icons.Filled.Image,
                contentDescription = null,
                modifier = Modifier.size(24.dp), // Ícone da tabela do Material 3 (default).
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/** O que o voltar faz no estado atual da conversão (puro, ver ConvertBackActionTest). */
internal enum class ConvertBackAction {
    /** Volta direto (o estado é descartado, sem perda de trabalho). */
    BACK,

    /** Conversão em andamento: confirmar antes de cancelar de verdade. */
    CONFIRM_CANCEL,

    /** Edição com nome/capa alterados: confirmar antes de descartar. */
    CONFIRM_DISCARD,
}

/** Edição "suja": nome diferente do detectado ou capa escolhida. */
internal fun isConvertEditingDirty(
    gameName: String,
    detectedName: String,
    hasCover: Boolean,
): Boolean = gameName != detectedName || hasCover

internal fun convertBackAction(state: ConvertState): ConvertBackAction = when (state) {
    is ConvertState.Running -> ConvertBackAction.CONFIRM_CANCEL
    is ConvertState.Editing -> if (
        isConvertEditingDirty(state.gameName, state.detectedName, state.coverUri != null)
    ) {
        ConvertBackAction.CONFIRM_DISCARD
    } else {
        ConvertBackAction.BACK
    }

    else -> ConvertBackAction.BACK
}

/** Confirmação antes de cancelar a conversão em andamento. */
@Composable
internal fun ConfirmCancelConvertDialog(
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.convert_cancel_confirm_title)) },
        text = { Text(stringResource(R.string.convert_cancel_confirm_body)) },
        confirmButton = {
            Button(onClick = onConfirm) {
                Text(stringResource(R.string.convert_cancel_action))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(stringResource(R.string.action_continue))
            }
        },
    )
}

/** Confirmação antes de descartar o nome/a capa editados. */
@Composable
internal fun ConfirmDiscardConvertDialog(
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.convert_discard_confirm_title)) },
        text = { Text(stringResource(R.string.convert_discard_confirm_body)) },
        confirmButton = {
            Button(onClick = onConfirm) {
                Text(stringResource(R.string.action_discard))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(stringResource(R.string.action_continue))
            }
        },
    )
}
