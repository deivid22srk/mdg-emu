package com.mdgemu.ui.screens

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.Slider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import com.mdgemu.AppViewModel
import com.mdgemu.R
import com.mdgemu.data.AppSettings
import com.mdgemu.data.TouchMouseMode
import com.mdgemu.ui.components.LabeledSlider
import com.mdgemu.ui.components.OptionPillRow
import com.mdgemu.ui.components.SettingsDivider
import com.mdgemu.ui.components.SwitchRow

/**
 * Fileiras básicas de controle de toque, compartilhadas pela tela global
 * de Controles e pela seção Controles das Configurações: são as mesmas
 * fileiras, na mesma ordem e com os mesmos divisores — um só lugar para
 * mudar o comportamento (ex.: o intervalo de um slider). Antes, os dois
 * lugares copiavam os mesmos 5 controles e divergiam em silêncio.
 *
 * Não inclui o switch de analógicos (só na tela de Controles) nem as
 * linhas de navegação (só nas Configurações). O divisor final faz parte
 * do bloco: nos dois usos, outra fileira vem depois dele.
 */
@Composable
fun TouchBasicRows(
    settings: AppSettings,
    viewModel: AppViewModel,
) {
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
}

/**
 * Fileiras do **mouse por toque** (`ControlMode.TOUCH_MOUSE`), também
 * compartilhadas pela tela de Controles e pelo drawer do jogo: modo do
 * movimento (trackpad/absoluto), sensibilidade, aceleração e os botões
 * esquerdo/direito opcionais na tela. Global (sem override por jogo, como
 * opacidade/vibração).
 */
@Composable
fun TouchMouseRows(
    settings: AppSettings,
    viewModel: AppViewModel,
) {
    val trackpadLabel = stringResource(R.string.touch_mouse_mode_trackpad)
    val absoluteLabel = stringResource(R.string.touch_mouse_mode_absolute)
    OptionPillRow(
        options = listOf(trackpadLabel, absoluteLabel),
        selectedIndex = if (settings.touchMouseMode == TouchMouseMode.ABSOLUTE) 1 else 0,
        onSelected = { index ->
            viewModel.setTouchMouseMode(
                if (index == 1) TouchMouseMode.ABSOLUTE else TouchMouseMode.TRACKPAD,
            )
        },
    )
    var sensitivity by remember(settings.touchMouseSensitivity) {
        mutableFloatStateOf(settings.touchMouseSensitivity)
    }
    LabeledSlider(
        label = stringResource(R.string.touch_mouse_sensitivity),
        valueLabel = "×%.2f".format(sensitivity),
    ) {
        Slider(
            value = sensitivity,
            onValueChange = { sensitivity = it },
            onValueChangeFinished = { viewModel.setTouchMouseSensitivity(sensitivity) },
            valueRange = 0.25f..4f,
            modifier = Modifier.fillMaxWidth(),
        )
    }
    var acceleration by remember(settings.touchMouseAcceleration) {
        mutableFloatStateOf(settings.touchMouseAcceleration)
    }
    LabeledSlider(
        label = stringResource(R.string.touch_mouse_acceleration),
        valueLabel = if (acceleration <= 0f) {
            stringResource(R.string.touch_mouse_acceleration_off)
        } else {
            "×%.2f".format(acceleration)
        },
    ) {
        Slider(
            value = acceleration,
            onValueChange = { acceleration = it },
            onValueChangeFinished = { viewModel.setTouchMouseAcceleration(acceleration) },
            valueRange = 0f..2f,
            modifier = Modifier.fillMaxWidth(),
        )
    }
    SwitchRow(
        title = stringResource(R.string.touch_mouse_buttons),
        summary = stringResource(R.string.touch_mouse_buttons_summary),
        checked = settings.touchMouseButtons,
        onCheckedChange = viewModel::setTouchMouseButtons,
    )
}
