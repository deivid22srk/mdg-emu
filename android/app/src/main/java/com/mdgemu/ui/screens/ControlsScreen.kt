package com.mdgemu.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.Gamepad
import androidx.compose.material.icons.filled.Info
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.material3.rememberTopAppBarState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import com.mdgemu.ui.layout.MdgContentColumn
import com.mdgemu.ui.layout.MdgScreenScaffold
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.tooling.preview.Preview
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.mdgemu.AppViewModel
import com.mdgemu.R
import com.mdgemu.data.AppSettings
import com.mdgemu.data.PadOutputMode
import com.mdgemu.ui.components.GamepadOverlay
import com.mdgemu.ui.components.OptionPillRow
import com.mdgemu.ui.components.SectionCard
import com.mdgemu.ui.components.SwitchRow
import com.mdgemu.ui.components.ValueRow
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
    // Abrir a lista de perfis (rota `controlProfiles`).
    onOpenControlProfiles: () -> Unit = {},
    onOpenPhysicalGamepad: () -> Unit = {},
) {
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    // effectiveFor aloca um EffectiveSettings novo; cacheia por settings/jogo.
    val gameKey = viewModel.selectedGame?.key
    val effective = remember(settings, gameKey) { settings.effectiveFor(gameKey) }

    // Rodada 7 (C3-06 do crítico): esqueleto migrado para a receita —
    // MdgScreenScaffold com barra PINNED (a seta de voltar nunca sai da
    // tela ao rolar), em vez de Scaffold/TopAppBar próprios.
    val scrollBehavior = TopAppBarDefaults.pinnedScrollBehavior(rememberTopAppBarState())

    MdgScreenScaffold(
        title = stringResource(R.string.controls_title),
        onBack = onBack,
        scrollBehavior = scrollBehavior,
    ) { inner ->
        BoxWithConstraints(Modifier.fillMaxSize()) {
            val wide = maxWidth >= 840.dp
            if (wide) {
                Row(
                    modifier = Modifier.fillMaxSize().padding(inner).padding(MaterialTheme.spacing.xl),
                    horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xxl),
                ) {
                    Column(Modifier.weight(1.1f)) {
                        ControlsPreview(effective)
                    }
                    Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
                        ControlsSettings(
                            settings,
                            viewModel,
                            onOpenControlProfiles,
                            onOpenPhysicalGamepad,
                        )
                    }
                }
            } else {
                MdgContentColumn(
                    inner = inner,
                    scrollBehavior = scrollBehavior,
                    verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl),
                ) {
                    ControlsPreview(effective)
                    ControlsSettings(
                        settings,
                        viewModel,
                        onOpenControlProfiles,
                        onOpenPhysicalGamepad,
                    )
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
            modifier = Modifier
                .padding(bottom = MaterialTheme.spacing.sm)
                .semantics { heading() },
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
                // A prévia não é interativa (onInput vazio): sem isto, o
                // overlay exporia ~15 botões que não fazem nada. O TalkBack
                // lê a prévia como um elemento só; os controles de verdade
                // estão no jogo. O stringResource fica fora do
                // clearAndSetSemantics: ele não é contexto @Composable.
                val previewDescription = stringResource(R.string.controls_preview)
                Box(
                    Modifier
                        .fillMaxSize()
                        .clearAndSetSemantics {
                            contentDescription = previewDescription
                        },
                ) {
                    GamepadOverlay(
                        settings = effective,
                        onInput = { _, _ -> },
                        modifier = Modifier.fillMaxSize(),
                    )
                }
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
private fun ControlsSettings(
    settings: AppSettings,
    viewModel: AppViewModel,
    onOpenControlProfiles: () -> Unit,
    onOpenPhysicalGamepad: () -> Unit,
) {
    // Lista ao vivo (fluxo do ViewModel): conectar/desconectar um
    // controle atualiza aqui sem reabrir a tela. Antes era um
    // `remember { connectedGamepads() }` — foto do momento em que a
    // tela abriu. A lista carrega o id: dois controles iguais têm o
    // mesmo nome, e só o id distingue um do outro.
    val gamepads by viewModel.connectedGamepads.collectAsStateWithLifecycle()

    Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl)) {
        SectionCard(title = stringResource(R.string.profiles_title)) {
            ValueRow(
                title = stringResource(R.string.profiles_title),
                value = "",
                summary = stringResource(R.string.profiles_subtitle),
                leadingContent = { Icon(Icons.Filled.Gamepad, contentDescription = null) },
                trailingIcon = Icons.Filled.ChevronRight,
                onClick = onOpenControlProfiles,
            )
        }
        SectionCard(title = stringResource(R.string.controls_layout)) {
            TouchBasicRows(settings, viewModel)
            SwitchRow(
                title = stringResource(R.string.settings_analog_sticks),
                summary = stringResource(R.string.settings_analog_sticks_summary),
                checked = settings.analogSticksEnabled,
                onCheckedChange = viewModel::setAnalogSticksEnabled,
            )
        }
        // DirectInput real (A11): modo de saída do gamepad virtual —
        // Gamepad (DirectInput, padrão, zero teclado) ou Teclado/Mouse
        // (legado explícito, para jogos dirigidos a teclado).
        SectionCard(title = stringResource(R.string.pad_output_title)) {
            OptionPillRow(
                options = listOf(
                    stringResource(R.string.pad_output_gamepad),
                    stringResource(R.string.pad_output_keyboard_mouse),
                ),
                selectedIndex = if (settings.padOutputMode == PadOutputMode.KEYBOARD_MOUSE) 1 else 0,
                onSelected = { index ->
                    viewModel.setPadOutputMode(
                        if (index == 1) PadOutputMode.KEYBOARD_MOUSE else PadOutputMode.GAMEPAD,
                    )
                },
            )
            Text(
                text = stringResource(R.string.pad_output_summary),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(MaterialTheme.spacing.lg),
            )
        }
        SectionCard(title = stringResource(R.string.drawer_control_touch_mouse)) {
            Text(
                text = stringResource(R.string.touch_mouse_section_summary),
                // C3-05 (rodada 7): texto de apoio longo em bodyMedium.
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(MaterialTheme.spacing.lg),
            )
            TouchMouseRows(settings, viewModel)
        }
        SectionCard(title = stringResource(R.string.settings_gamepad)) {
            if (gamepads.isEmpty()) {
                Row(
                    modifier = Modifier.padding(MaterialTheme.spacing.xl),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Filled.Gamepad, contentDescription = null)
                    Spacer(Modifier.width(MaterialTheme.spacing.lg))
                    Text(
                        text = stringResource(R.string.controls_gamepad_none),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            } else {
                gamepads.forEach { device ->
                    Row(
                        modifier = Modifier.padding(horizontal = MaterialTheme.spacing.xl, vertical = MaterialTheme.spacing.md),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Filled.Gamepad, contentDescription = null)
                        Spacer(Modifier.width(MaterialTheme.spacing.lg))
                        Column {
                            Text(
                                text = stringResource(R.string.controls_gamepad_connected, device.name),
                                style = MaterialTheme.typography.bodyMedium,
                            )
                            Text(
                                text = stringResource(R.string.controls_gamepad_id, device.id),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            }
            ValueRow(
                title = stringResource(R.string.controls_gamepad_open),
                value = "",
                summary = stringResource(R.string.controls_gamepad_open_summary),
                onClick = onOpenPhysicalGamepad,
                trailingIcon = Icons.Filled.ChevronRight,
            )
        }
        Surface(
            shape = MaterialTheme.shapes.large,
            color = MaterialTheme.colorScheme.secondaryContainer,
            contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
        ) {
            Row(Modifier.padding(MaterialTheme.spacing.lg), verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Filled.Info, contentDescription = null)
                Spacer(Modifier.width(MaterialTheme.spacing.lg))
                Text(
                    text = stringResource(R.string.controls_input_limitation),
                    // C3-05 (rodada 7): texto longo de limitação em bodyMedium.
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
        }
    }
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
