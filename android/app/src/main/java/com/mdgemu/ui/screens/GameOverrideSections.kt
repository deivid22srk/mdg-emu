@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.mdgemu.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material3.ButtonGroup
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import com.mdgemu.AppViewModel
import com.mdgemu.GameEntry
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
import com.mdgemu.ui.theme.spacing

/**
 * Seções de configuração por jogo, compartilhadas pela tela de
 * configurações do jogo ([GameSettingsScreen]) e pelo drawer do jogo
 * ([GameDrawerSheet]). São só apresentação: o estado (override corrente,
 * texto dos args) vive em quem chama, e toda persistência passa por
 * [AppViewModel.setGameOverride] via [onSave].
 */

/** CPU / FPS / resolução deste jogo, com a opção "Global" (herdar). */
@Composable
fun GamePerformanceOverrideCard(
    currentOverride: GameOverrides,
    onSave: (GameOverrides) -> Unit,
) {
    SectionCard(title = stringResource(R.string.settings_performance)) {
        Column(Modifier.padding(MaterialTheme.spacing.xl)) {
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
            Spacer(Modifier.height(MaterialTheme.spacing.md))
            val globalLabel = stringResource(R.string.game_settings_global)
            val jitLabel = stringResource(R.string.settings_cpu_jit)
            val interpLabel = stringResource(R.string.settings_cpu_interp)
            ButtonGroup(
                overflowIndicator = { ButtonGroupDefaults.OverflowIndicator(it) },
                modifier = Modifier.fillMaxWidth(),
            ) {
                toggleableItem(
                    checked = currentOverride.cpuMode == null,
                    label = globalLabel,
                    onCheckedChange = { if (it) onSave(currentOverride.copy(cpuMode = null)) },
                    weight = 1f,
                )
                toggleableItem(
                    checked = currentOverride.cpuMode == CpuMode.JIT,
                    label = jitLabel,
                    onCheckedChange = { if (it) onSave(currentOverride.copy(cpuMode = CpuMode.JIT)) },
                    icon = { Icon(Icons.Filled.Speed, contentDescription = null, modifier = Modifier.size(18.dp)) },
                    weight = 1f,
                )
                toggleableItem(
                    checked = currentOverride.cpuMode == CpuMode.INTERPRETER,
                    label = interpLabel,
                    onCheckedChange = { if (it) onSave(currentOverride.copy(cpuMode = CpuMode.INTERPRETER)) },
                    weight = 1f,
                )
            }
            Spacer(Modifier.height(MaterialTheme.spacing.sm))
            Text(
                text = stringResource(R.string.settings_cpu_live_hint),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        SettingsDivider()
        Column(Modifier.padding(MaterialTheme.spacing.xl)) {
            Text(
                text = stringResource(R.string.settings_fps_limit),
                style = MaterialTheme.typography.bodyLarge,
            )
            Spacer(Modifier.height(MaterialTheme.spacing.md))
            val fpsOptions = remember {
                listOf<Int?>(null) + AppSettings.FPS_OPTIONS
            }
            // Os rótulos chamam funções @Composable (stringResource,
            // fpsLabel) e por isso não podem ser calculados dentro do
            // remember — o cálculo do remember não é escopo @Composable.
            val fpsLabels = fpsOptions.map { fps ->
                when {
                    fps == null -> stringResource(R.string.game_settings_global)
                    fps == 0 -> stringResource(R.string.settings_fps_unlimited_short)
                    else -> fpsLabel(fps)
                }
            }
            OptionPillRow(
                options = fpsLabels,
                selectedIndex = fpsOptions.indexOf(currentOverride.fpsLimit).coerceAtLeast(0),
                onSelected = { index ->
                    onSave(currentOverride.copy(fpsLimit = fpsOptions[index]))
                },
            )
        }
        SettingsDivider()
        Column(Modifier.padding(MaterialTheme.spacing.xl)) {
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
            Spacer(Modifier.height(MaterialTheme.spacing.md))
            val resolutions = remember {
                listOf<Resolution?>(null) + Resolution.entries
            }
            // Idem acima: resolutionLabel é @Composable, não pode viver
            // dentro do cálculo do remember.
            val resolutionLabels = resolutions.map { resolution ->
                if (resolution == null) stringResource(R.string.game_settings_global)
                else resolutionLabel(resolution)
            }
            OptionPillRow(
                options = resolutionLabels,
                selectedIndex = resolutions.indexOf(currentOverride.resolution).coerceAtLeast(0),
                onSelected = { index ->
                    onSave(currentOverride.copy(resolution = resolutions[index]))
                },
            )
        }
    }
}

/** Override do tamanho dos controles de toque, só deste jogo. */
@Composable
fun GameTouchOverrideCard(
    settings: AppSettings,
    currentOverride: GameOverrides,
    touchScale: Float,
    onTouchScaleChange: (Float) -> Unit,
    onSave: (GameOverrides) -> Unit,
) {
    SectionCard(title = stringResource(R.string.settings_controls)) {
        SwitchRow(
            title = stringResource(R.string.game_settings_override_touch),
            summary = stringResource(R.string.game_settings_override_touch_summary),
            checked = currentOverride.touchScale != null,
            onCheckedChange = { enabled ->
                if (enabled) {
                    onSave(currentOverride.copy(touchScale = settings.touchScale))
                } else {
                    onSave(currentOverride.copy(touchScale = null))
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
                onValueChange = onTouchScaleChange,
                onValueChangeFinished = {
                    if (currentOverride.touchScale != null) {
                        onSave(currentOverride.copy(touchScale = touchScale))
                    }
                },
                valueRange = 0.75f..1.5f,
                enabled = currentOverride.touchScale != null,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

/** Escolha do executável, quando a pasta do jogo tem mais de um `.exe`. */
@Composable
fun GameExecutableCard(
    game: GameEntry,
    viewModel: AppViewModel,
) {
    SectionCard(title = stringResource(R.string.game_settings_executable)) {
        Column(Modifier.padding(MaterialTheme.spacing.xl)) {
            Text(
                text = stringResource(R.string.game_settings_executable_summary),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(MaterialTheme.spacing.md))
            val labels = game.allExecutables.map { it.substringAfterLast('/') }
            OptionPillRow(
                options = labels,
                selectedIndex = game.allExecutables
                    .indexOf(game.relativeExe).coerceAtLeast(0),
                onSelected = { index ->
                    viewModel.setGameExecutable(game, game.allExecutables[index])
                },
            )
            Spacer(Modifier.height(MaterialTheme.spacing.sm))
            Text(
                text = game.relativeExe,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/** Argumentos de linha de comando só deste jogo. */
@Composable
fun GameCmdlineCard(
    argsText: String,
    onArgsChange: (String) -> Unit,
    onSaveArgs: () -> Unit,
) {
    SectionCard(title = stringResource(R.string.game_settings_cmdline)) {
        Column(Modifier.padding(MaterialTheme.spacing.xl)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(
                    text = stringResource(R.string.game_settings_cmdline_summary),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.weight(1f),
                )
                RestartBadge()
            }
            Spacer(Modifier.height(MaterialTheme.spacing.md))
            OutlinedTextField(
                value = argsText,
                onValueChange = onArgsChange,
                label = { Text(stringResource(R.string.game_settings_cmdline_label)) },
                placeholder = { Text(stringResource(R.string.game_settings_cmdline_hint)) },
                singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { onSaveArgs() }),
                modifier = Modifier
                    .fillMaxWidth()
                    .onFocusChanged { if (!it.isFocused) onSaveArgs() },
            )
        }
    }
}
