@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.mdgemu.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ArrowBack
import androidx.compose.material.icons.filled.RestartAlt
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonGroup
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.mdgemu.AppViewModel
import com.mdgemu.R
import com.mdgemu.data.AppSettings
import com.mdgemu.data.CpuMode
import com.mdgemu.data.GameOverrides
import com.mdgemu.data.Resolution
import com.mdgemu.ui.components.LabeledSlider
import com.mdgemu.ui.components.OptionPillRow
import com.mdgemu.ui.components.RestartBadge
import com.mdgemu.ui.components.SectionCard
import com.mdgemu.ui.components.SettingsDivider
import com.mdgemu.ui.components.SwitchRow

@Composable
fun GameSettingsScreen(
    viewModel: AppViewModel,
    onBack: () -> Unit,
) {
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    val game = viewModel.selectedGame
    if (game == null) {
        Scaffold { inner ->
            Column(Modifier.fillMaxSize().padding(inner).padding(32.dp)) {
                Text(stringResource(R.string.error_generic_title))
                TextButton(onClick = onBack) { Text(stringResource(R.string.action_back)) }
            }
        }
        return
    }

    val stored = settings.gameOverrides[game.key] ?: GameOverrides()
    var override by remember(game.key, stored) { mutableStateOf(stored) }
    var touchScale by remember(game.key, stored.touchScale) {
        mutableFloatStateOf(stored.touchScale ?: settings.touchScale)
    }
    val effective = settings.effectiveFor(game.key)

    fun save(updated: GameOverrides) {
        override = updated
        viewModel.setGameOverride(game, updated)
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.game_settings_title)) },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.Filled.ArrowBack, contentDescription = stringResource(R.string.action_back))
                    }
                },
            )
        },
    ) { inner ->
        LazyColumn(
            modifier = Modifier.fillMaxSize().padding(inner),
            contentPadding = androidx.compose.foundation.layout.PaddingValues(
                start = 20.dp,
                end = 20.dp,
                top = 8.dp,
                bottom = 96.dp,
            ),
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            item {
                Column {
                    Text(
                        text = game.name,
                        style = MaterialTheme.typography.headlineSmall,
                    )
                    Text(
                        text = stringResource(R.string.game_settings_subtitle),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            item {
                SectionCard(title = stringResource(R.string.settings_performance)) {
                    Column(Modifier.padding(20.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text(
                                text = stringResource(R.string.settings_cpu_mode),
                                style = MaterialTheme.typography.bodyLarge,
                            )
                            RestartBadge()
                        }
                        Spacer(Modifier.height(10.dp))
                        ButtonGroup(
                            overflowIndicator = { ButtonGroupDefaults.OverflowIndicator(it) },
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            toggleableItem(
                                checked = override.cpuMode == null,
                                label = stringResource(R.string.game_settings_global),
                                onCheckedChange = { if (it) save(override.copy(cpuMode = null)) },
                                weight = 1f,
                            )
                            toggleableItem(
                                checked = override.cpuMode == CpuMode.JIT,
                                label = stringResource(R.string.settings_cpu_jit),
                                onCheckedChange = { if (it) save(override.copy(cpuMode = CpuMode.JIT)) },
                                icon = { Icon(Icons.Filled.Speed, contentDescription = null, modifier = Modifier.size(18.dp)) },
                                weight = 1f,
                            )
                            toggleableItem(
                                checked = override.cpuMode == CpuMode.INTERPRETER,
                                label = stringResource(R.string.settings_cpu_interp),
                                onCheckedChange = { if (it) save(override.copy(cpuMode = CpuMode.INTERPRETER)) },
                                weight = 1f,
                            )
                        }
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
                        Spacer(Modifier.height(10.dp))
                        val fpsOptions = listOf<Int?>(null) + AppSettings.FPS_OPTIONS
                        OptionPillRow(
                            options = fpsOptions.map { fps ->
                                if (fps == null) stringResource(R.string.game_settings_global)
                                else fpsLabel(fps)
                            },
                            selectedIndex = fpsOptions.indexOf(override.fpsLimit).coerceAtLeast(0),
                            onSelected = { index ->
                                save(override.copy(fpsLimit = fpsOptions[index]))
                            },
                        )
                    }
                    SettingsDivider()
                    Column(Modifier.padding(20.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text(
                                text = stringResource(R.string.settings_resolution),
                                style = MaterialTheme.typography.bodyLarge,
                            )
                            RestartBadge()
                        }
                        Spacer(Modifier.height(10.dp))
                        val resolutions = listOf<Resolution?>(null) + Resolution.entries
                        OptionPillRow(
                            options = resolutions.map { resolution ->
                                if (resolution == null) stringResource(R.string.game_settings_global)
                                else resolutionLabel(resolution)
                            },
                            selectedIndex = resolutions.indexOf(override.resolution).coerceAtLeast(0),
                            onSelected = { index ->
                                save(override.copy(resolution = resolutions[index]))
                            },
                        )
                    }
                }
            }
            item {
                SectionCard(title = stringResource(R.string.settings_controls)) {
                    SwitchRow(
                        title = stringResource(R.string.game_settings_override_touch),
                        summary = stringResource(R.string.game_settings_override_touch_summary),
                        checked = override.touchScale != null,
                        onCheckedChange = { enabled ->
                            if (enabled) {
                                save(override.copy(touchScale = settings.touchScale))
                            } else {
                                save(override.copy(touchScale = null))
                            }
                        },
                    )
                    SettingsDivider()
                    LabeledSlider(
                        label = stringResource(R.string.settings_touch_scale),
                        valueLabel = "${(touchScale * 100).toInt()}%",
                    ) {
                        Slider(
                            value = touchScale,
                            onValueChange = { touchScale = it },
                            onValueChangeFinished = {
                                if (override.touchScale != null) {
                                    save(override.copy(touchScale = touchScale))
                                }
                            },
                            valueRange = 0.75f..1.5f,
                            enabled = override.touchScale != null,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                }
            }
            item {
                Column {
                    Text(
                        text = stringResource(
                            R.string.game_settings_effective,
                            cpuLabel(effective.cpuMode),
                            fpsLabel(effective.fpsLimit),
                            resolutionLabel(effective.resolution),
                        ),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Spacer(Modifier.height(16.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        Button(
                            onClick = onBack,
                            modifier = Modifier.weight(1f),
                        ) {
                            Text(stringResource(R.string.action_done))
                        }
                        TextButton(
                            onClick = {
                                override = GameOverrides()
                                touchScale = settings.touchScale
                                viewModel.clearGameOverride(game)
                            },
                        ) {
                            Icon(Icons.Filled.RestartAlt, contentDescription = null)
                            Spacer(Modifier.size(6.dp))
                            Text(stringResource(R.string.game_settings_reset))
                        }
                    }
                    Text(
                        text = stringResource(R.string.game_settings_autosave),
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
}
