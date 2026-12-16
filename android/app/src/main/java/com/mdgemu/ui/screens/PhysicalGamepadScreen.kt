package com.mdgemu.ui.screens

import android.view.InputDevice
import android.view.KeyEvent as AndroidKeyEvent
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.selectable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Gamepad
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.material3.rememberTopAppBarState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.foundation.focusable
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.mdgemu.AppViewModel
import com.mdgemu.EmuInput
import com.mdgemu.GamepadInput
import com.mdgemu.R
import com.mdgemu.data.PhysicalGamepadMapping
import com.mdgemu.ui.components.SectionCard
import com.mdgemu.ui.components.ValueRow
import com.mdgemu.ui.layout.MdgContentColumn
import com.mdgemu.ui.layout.MdgScreenScaffold
import com.mdgemu.ui.theme.spacing

/**
 * Configuração do controle físico (modelo Winlator), separada do overlay
 * virtual: detecção, controle ativo, mapeamento por botão e por eixo,
 * teste de entrada e volta ao padrão.
 *
 * A captura de botão é local: a linha fica "ouvindo" e o próximo botão do
 * controle vira o vínculo (onPreviewKeyEvent consome o evento antes de o
 * MainActivity traduzi-lo para a UI — apertar B capturando vincula B, não
 * volta). A captura de eixo passa pelo [MainActivity] (o MotionEvent não
 * chega ao Compose) e completa quando o usuário move um eixo; enquanto
 * captura, o movimento não vai ao guest nem move o foco.
 *
 * A sonda de entrada ([AppViewModel.lastProbeEvent]) só vive enquanto a
 * tela está aberta — fora daqui o caminho do jogo não muda.
 */
