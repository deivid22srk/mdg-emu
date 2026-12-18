package com.mdgemu.ui.screens

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Description
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.Share
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.core.net.toUri
import com.mdgemu.NativeBridge
import com.mdgemu.R
import com.mdgemu.data.LogStore
import com.mdgemu.data.UpdateChecker
import com.mdgemu.data.UpdateInfo
import com.mdgemu.ui.components.SectionCard
import com.mdgemu.ui.components.UpdateDialog
import com.mdgemu.ui.theme.spacing
import com.mdgemu.ui.components.SettingsDivider
import com.mdgemu.ui.components.ValueRow
import kotlinx.coroutines.launch
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

@Composable
fun AboutScreen(onBack: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val snackbar = remember { SnackbarHostState() }
    // Verificação manual de atualização: mostra o diálogo mesmo para uma
    // versão já dispensada no aviso automático.
    var availableUpdate by remember { mutableStateOf<UpdateInfo?>(null) }
    var checkingUpdate by remember { mutableStateOf(false) }
    val upToDate = stringResource(R.string.update_up_to_date)
    val checkFailed = stringResource(R.string.update_check_failed)
    val lines by LogStore.lines.collectAsStateWithLifecycle()
    val versionName = remember(context) {
        runCatching {
            context.packageManager.getPackageInfo(context.packageName, 0).versionName
        }.getOrNull() ?: "?"
    }
    val nativeVersion = remember {
        if (NativeBridge.isAvailable) {
            runCatching { NativeBridge.nativeVersion() }.getOrNull()
        } else {
            null
        }
    }
    val exported = stringResource(R.string.about_export_success)
    val exportFailed = stringResource(R.string.about_export_error)
    val copied = stringResource(R.string.about_copy_success)
    val copyFailed = stringResource(R.string.about_copy_error)
    val exportLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.CreateDocument("text/plain"),
    ) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        val ok = runCatching {
            context.contentResolver.openOutputStream(uri)?.use { out ->
                out.write(logSnapshot(context, versionName, nativeVersion).toByteArray())
            } ?: error("sem stream")
        }.isSuccess
        scope.launch {
            snackbar.showSnackbar(if (ok) exported else exportFailed)
        }
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.about_title), modifier = Modifier.semantics { heading() }) },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = stringResource(R.string.action_back))
                    }
                },
            )
        },
        snackbarHost = { SnackbarHost(snackbar) },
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
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl),
        ) {
            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = MaterialTheme.shapes.extraLarge,
                color = MaterialTheme.colorScheme.primaryContainer,
                contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
            ) {
                Column(Modifier.padding(MaterialTheme.spacing.xl)) {
                    Text(
                        text = stringResource(R.string.app_name),
                        style = MaterialTheme.typography.headlineMedium,
                    )
                    Text(
                        text = stringResource(R.string.app_tagline),
                        style = MaterialTheme.typography.bodyMedium,
                    )
                    Spacer(Modifier.height(MaterialTheme.spacing.md))
                    Text(
                        text = stringResource(R.string.about_version, versionName),
                        style = MaterialTheme.typography.labelLarge,
                    )
                }
            }

            SectionCard(title = stringResource(R.string.about_build)) {
                ValueRow(
                    // Mesma chave da linha 156: "Versão %1$s" precisa do
                    // argumento — sem ele mostrava o placeholder cru no
                    // grupo Build (achado V-02 do crítico, rodada 5).
                    title = stringResource(R.string.about_version, versionName),
                    value = versionName,
                )
                SettingsDivider()
                ValueRow(
                    title = stringResource(R.string.about_native),
                    value = nativeVersion ?: stringResource(R.string.about_native_missing),
                    summary = stringResource(R.string.about_native_summary),
                )
                SettingsDivider()
                ValueRow(
                    title = stringResource(R.string.about_abis),
                    value = Build.SUPPORTED_ABIS.joinToString(),
                    summary = stringResource(R.string.about_device, Build.MANUFACTURER, Build.MODEL),
                )
                SettingsDivider()
                ValueRow(
                    title = stringResource(R.string.about_android),
                    value = stringResource(R.string.about_api_level, Build.VERSION.SDK_INT),
                    summary = Build.VERSION.RELEASE,
                )
            }

            SectionCard(title = stringResource(R.string.about_core_caps)) {
                Column(Modifier.padding(MaterialTheme.spacing.xl)) {
                    Text(
                        text = stringResource(R.string.about_core_caps_body),
                        style = MaterialTheme.typography.bodyMedium,
                    )
                    Spacer(Modifier.height(MaterialTheme.spacing.md))
                    Text(
                        text = stringResource(R.string.about_limitations_body),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }

            SectionCard(title = stringResource(R.string.about_licenses)) {
                Column(Modifier.padding(MaterialTheme.spacing.xl)) {
                    Text(
                        text = stringResource(R.string.about_licenses_body),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }

            SectionCard(title = stringResource(R.string.about_logs)) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(MaterialTheme.spacing.xl),
                    horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
                ) {
                    Button(
                        onClick = {
                            val stamp = SimpleDateFormat("yyyyMMdd-HHmmss", Locale.US)
                                .format(Date())
                            exportLauncher.launch("mdg-emu-log-$stamp.txt")
                        },
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(Icons.Filled.Download, contentDescription = null)
                        Spacer(Modifier.width(MaterialTheme.spacing.sm))
                        Text(stringResource(R.string.about_export_logs))
                    }
                    FilledTonalButton(
                        onClick = {
                            // Antes, mostrava "Log exportado." ao copiar —
                            // e mostrava sucesso mesmo sem clipboard (nada
                            // era copiado).
                            val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE)
                                as? ClipboardManager
                            val ok = clipboard?.let {
                                it.setPrimaryClip(
                                    ClipData.newPlainText(
                                        "MDG Emu logs",
                                        logSnapshot(context, versionName, nativeVersion),
                                    ),
                                )
                                true
                            } ?: false
                            scope.launch { snackbar.showSnackbar(if (ok) copied else copyFailed) }
                        },
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(Icons.Filled.Share, contentDescription = null)
                        Spacer(Modifier.width(MaterialTheme.spacing.sm))
                        Text(stringResource(R.string.about_copy_logs))
                    }
                }
                SettingsDivider()
                if (lines.isEmpty()) {
                    Text(
                        text = stringResource(R.string.about_logs_empty),
                        modifier = Modifier.padding(MaterialTheme.spacing.xl),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                } else {
                    SelectionContainer {
                        Text(
                            text = LogStore.summary(),
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(MaterialTheme.spacing.lg),
                            style = MaterialTheme.typography.bodySmall,
                            fontFamily = FontFamily.Monospace,
                        )
                    }
                }
            }

            SectionCard(title = stringResource(R.string.about_source)) {
                Column(Modifier.padding(MaterialTheme.spacing.xl)) {
                    Text(
                        text = stringResource(R.string.about_source_body),
                        style = MaterialTheme.typography.bodyMedium,
                    )
                    Spacer(Modifier.height(MaterialTheme.spacing.md))
                    FilledTonalButton(
                        onClick = {
                            runCatching {
                                context.startActivity(
                                    Intent(
                                        Intent.ACTION_VIEW,
                                        "https://github.com/deivid22srk/mdg-emu".toUri(),
                                    ),
                                )
                            }
                        },
                    ) {
                        Icon(Icons.Filled.Description, contentDescription = null)
                        Spacer(Modifier.width(MaterialTheme.spacing.sm))
                        Text(stringResource(R.string.about_open_source))
                    }
                    Spacer(Modifier.height(MaterialTheme.spacing.md))
                    FilledTonalButton(
                        enabled = !checkingUpdate,
                        onClick = {
                            checkingUpdate = true
                            scope.launch {
                                val json = UpdateChecker.fetchReleasesJson()
                                checkingUpdate = false
                                when {
                                    json == null -> snackbar.showSnackbar(checkFailed)
                                    else -> {
                                        val update = UpdateChecker.pickUpdate(json, versionName)
                                        if (update != null) {
                                            availableUpdate = update
                                        } else {
                                            snackbar.showSnackbar(upToDate)
                                        }
                                    }
                                }
                            }
                        },
                    ) {
                        Icon(Icons.Filled.Download, contentDescription = null)
                        Spacer(Modifier.width(MaterialTheme.spacing.sm))
                        Text(stringResource(R.string.update_check))
                    }
                }
            }

            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = MaterialTheme.shapes.large,
                color = MaterialTheme.colorScheme.surfaceContainerLow,
            ) {
                Row(Modifier.padding(MaterialTheme.spacing.lg)) {
                    Icon(Icons.Filled.Info, contentDescription = null)
                    Spacer(Modifier.width(MaterialTheme.spacing.lg))
                    Column {
                        Text(
                            text = stringResource(R.string.about_privacy_title),
                            style = MaterialTheme.typography.titleSmall,
                        )
                        Text(
                            text = stringResource(R.string.about_privacy_body),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
            Spacer(Modifier.height(MaterialTheme.spacing.sectionLg))
        }
    }

    availableUpdate?.let { update ->
        UpdateDialog(update = update, onDismiss = { availableUpdate = null })
    }
}

private fun logSnapshot(
    context: Context,
    versionName: String,
    nativeVersion: String?,
): String = buildString {
    appendLine("MDG Emu $versionName")
    appendLine("Pacote: ${context.packageName}")
    appendLine("Android: API ${Build.VERSION.SDK_INT} (${Build.VERSION.RELEASE})")
    appendLine("ABIs: ${Build.SUPPORTED_ABIS.joinToString()}")
    appendLine("Núcleo: ${nativeVersion ?: "ausente"}")
    appendLine("Nativo carregado: ${NativeBridge.isAvailable}")
    appendLine("--- resumo ---")
    appendLine(LogStore.summary())
    appendLine("--- logs (completo) ---")
    appendLine(LogStore.snapshot())
    appendLine("--- diagnóstico nativo (completo) ---")
    appendLine(
        if (NativeBridge.isAvailable) {
            runCatching { NativeBridge.nativeDiagLog() }.getOrDefault("")
        } else {
            ""
        },
    )
}
