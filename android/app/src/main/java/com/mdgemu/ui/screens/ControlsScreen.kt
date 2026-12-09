package com.mdgemu.ui.screens

import android.view.InputDevice
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ArrowBack
import androidx.compose.material.icons.filled.Gamepad
import androidx.compose.material.icons.filled.Info
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.tooling.preview.Preview
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.mdgemu.AppViewModel
import com.mdgemu.R
import com.mdgemu.data.AppSettings
import com.mdgemu.ui.components.GamepadOverlay
import com.mdgemu.ui.components.LabeledSlider
import com.mdgemu.ui.components.SectionCard
import com.mdgemu.ui.components.SettingsDivider
import com.mdgemu.ui.components.SwitchRow
import com.mdgemu.ui.theme.spacing
import com.mdgemu.data.CpuMode
import com.mdgemu.data.EffectiveSettings
import com.mdgemu.data.Resolution
import com.mdgemu.data.ThemeMode
import com.mdgemu.ui.theme.MdgTheme

@Composable
fun ControlsScreen(
    viewModel: AppViewModel,
    onBack: () -> Unit,
) {
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    // effectiveFor aloca um EffectiveSettings novo; cacheia por settings/jogo.
    val gameKey = viewModel.selectedGame?.key
    val effective = remember(settings, gameKey) { settings.effectiveFor(gameKey) }

    Scaffold(
        contentWindowInsets = WindowInsets(0, 0, 0, 0),
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.controls_title)) },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.Filled.ArrowBack, contentDescription = stringResource(R.string.action_back))
                    }
                },
            )
        },
    ) { inner ->
        BoxWithConstraints(Modifier.fillMaxSize().padding(inner)) {
            val wide = maxWidth >= 840.dp
            if (wide) {
                Row(
                    modifier = Modifier.fillMaxSize().padding(MaterialTheme.spacing.xl),
                    horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xxl),
                ) {
                    Column(Modifier.weight(1.1f)) {
                        ControlsPreview(effective)
                    }
                    Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
                        ControlsSettings(settings, viewModel)
                    }
                }
            } else {
                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .verticalScroll(rememberScrollState())
                        .padding(MaterialTheme.spacing.xl),
                ) {
                    ControlsPreview(effective)
                    Spacer(Modifier.height(MaterialTheme.spacing.xl))
                    ControlsSettings(settings, viewModel)
                    Spacer(Modifier.height(MaterialTheme.spacing.sectionLg))
                }
            }
        }
    }
}

@Composable
private fun ControlsPreview(effective: com.mdgemu.data.EffectiveSettings) {
    Column {
        Text(
            text = stringResource(R.string.controls_preview),
            style = MaterialTheme.typography.titleMedium,
            modifier = Modifier.padding(bottom = MaterialTheme.spacing.sm),
        )
        Surface(
            modifier = Modifier.fillMaxWidth().aspectRatio(16f / 9f),
            shape = MaterialTheme.shapes.extraLarge,
            color = MaterialTheme.colorScheme.surfaceContainerLowest,
        ) {
            Box(Modifier.fillMaxSize()) {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .padding(MaterialTheme.spacing.sm)
                        .clip(MaterialTheme.shapes.large)
                        .background(MaterialTheme.colorScheme.surfaceContainerLow),
                )
                GamepadOverlay(
                    settings = effective,
                    onInput = { _, _ -> },
                    modifier = Modifier.fillMaxSize(),
                )
            }
        }
        Spacer(Modifier.height(MaterialTheme.spacing.sm))
        Text(
            text = stringResource(R.string.controls_note_input),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun ControlsSettings(settings: AppSettings, viewModel: AppViewModel) {
    val gamepads = remember { connectedGamepads() }

    Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl)) {
        SectionCard(title = stringResource(R.string.controls_layout)) {
            SwitchRow(
                title = stringResource(R.string.settings_controls_enabled),
                summary = stringResource(R.string.settings_controls_enabled_summary),
                checked = settings.touchControlsEnabled,
                onCheckedChange = viewModel::setTouchControlsEnabled,
            )
            SettingsDivider()
            var opacity by remember(settings.touchOpacity) {
                mutableFloatStateOf(settings.touchOpacity)
            }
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
            SwitchRow(
                title = stringResource(R.string.settings_analog_sticks),
                summary = stringResource(R.string.settings_analog_sticks_summary),
                checked = settings.analogSticksEnabled,
                onCheckedChange = viewModel::setAnalogSticksEnabled,
            )
        }
        SectionCard(title = stringResource(R.string.settings_gamepad)) {
            if (gamepads.isEmpty()) {
                Row(
                    modifier = Modifier.padding(MaterialTheme.spacing.xl),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Filled.Gamepad, contentDescription = null)
                    Spacer(Modifier.padding(horizontal = MaterialTheme.spacing.sm))
                    Text(
                        text = stringResource(R.string.controls_gamepad_none),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            } else {
                gamepads.forEach { name ->
                    Row(
                        modifier = Modifier.padding(horizontal = MaterialTheme.spacing.xl, vertical = MaterialTheme.spacing.md),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Filled.Gamepad, contentDescription = null)
                        Spacer(Modifier.padding(horizontal = MaterialTheme.spacing.sm))
                        Text(
                            text = stringResource(R.string.controls_gamepad_connected, name),
                            style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                }
            }
        }
        Surface(
            shape = MaterialTheme.shapes.large,
            color = MaterialTheme.colorScheme.secondaryContainer,
            contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
        ) {
            Row(Modifier.padding(MaterialTheme.spacing.lg), verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Filled.Info, contentDescription = null)
                Spacer(Modifier.padding(horizontal = MaterialTheme.spacing.sm))
                Text(
                    text = stringResource(R.string.controls_input_limitation),
                    style = MaterialTheme.typography.bodySmall,
                )
            }
        }
    }
}

internal fun connectedGamepads(): List<String> {
    return runCatching {
        InputDevice.getDeviceIds().toList().mapNotNull { id ->
            val device = InputDevice.getDevice(id) ?: return@mapNotNull null
            val sources = device.sources
            val hasGamepad =
                (sources and InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD ||
                    (sources and InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK
            if (hasGamepad) device.name else null
        }.distinct()
    }.getOrDefault(emptyList())
}

@Preview(name = "Controles — prévia", widthDp = 390, heightDp = 300)
@Composable
private fun ControlsPreviewOnly() {
    MdgTheme(AppSettings(themeMode = ThemeMode.DARK, dynamicColor = false)) {
        Surface {
            ControlsPreview(
                EffectiveSettings(
                    cpuMode = CpuMode.JIT,
                    fpsLimit = 60,
                    resolution = Resolution.NATIVE,
                    touchScale = 1f,
                    touchOpacity = 0.6f,
                    leftHanded = false,
                    haptics = false,
                    showFps = true,
                ),
            )
        }
    }
}