@Composable
fun PhysicalGamepadScreen(
    viewModel: AppViewModel,
    onBack: () -> Unit,
) {
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    val gamepads by viewModel.connectedGamepads.collectAsStateWithLifecycle()
    val lastProbe by viewModel.lastProbeEvent.collectAsStateWithLifecycle()
    val axisCapture by viewModel.axisCaptureTarget.collectAsStateWithLifecycle()
    // Botão ouvindo captura (ação do guest), ou null quando não há captura.
    var capturingButton by remember { mutableStateOf<Int?>(null) }
    val focusRequester = remember { FocusRequester() }

    DisposableEffect(Unit) {
        viewModel.setGamepadProbeActive(true)
        onDispose { viewModel.setGamepadProbeActive(false) }
    }
    LaunchedEffect(Unit) { focusRequester.requestFocus() }
    // Voltar do sistema com captura em andamento cancela a captura em vez
    // de sair da tela; sem captura, sai normalmente.
    BackHandler(enabled = capturingButton != null || axisCapture != null) {
        capturingButton = null
        viewModel.cancelAxisCapture()
    }

    val mapping = settings.physicalGamepadMapping
    // Com mais de um controle, o ativo é o selecionado — ou o primeiro,
    // no automático. Sem seleção não há "ativo" para exibir.
    val activeId = settings.physicalGamepadActiveId
    val effectiveActiveId = if (activeId == -1) gamepads.firstOrNull()?.id else activeId

    // Rodada 7 (C3-06): esqueleto da receita — barra pinned; os modificadores
    // de captura de tecla (foco + onPreviewKeyEvent) vão junto do container
    // de conteúdo, que continua rolando.
    val scrollBehavior = TopAppBarDefaults.pinnedScrollBehavior(rememberTopAppBarState())

    MdgScreenScaffold(
        title = stringResource(R.string.physical_gamepad_title),
        onBack = onBack,
        scrollBehavior = scrollBehavior,
    ) { inner ->
        MdgContentColumn(
            inner = inner,
            scrollBehavior = scrollBehavior,
            modifier = Modifier
                .focusRequester(focusRequester)
                .focusable()
                .onPreviewKeyEvent { event ->
                    val control = capturingButton ?: return@onPreviewKeyEvent false
                    if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                    val native = event.nativeKeyEvent
                    if (native.repeatCount != 0) return@onPreviewKeyEvent true
                    if (native.keyCode == AndroidKeyEvent.KEYCODE_ESCAPE) {
                        capturingButton = null
                        return@onPreviewKeyEvent true
                    }
                    if (!isGamepadKey(native)) return@onPreviewKeyEvent false
                    viewModel.setPhysicalGamepadButton(control, native.keyCode)
                    capturingButton = null
                    true
                },
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl),
        ) {
            SectionCard(title = stringResource(R.string.physical_gamepad_devices)) {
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
                    if (gamepads.size > 1) {
                        DeviceRow(
                            name = stringResource(R.string.physical_gamepad_auto),
                            deviceId = null,
                            selected = activeId == -1,
                            onSelect = { viewModel.setActiveGamepad(-1) },
                        )
                    }
                    gamepads.forEach { device ->
                        DeviceRow(
                            name = device.name,
                            deviceId = device.id,
                            selected = effectiveActiveId == device.id,
                            // Um só controle não precisa de seleção: já é o
                            // ativo (automático) e o toque não faz nada.
                            onSelect = if (gamepads.size > 1) {
                                { viewModel.setActiveGamepad(device.id) }
                            } else {
                                null
                            },
                        )
                    }
                }
            }

            SectionCard(title = stringResource(R.string.physical_gamepad_buttons)) {
                PhysicalGamepadMapping.MAPPABLE_BUTTONS.forEach { control ->
                    val listening = capturingButton == control
                    ValueRow(
                        title = stringResource(BUTTON_LABEL_RES.getValue(control)),
                        value = when {
                            listening -> stringResource(R.string.physical_gamepad_listening)
                            else -> mapping.keyCodeFor(control)?.let(GamepadInput::keyLabel)
                                ?: stringResource(R.string.physical_gamepad_unbound)
                        },
                        onClick = {
                            capturingButton = if (listening) null else control
                        },
                    )
                }
            }

            SectionCard(title = stringResource(R.string.physical_gamepad_axes)) {
                PhysicalGamepadMapping.MAPPABLE_STICK_AXES.forEach { (stick, axisIndex) ->
                    val listening = axisCapture == (stick to axisIndex)
                    val (currentX, currentY) = mapping.stickAxes(stick)
                    ValueRow(
                        title = stringResource(
                            R.string.physical_stick_axis,
                            stringResource(
                                if (stick == EmuInput.STICK_LEFT) {
                                    R.string.physical_stick_left
                                } else {
                                    R.string.physical_stick_right
                                },
                            ),
                            if (axisIndex == 0) "X" else "Y",
                        ),
                        value = when {
                            listening -> stringResource(R.string.physical_gamepad_listening_axis)
                            else -> GamepadInput.axisLabel(if (axisIndex == 0) currentX else currentY)
                        },
                        onClick = {
                            if (listening) viewModel.cancelAxisCapture()
                            else viewModel.startAxisCapture(stick, axisIndex)
                        },
                    )
                }
                Text(
                    text = stringResource(R.string.physical_gamepad_triggers_note),
                    // C3-05 (rodada 7): nota longa de apoio em bodyMedium.
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(
                        start = MaterialTheme.spacing.xl,
                        end = MaterialTheme.spacing.xl,
                        top = MaterialTheme.spacing.sm,
                        bottom = MaterialTheme.spacing.xl,
                    ),
                )
            }

            SectionCard(title = stringResource(R.string.physical_gamepad_test)) {
                Text(
                    text = if (lastProbe == null) {
                        stringResource(R.string.physical_gamepad_test_hint)
                    } else {
                        stringResource(
                            R.string.physical_gamepad_test_last,
                            if (lastProbe?.detail != null) {
                                "${lastProbe?.label} (${lastProbe?.detail})"
                            } else {
                                lastProbe?.label.orEmpty()
                            },
                        )
                    },
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(MaterialTheme.spacing.xl),
                )
            }

            OutlinedButton(
                onClick = { viewModel.resetPhysicalGamepadMapping() },
                // C3-03 (rodada 7): alvo de toque mínimo 48dp.
                modifier = Modifier.fillMaxWidth().heightIn(min = MaterialTheme.spacing.touchTarget),
            ) {
                Text(stringResource(R.string.physical_gamepad_reset))
            }
        }
    }
}

