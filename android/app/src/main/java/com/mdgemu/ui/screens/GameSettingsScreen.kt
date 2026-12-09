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
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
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
import androidx.compose.material3.OutlinedTextField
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
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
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
import com.mdgemu.ui.theme.spacing

@Composable
fun GameSettingsScreen(
    viewModel: AppViewModel,
    onBack: () -> Unit,
) {
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    val game = viewModel.selectedGame
    if (game == null) {
        Scaffold { inner ->
            Column(Modifier.fillMaxSize().padding(inner).padding(MaterialTheme.spacing.xxxl)) {
                Text(stringResource(R.string.error_generic_title))
                TextButton(onClick = onBack) { Text(stringResource(R.string.action_back)) }
            }
        }
        return
    }

    val stored = settings.gameOverrides[game.key] ?: GameOverrides()
    var currentOverride by remember(game.key, stored) { mutableStateOf(stored) }
    var touchScale by remember(game.key, stored.touchScale) {
        mutableFloatStateOf(stored.touchScale ?: settings.touchScale)
    }
    val effective = settings.effectiveFor(game.key)
    // Texto dos args fica em estado local (não salva a cada tecla): só vai
    // para o DataStore no Done do teclado, ao perder o foco ou ao sair da
    // tela. O `remember` depende só de `game.key` para uma recomposição
    // (ex.: o `stored` mudar após outro save) não apagar o texto digitado.
    // Inicia com o valor efetivo (override ou padrão do jogo, ex.: -C2
    // no Antz) para o usuário ver o que o jogo realmente vai usar.
    var argsText by remember(game.key) { mutableStateOf(effective.cmdlineArgs) }
    var argsDirty by remember(game.key) { mutableStateOf(false) }

    fun save(updated: GameOverrides) {
        currentOverride = updated
        viewModel.setGameOverride(game, updated)
    }

    fun saveArgs() {
        if (!argsDirty) return
        argsDirty = false
        val clean = argsText.trim()
        save(currentOverride.copy(cmdlineArgs = clean.ifBlank { null }))
    }

    fun backSaving() {
        saveArgs()
        onBack()
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.game_settings_title)) },
                navigationIcon = {
                    IconButton(onClick = { backSaving() }) {
                        Icon(Icons.Filled.ArrowBack, contentDescription = stringResource(R.string.action_back))
                    }
                },
            )
        },
    ) { inner ->
        LazyColumn(
            modifier = Modifier.fillMaxSize().padding(inner),
            contentPadding = androidx.compose.foundation.layout.PaddingValues(
                start = MaterialTheme.spacing.xl,
                end = MaterialTheme.spacing.xl,
                top = MaterialTheme.spacing.sm,
                bottom = MaterialTheme.spacing.sectionXl,
            ),
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl),
        ) {
            item(key = "game_settings_header") {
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
            if (game.allExecutables.size > 1) {
                item(key = "game_settings_executable") {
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
            }
            item(key = "game_settings_performance") {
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
                                onCheckedChange = { if (it) save(currentOverride.copy(cpuMode = null)) },
                                weight = 1f,
                            )
                            toggleableItem(
                                checked = currentOverride.cpuMode == CpuMode.JIT,
                                label = jitLabel,
                                onCheckedChange = { if (it) save(currentOverride.copy(cpuMode = CpuMode.JIT)) },
                                icon = { Icon(Icons.Filled.Speed, contentDescription = null, modifier = Modifier.size(18.dp)) },
                                weight = 1f,
                            )
                            toggleableItem(
                                checked = currentOverride.cpuMode == CpuMode.INTERPRETER,
                                label = interpLabel,
                                onCheckedChange = { if (it) save(currentOverride.copy(cpuMode = CpuMode.INTERPRETER)) },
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
                        // fpsLabel) e por isso não podem ser calculados dentro
                        // do remember — o cálculo do remember não é escopo
                        // @Composable. A lista é pequena (FPS_OPTIONS) e só é
                        // refeita quando esta seção recompõe.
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
                                save(currentOverride.copy(fpsLimit = fpsOptions[index]))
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
                        // Idem acima: resolutionLabel é @Composable, não pode
                        // viver dentro do cálculo do remember.
                        val resolutionLabels = resolutions.map { resolution ->
                            if (resolution == null) stringResource(R.string.game_settings_global)
                            else resolutionLabel(resolution)
                        }
                        OptionPillRow(
                            options = resolutionLabels,
                            selectedIndex = resolutions.indexOf(currentOverride.resolution).coerceAtLeast(0),
                            onSelected = { index ->
                                save(currentOverride.copy(resolution = resolutions[index]))
                            },
                        )
                    }
                }
            }
            item(key = "game_settings_controls") {
                SectionCard(title = stringResource(R.string.settings_controls)) {
                    SwitchRow(
                        title = stringResource(R.string.game_settings_override_touch),
                        summary = stringResource(R.string.game_settings_override_touch_summary),
                        checked = currentOverride.touchScale != null,
                        onCheckedChange = { enabled ->
                            if (enabled) {
                                save(currentOverride.copy(touchScale = settings.touchScale))
                            } else {
                                save(currentOverride.copy(touchScale = null))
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
                                if (currentOverride.touchScale != null) {
                                    save(currentOverride.copy(touchScale = touchScale))
                                }
                            },
                            valueRange = 0.75f..1.5f,
                            enabled = currentOverride.touchScale != null,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                }
            }
            item(key = "game_settings_cmdline") {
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
                            onValueChange = { argsText = it; argsDirty = true },
                            label = { Text(stringResource(R.string.game_settings_cmdline_label)) },
                            placeholder = { Text(stringResource(R.string.game_settings_cmdline_hint)) },
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                            keyboardActions = KeyboardActions(onDone = { saveArgs() }),
                            modifier = Modifier
                                .fillMaxWidth()
                                .onFocusChanged { if (!it.isFocused) saveArgs() },
                        )
                    }
                }
            }
            item(key = "game_settings_footer") {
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
                    Spacer(Modifier.height(MaterialTheme.spacing.lg))
                    Row(horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md)) {
                        Button(
                            onClick = { backSaving() },
                            modifier = Modifier.weight(1f),
                        ) {
                            Text(stringResource(R.string.action_done))
                        }
                        TextButton(
                            onClick = {
                                currentOverride = GameOverrides()
                                touchScale = settings.touchScale
                                argsText = ""
                                argsDirty = false
                                viewModel.clearGameOverride(game)
                            },
                        ) {
                            Icon(Icons.Filled.RestartAlt, contentDescription = null)
                            Spacer(Modifier.size(MaterialTheme.spacing.sm))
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
