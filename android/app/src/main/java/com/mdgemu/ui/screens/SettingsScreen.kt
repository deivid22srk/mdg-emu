@file:OptIn(
    androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class,
    androidx.compose.material3.ExperimentalMaterial3Api::class,
)

package com.mdgemu.ui.screens

import android.app.LocaleManager
import android.os.Build
import android.os.LocaleList
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.BugReport
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.RestartAlt
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonGroup
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.LargeFlexibleTopAppBar
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.rememberTopAppBarState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.mdgemu.AppViewModel
import com.mdgemu.NativeBridge
import com.mdgemu.NativeConfig
import com.mdgemu.R
import com.mdgemu.data.AppSettings
import com.mdgemu.data.CpuMode
import com.mdgemu.data.Resolution
import com.mdgemu.ui.components.LabeledSlider
import com.mdgemu.ui.components.OptionPillRow
import com.mdgemu.ui.components.RestartBadge
import com.mdgemu.ui.components.SectionCard
import com.mdgemu.ui.components.SettingsDivider
import com.mdgemu.ui.components.SwitchRow
import com.mdgemu.ui.components.ValueRow

@Composable
fun SettingsScreen(
    viewModel: AppViewModel,
    onOpenAbout: () -> Unit,
    onOpenFolders: () -> Unit,
    onOpenControls: () -> Unit,
) {
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    val context = LocalContext.current
    val nativeConfig = viewModel.gameSession.nativeConfig
    var showResetDialog by remember { mutableStateOf(false) }
    var showLanguageDialog by remember { mutableStateOf(false) }
    var diagnostic by remember { mutableStateOf<String?>(null) }
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior(
        rememberTopAppBarState(),
    )

    Scaffold(
        contentWindowInsets = WindowInsets(0, 0, 0, 0),
        topBar = {
            LargeFlexibleTopAppBar(
                title = { Text(stringResource(R.string.settings_title)) },
                subtitle = { Text(stringResource(R.string.settings_subtitle)) },
                scrollBehavior = scrollBehavior,
            )
        },
    ) { inner ->
        Box(
            modifier = Modifier.fillMaxSize().padding(inner),
            contentAlignment = Alignment.TopCenter,
        ) {
        LazyColumn(
            modifier = Modifier.widthIn(max = 840.dp).fillMaxHeight(),
            contentPadding = androidx.compose.foundation.layout.PaddingValues(
                start = 20.dp,
                end = 20.dp,
                top = 8.dp,
                bottom = 96.dp,
            ),
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            item { AppearanceSection(settings, viewModel) }
            item { PerformanceSection(settings, viewModel, nativeConfig) }
            item { VideoSection(settings, viewModel) }
            item { ControlsSection(settings, viewModel, onOpenControls) }
            item { SystemSection(settings, viewModel, onOpenFolders, onOpenAbout, onLanguage = { showLanguageDialog = true }) }
            item {
                SectionCard(title = stringResource(R.string.settings_advanced)) {
                    ValueRow(
                        title = stringResource(R.string.settings_restore_defaults),
                        value = "",
                        summary = stringResource(R.string.settings_restore_summary),
                        leadingContent = { Icon(Icons.Filled.RestartAlt, contentDescription = null) },
                        onClick = { showResetDialog = true },
                    )
                    SettingsDivider()
                    ValueRow(
                        title = stringResource(R.string.about_logs),
                        value = stringResource(R.string.about_open),
                        summary = stringResource(R.string.about_logs_summary),
                        leadingContent = { Icon(Icons.Filled.BugReport, contentDescription = null) },
                        onClick = onOpenAbout,
                    )
                    SettingsDivider()
                    ValueRow(
                        title = stringResource(R.string.settings_diagnostic),
                        value = stringResource(R.string.action_test),
                        summary = stringResource(R.string.settings_diagnostic_summary),
                        leadingContent = { Icon(Icons.Filled.Build, contentDescription = null) },
                        onClick = { diagnostic = runNativeDiagnostic(context, settings) },
                    )
                }
            }
        }
        }
    }

    if (showResetDialog) {
        AlertDialog(
            onDismissRequest = { showResetDialog = false },
            icon = { Icon(Icons.Filled.RestartAlt, contentDescription = null) },
            title = { Text(stringResource(R.string.settings_restore_confirm_title)) },
            text = { Text(stringResource(R.string.settings_restore_confirm_body)) },
            confirmButton = {
                Button(
                    onClick = {
                        showResetDialog = false
                        viewModel.resetBehaviorToDefaults()
                    },
                ) { Text(stringResource(R.string.action_reset)) }
            },
            dismissButton = {
                TextButton(onClick = { showResetDialog = false }) {
                    Text(stringResource(R.string.action_cancel))
                }
            },
        )
    }

    if (diagnostic != null) {
        AlertDialog(
            onDismissRequest = { diagnostic = null },
            title = { Text(stringResource(R.string.settings_diagnostic_title)) },
            text = { Text(diagnostic!!) },
            confirmButton = {
                TextButton(onClick = { diagnostic = null }) {
                    Text(stringResource(R.string.action_close))
                }
            },
        )
    }

    if (showLanguageDialog) {
        LanguageDialog(
            current = settings.languageTag,
            onDismiss = { showLanguageDialog = false },
            onSelect = { tag ->
                showLanguageDialog = false
                applyLanguageTag(viewModel, tag)
            },
        )
    }
}