@Composable
private fun DeviceRow(
    name: String,
    deviceId: Int?,
    selected: Boolean,
    onSelect: (() -> Unit)?,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            // C3-02 (rodada 7): a fileira INTEIRA é o alvo de toque (mínimo
            // 48dp) e funde rótulo + rádio no TalkBack — antes só o círculo
            // do RadioButton era tocável e o rótulo ficava fora da árvore.
            .heightIn(min = MaterialTheme.spacing.touchTarget)
            .then(
                if (onSelect != null) {
                    Modifier
                        .semantics(mergeDescendants = true) {}
                        .selectable(
                            selected = selected,
                            onClick = onSelect,
                            role = Role.RadioButton,
                        )
                } else {
                    Modifier
                },
            )
            .padding(horizontal = MaterialTheme.spacing.xl, vertical = MaterialTheme.spacing.md),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (onSelect != null) {
            RadioButton(selected = selected, onClick = null)
            Spacer(Modifier.width(MaterialTheme.spacing.md))
        } else {
            Icon(Icons.Filled.Gamepad, contentDescription = null)
            Spacer(Modifier.width(MaterialTheme.spacing.lg))
        }
        Column(Modifier.weight(1f)) {
            Text(text = name, style = MaterialTheme.typography.bodyMedium)
            if (deviceId != null) {
                Text(
                    text = stringResource(R.string.controls_gamepad_id, deviceId),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        if (selected) {
            Text(
                text = stringResource(R.string.physical_gamepad_active),
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.primary,
            )
        }
    }
}

/** Tecla de gamepad (fonte do evento ou código conhecido): alguns controles reportam source KEYBOARD. */
private fun isGamepadKey(event: AndroidKeyEvent): Boolean {
    if (event.source and (InputDevice.SOURCE_GAMEPAD or InputDevice.SOURCE_JOYSTICK) != 0) {
        return true
    }
    return event.keyCode in GAMEPAD_KEY_CODES
}

private val GAMEPAD_KEY_CODES: Set<Int> = setOf(
    AndroidKeyEvent.KEYCODE_DPAD_UP,
    AndroidKeyEvent.KEYCODE_DPAD_DOWN,
    AndroidKeyEvent.KEYCODE_DPAD_LEFT,
    AndroidKeyEvent.KEYCODE_DPAD_RIGHT,
    AndroidKeyEvent.KEYCODE_DPAD_CENTER,
    AndroidKeyEvent.KEYCODE_BUTTON_A,
    AndroidKeyEvent.KEYCODE_BUTTON_B,
    AndroidKeyEvent.KEYCODE_BUTTON_C,
    AndroidKeyEvent.KEYCODE_BUTTON_X,
    AndroidKeyEvent.KEYCODE_BUTTON_Y,
    AndroidKeyEvent.KEYCODE_BUTTON_Z,
    AndroidKeyEvent.KEYCODE_BUTTON_L1,
    AndroidKeyEvent.KEYCODE_BUTTON_R1,
    AndroidKeyEvent.KEYCODE_BUTTON_L2,
    AndroidKeyEvent.KEYCODE_BUTTON_R2,
    AndroidKeyEvent.KEYCODE_BUTTON_THUMBL,
    AndroidKeyEvent.KEYCODE_BUTTON_THUMBR,
    AndroidKeyEvent.KEYCODE_BUTTON_START,
    AndroidKeyEvent.KEYCODE_BUTTON_SELECT,
    AndroidKeyEvent.KEYCODE_BUTTON_MODE,
)

private val BUTTON_LABEL_RES: Map<Int, Int> = mapOf(
    EmuInput.DPAD_UP to R.string.physical_button_dpad_up,
    EmuInput.DPAD_DOWN to R.string.physical_button_dpad_down,
    EmuInput.DPAD_LEFT to R.string.physical_button_dpad_left,
    EmuInput.DPAD_RIGHT to R.string.physical_button_dpad_right,
    EmuInput.BUTTON_A to R.string.physical_button_a,
    EmuInput.BUTTON_B to R.string.physical_button_b,
    EmuInput.BUTTON_X to R.string.physical_button_x,
    EmuInput.BUTTON_Y to R.string.physical_button_y,
    EmuInput.SHOULDER_L to R.string.physical_button_shoulder_l,
    EmuInput.SHOULDER_R to R.string.physical_button_shoulder_r,
    EmuInput.START to R.string.physical_button_start,
    EmuInput.SELECT to R.string.physical_button_select,
)
