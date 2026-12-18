package com.mdgemu.ui.components

import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Save
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import com.mdgemu.R
import com.mdgemu.SaveSlotInfo
import com.mdgemu.ui.theme.spacing
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/** Cache em memória das miniaturas decodificadas (5 slots + folga). */
private val savePreviewCache = LruCache<String, ImageBitmap>(12)

/**
 * Miniatura do save state carregada em background (sem Coil — é um PNG
 * pequeno local). A chave inclui a data do slot para uma sobrescrita
 * recarregar a imagem nova em vez de mostrar a antiga do cache.
 */
@Composable
fun SavePreviewImage(
    file: File,
    version: Long,
    modifier: Modifier = Modifier,
) {
    val key = remember(file.absolutePath, version) { "${file.absolutePath}:$version" }
    val bitmap by produceState<ImageBitmap?>(
        initialValue = savePreviewCache.get(key),
        key1 = key,
    ) {
        value = savePreviewCache.get(key) ?: withContext(Dispatchers.IO) {
            runCatching {
                if (file.isFile) {
                    BitmapFactory.decodeFile(file.absolutePath)?.asImageBitmap()
                } else {
                    null
                }
            }.getOrNull()?.also { decoded ->
                savePreviewCache.put(key, decoded)
            }
        }
    }
    val image = bitmap
    if (image != null) {
        Image(
            bitmap = image,
            contentDescription = null,
            modifier = modifier.fillMaxSize(),
            contentScale = ContentScale.Crop,
        )
    }
}

/**
 * Card de um slot de save state no estilo PPSSPP: número do slot, miniatura
 * do instante salvo, data/hora, tamanho e ações Salvar / Carregar (e apagar).
 *
 * `busyLabel` não-nulo indica operação em andamento neste slot (mostra
 * spinner e o texto); `feedback` é o resultado curto (sucesso/erro) exibido
 * abaixo do cabeçalho. `enabled = false` desabilita as ações (jogo fora de
 * Running/Paused ou outro slot ocupado).
 */
@Composable
fun SaveSlotCard(
    slot: SaveSlotInfo,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    busyLabel: String? = null,
    feedback: String? = null,
    feedbackError: Boolean = false,
    onSave: (() -> Unit)? = null,
    onLoad: (() -> Unit)? = null,
    onDelete: (() -> Unit)? = null,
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
        modifier = modifier.fillMaxWidth(),
        shape = MaterialTheme.shapes.extraLarge,
        color = if (busy) {
            MaterialTheme.colorScheme.surfaceContainerHigh
        } else {
            MaterialTheme.colorScheme.surfaceContainer
        },
    ) {
        Column(
            modifier = Modifier.padding(MaterialTheme.spacing.lg),
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.lg),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    modifier = Modifier
                        .width(MaterialTheme.spacing.sectionXl)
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
                            style = MaterialTheme.typography.labelMedium,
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
                            style = MaterialTheme.typography.titleMedium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        if (busy) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(MaterialTheme.spacing.xl),
                                color = MaterialTheme.colorScheme.primary,
                            )
                        }
                    }
                    if (slot.exists) {
                        Text(
                            text = savedAtText,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Text(
                            text = stringResource(
                                R.string.saves_slot_size,
                                slot.sizeBytes / 1024,
                            ),
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    } else {
                        Text(
                            text = stringResource(R.string.saves_slot_empty),
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
                if (onDelete != null && slot.exists) {
                    IconButton(
                        onClick = onDelete,
                        enabled = actionsEnabled,
                    ) {
                        Icon(
                            imageVector = Icons.Filled.Delete,
                            contentDescription = stringResource(R.string.saves_delete),
                            tint = if (actionsEnabled) {
                                MaterialTheme.colorScheme.error
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.38f)
                            },
                        )
                    }
                }
            }
            if (busy && busyLabel != null) {
                Text(
                    text = busyLabel,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.primary,
                )
            } else if (feedback != null) {
                Text(
                    text = feedback,
                    style = MaterialTheme.typography.bodySmall,
                    color = if (feedbackError) {
                        MaterialTheme.colorScheme.error
                    } else {
                        MaterialTheme.colorScheme.onSurfaceVariant
                    },
                )
            }
            if (onSave != null || onLoad != null) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
                ) {
                    if (onSave != null) {
                        FilledTonalButton(
                            onClick = onSave,
                            enabled = actionsEnabled,
                            modifier = Modifier
                                .weight(1f)
                                .heightIn(min = MaterialTheme.spacing.touchTarget),
                        ) {
                            Text(
                                text = stringResource(R.string.drawer_save_state),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    if (onLoad != null) {
                        OutlinedButton(
                            onClick = onLoad,
                            enabled = actionsEnabled && slot.exists,
                            modifier = Modifier
                                .weight(1f)
                                .heightIn(min = MaterialTheme.spacing.touchTarget),
                        ) {
                            Text(
                                text = stringResource(R.string.drawer_load_state),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        }
    }
}