@Composable
private fun AppearanceSection(
    settings: AppSettings,
    viewModel: AppViewModel,
) {
    SectionCard(title = stringResource(R.string.settings_appearance)) {
        Column(Modifier.padding(20.dp)) {
            Text(
                text = stringResource(R.string.settings_theme),
                style = MaterialTheme.typography.bodyLarge,
            )
            Spacer(Modifier.height(10.dp))
            ThemeModeButtonGroup(
                selected = settings.themeMode,
                onSelect = viewModel::setThemeMode,
                modifier = Modifier.fillMaxWidth(),
            )
        }
        SettingsDivider()
        val supportsDynamic = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S
        SwitchRow(
            title = stringResource(R.string.settings_dynamic_color),
            summary = if (supportsDynamic) {
                stringResource(R.string.settings_dynamic_color_summary)
            } else {
                stringResource(R.string.settings_dynamic_color_unavailable)
            },
            checked = settings.dynamicColor,
            enabled = supportsDynamic,
            onCheckedChange = viewModel::setDynamicColor,
        )
    }
}

@Composable
private fun PerformanceSection(
    settings: AppSettings,
    viewModel: AppViewModel,
    nativeConfig: NativeConfig,
) {
    SectionCard(title = stringResource(R.string.settings_performance)) {
        Column(Modifier.padding(20.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) {
                    Text(
                        text = stringResource(R.string.settings_cpu_mode),
                        style = MaterialTheme.typography.bodyLarge,
                    )
                    Text(
                        text = stringResource(R.string.settings_cpu_summary),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                RestartBadge()
            }
            Spacer(Modifier.height(12.dp))
            val jitLabel = stringResource(R.string.settings_cpu_jit)
            val interpLabel = stringResource(R.string.settings_cpu_interp)
            ButtonGroup(
                overflowIndicator = { ButtonGroupDefaults.OverflowIndicator(it) },
                modifier = Modifier.fillMaxWidth(),
            ) {
                toggleableItem(
                    checked = settings.cpuMode == CpuMode.JIT,
                    label = jitLabel,
                    onCheckedChange = { if (it) viewModel.setCpuMode(CpuMode.JIT) },
                    icon = { Icon(Icons.Filled.Speed, contentDescription = null, modifier = Modifier.size(18.dp)) },
                    weight = 1f,
                )
                toggleableItem(
                    checked = settings.cpuMode == CpuMode.INTERPRETER,
                    label = interpLabel,
                    onCheckedChange = { if (it) viewModel.setCpuMode(CpuMode.INTERPRETER) },
                    weight = 1f,
                )
            }
            Spacer(Modifier.height(10.dp))
            Text(
                text = when {
                    nativeConfig.width == 0 ->
                        stringResource(R.string.settings_cpu_not_measured)
                    nativeConfig.jitSupported ->
                        stringResource(R.string.settings_cpu_effective, cpuLabel(nativeConfig.effectiveCpu))
                    else -> stringResource(R.string.settings_cpu_jit_unsupported)
                },
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(8.dp))
            Text(
                text = stringResource(R.string.settings_cpu_live_hint),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        SettingsDivider()
        Column(Modifier.padding(20.dp)) {
            Text(
                text = stringResource(R.string.settings_fps_limit),
                style = MaterialTheme.typography.bodyLarge,
            )
            Text(
                text = stringResource(R.string.settings_fps_summary),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(10.dp))
            OptionPillRow(
                options = listOf(
                    "30", "45", "60", "90", "120",
                    stringResource(R.string.settings_fps_unlimited_short),
                ),
                selectedIndex = AppSettings.FPS_OPTIONS.indexOf(settings.fpsLimit).coerceAtLeast(0),
                onSelected = { index -> viewModel.setFpsLimit(AppSettings.FPS_OPTIONS[index]) },
            )
            Spacer(Modifier.height(6.dp))
            Text(
                text = stringResource(R.string.settings_fps_note),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun VideoSection(settings: AppSettings, viewModel: AppViewModel) {
    SectionCard(title = stringResource(R.string.settings_video)) {
        Column(Modifier.padding(20.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) {
                    Text(
                        text = stringResource(R.string.settings_resolution),
                        style = MaterialTheme.typography.bodyLarge,
                    )
                    Text(
                        text = stringResource(R.string.settings_resolution_summary),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                RestartBadge()
            }
            Spacer(Modifier.height(10.dp))
            OptionPillRow(
                options = Resolution.entries.map { resolutionLabel(it) },
                selectedIndex = Resolution.entries.indexOf(settings.resolution),
                onSelected = { index -> viewModel.setResolution(Resolution.entries[index]) },
            )
            Spacer(Modifier.height(8.dp))
            Text(
                text = stringResource(R.string.settings_resolution_note),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun ControlsSection(
    settings: AppSettings,
    viewModel: AppViewModel,
    onOpenControls: () -> Unit,
) {
    SectionCard(title = stringResource(R.string.settings_controls)) {
        SwitchRow(
            title = stringResource(R.string.settings_controls_enabled),
            summary = stringResource(R.string.settings_controls_enabled_summary),
            checked = settings.touchControlsEnabled,
            onCheckedChange = viewModel::setTouchControlsEnabled,
        )
        SettingsDivider()
        var opacity by remember(settings.touchOpacity) { mutableFloatStateOf(settings.touchOpacity) }
        LabeledSlider(
            label = stringResource(R.string.settings_touch_opacity),
            valueLabel = "${(opacity * 100).toInt()}%",
        ) {
            Slider(
                value = opacity,
                onValueChange = { opacity = it },
                onValueChangeFinished = { viewModel.setTouchOpacity(opacity) },
                valueRange = 0.15f..1f,
                modifier = Modifier.fillMaxWidth(),
            )
        }
        var scale by remember(settings.touchScale) { mutableFloatStateOf(settings.touchScale) }
        LabeledSlider(
            label = stringResource(R.string.settings_touch_scale),
            valueLabel = "${(scale * 100).toInt()}%",
        ) {
            Slider(
                value = scale,
                onValueChange = { scale = it },
                onValueChangeFinished = { viewModel.setTouchScale(scale) },
                valueRange = 0.75f..1.5f,
                modifier = Modifier.fillMaxWidth(),
            )
        }
        SettingsDivider()
        SwitchRow(
            title = stringResource(R.string.settings_left_handed),
            summary = stringResource(R.string.settings_left_handed_summary),
            checked = settings.leftHanded,
            onCheckedChange = viewModel::setLeftHanded,
        )
        SettingsDivider()
        SwitchRow(
            title = stringResource(R.string.settings_haptics),
            summary = stringResource(R.string.settings_haptics_summary),
            checked = settings.haptics,
            onCheckedChange = viewModel::setHaptics,
        )
        SettingsDivider()
        ValueRow(
            title = stringResource(R.string.settings_gamepad),
            value = stringResource(R.string.about_open),
            summary = stringResource(R.string.settings_gamepad_summary),
            onClick = onOpenControls,
        )
        SettingsDivider()
        ValueRow(
            title = stringResource(R.string.controls_title),
            value = stringResource(R.string.about_open),
            summary = stringResource(R.string.controls_subtitle),
            leadingContent = { Icon(Icons.Filled.Tune, contentDescription = null) },
            onClick = onOpenControls,
        )
    }
}

@Composable
private fun SystemSection(
    settings: AppSettings,
    viewModel: AppViewModel,
    onOpenFolders: () -> Unit,
    onOpenAbout: () -> Unit,
    onLanguage: () -> Unit,
) {
    SectionCard(title = stringResource(R.string.settings_system)) {
        ValueRow(
            title = stringResource(R.string.folders_current),
            value = settings.gameFolderUri?.let {
                com.mdgemu.GameFolder.displayName(android.net.Uri.parse(it))
            } ?: stringResource(R.string.folders_none),
            summary = stringResource(R.string.folders_subtitle),
            leadingContent = { Icon(Icons.Filled.Folder, contentDescription = null) },
            onClick = onOpenFolders,
        )
        SettingsDivider()
        val supportsLanguage = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU
        ValueRow(
            title = stringResource(R.string.settings_language),
            value = languageLabel(settings.languageTag),
            summary = if (supportsLanguage) {
                stringResource(R.string.settings_language_summary)
            } else {
                stringResource(R.string.settings_language_unavailable)
            },
            onClick = if (supportsLanguage) onLanguage else null,
        )
        SettingsDivider()
        ValueRow(
            title = stringResource(R.string.about_title),
            value = stringResource(R.string.about_open),
            summary = stringResource(R.string.about_subtitle),
            leadingContent = { Icon(Icons.Filled.Info, contentDescription = null) },
            onClick = onOpenAbout,
        )
    }
}

@Composable
private fun LanguageDialog(
    current: String?,
    onDismiss: () -> Unit,
    onSelect: (String?) -> Unit,
) {
    val options = listOf(
        null to stringResource(R.string.settings_language_system),
        "pt-BR" to "Português (Brasil)",
        "en" to "English",
    )
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.settings_language)) },
        text = {
            Column {
                options.forEach { (tag, label) ->
                    androidx.compose.material3.TextButton(
                        onClick = { onSelect(tag) },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text(
                            text = label + if (tag == current) " ✓" else "",
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.action_close)) }
        },
    )
}

private fun applyLanguageTag(viewModel: AppViewModel, tag: String?) {
    viewModel.setLanguageTag(tag)
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        val context = viewModel.getApplication<android.app.Application>()
        val manager = context.getSystemService(LocaleManager::class.java) ?: return
        manager.applicationLocales = if (tag.isNullOrBlank()) {
            LocaleList.getEmptyLocaleList()
        } else {
            LocaleList.forLanguageTags(tag)
        }
    }
}

private fun runNativeDiagnostic(context: android.content.Context, settings: AppSettings): String {
    if (!NativeBridge.isAvailable) {
        return context.getString(R.string.settings_diagnostic_unavailable)
    }
    return runCatching {
        NativeBridge.nativeSetCpuMode(settings.cpuMode.wire)
        NativeBridge.nativeSetFpsLimit(settings.fpsLimit)
        if (settings.resolution != Resolution.NATIVE) {
            NativeBridge.nativeResize(settings.resolution.width, settings.resolution.height)
        } else {
            NativeBridge.nativeResize(0, 0)
        }
        val config = NativeBridge.nativeGetConfig()
        val version = NativeBridge.nativeVersion()
        context.getString(
            R.string.settings_diagnostic_result,
            version,
            config.getOrNull(0) ?: -1,
            config.getOrNull(1) ?: -1,
            config.getOrNull(2) ?: -1,
            config.getOrNull(3) ?: -1,
            config.getOrNull(4) ?: -1,
            if (config.getOrNull(5) == 1) "true" else "false",
        )
    }.getOrElse { context.getString(R.string.settings_diagnostic_error, it.message ?: "?") }
}

@Composable
fun languageLabel(tag: String?): String = when (tag) {
    "pt-BR" -> "Português (Brasil)"
    "en" -> "English"
    else -> stringResource(R.string.settings_language_system)
}

@Composable
fun cpuLabel(mode: CpuMode): String = if (mode == CpuMode.JIT) {
    stringResource(R.string.settings_cpu_jit)
} else {
    stringResource(R.string.settings_cpu_interp)
}
