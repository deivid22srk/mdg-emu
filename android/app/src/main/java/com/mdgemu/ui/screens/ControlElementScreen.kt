package com.mdgemu.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.foundation.focusable
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import com.mdgemu.R
import com.mdgemu.data.BindingTarget
import com.mdgemu.data.ControlElement
import com.mdgemu.data.ControlElementShape
import com.mdgemu.ui.components.LabeledSlider
import com.mdgemu.ui.components.MovePad
import com.mdgemu.ui.components.OptionPillRow
import com.mdgemu.ui.components.SectionCard
import com.mdgemu.ui.components.SettingsDivider
import com.mdgemu.ui.components.SwitchRow
import com.mdgemu.ui.components.ValueRow
import com.mdgemu.ui.theme.spacing
import kotlin.math.roundToInt

// Escala do elemento: mesma faixa do editor antigo (0,5×–3×).
private const val SCALE_MIN = 0.5f
private const val SCALE_MAX = 3f

// Opacidade: mesma faixa da opacidade do touch (15%–100%).
private const val OPACITY_MIN = 0.15f
private const val OPACITY_MAX = 1f

/**
 * Tela dedicada de um controle (frente 3), rota
 * `controlElement/{profileId}/{elementId}`: o canvas navega para cá ao
 * tocar num controle; Salvar volta ao canvas com o elemento atualizado.
 *
 * Edita uma cópia de trabalho e só entrega em [onSave] — voltar sem
 * salvar (com alterações) pede confirmação de descarte. O tipo é só
 * leitura depois de criado: para trocar o tipo, exclui e cria outro.
 *
 * Ligação com captura: tocar "Capturar ligação" entra em escuta e a
 * próxima tecla (teclado físico/IME) ou botão do gamepad físico vira a
 * ligação ([ControlBindingCapture]); várias ligações são permitidas.
 */
@Composable
fun ControlElementScreen(
    element: ControlElement,
    onSave: (ControlElement) -> Unit,
    onDelete: () -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    var draft by remember { mutableStateOf(element) }
    val dirty = draft != element
    var deleteDialogOpen by remember { mutableStateOf(false) }
    var discardDialogOpen by remember { mutableStateOf(false) }
    var listening by remember { mutableStateOf(false) }
    var captureError by remember { mutableStateOf(false) }
    val focusRequester = remember { FocusRequester() }
    val focusManager = LocalFocusManager.current

    fun saveAndBack() {
        onSave(draft)
        onBack()
    }

    fun back() {
        if (dirty) {
            discardDialogOpen = true
        } else {
            onBack()
        }
    }

    BackHandler { back() }

    // Ao entrar em escuta, o foco vai para a área de captura: sem um item
    // focado, o Compose não despacha teclas para a tela e o MainActivity
    // traduziria BUTTON_A em clique e BUTTON_B em voltar antes da captura.
    LaunchedEffect(listening) {
        if (listening) {
            focusRequester.requestFocus()
        }
    }

    // Escuta de teclas na raiz: o onPreviewKeyEvent do ancestral dispara
    // antes do item focado. Fora da escuta, tudo passa (o campo de rótulo
    // digita, o D-pad navega, B volta). Em escuta, a primeira tecla vira
    // ligação e a captura fecha; tecla não reconhecida segue em escuta.
    // A tecla é consumida mesmo sem reconhecer, para não vazar para a UI
    // (um B perdido aqui voltaria a tela no meio da captura).
    val handleKeyEvent: (KeyEvent) -> Boolean = { event ->
        if (!listening) {
            false
        } else if (event.type != KeyEventType.KeyDown) {
            false
        } else {
            val native = event.nativeKeyEvent
            if (native.repeatCount > 0 || ControlBindingCapture.isSystemKey(native.keyCode)) {
                false
            } else {
                val binding = ControlBindingCapture.capture(
                    native.keyCode,
                    native.source,
                    native.unicodeChar,
                )
                if (binding == null) {
                    captureError = true
                    true
                } else {
                    if (binding !in draft.bindings) {
                        draft = draft.copy(bindings = draft.bindings + binding)
                    }
                    captureError = false
                    listening = false
                    true
                }
            }
        }
    }

    val typeLabel = controlElementTypeLabel(draft.type)
    val title = draft.label.ifBlank { typeLabel }

    Scaffold(
        modifier = modifier,
        contentWindowInsets = WindowInsets(0, 0, 0, 0),
        topBar = {
            TopAppBar(
                title = {
                    Text(
                        text = title,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.semantics { heading() },
                    )
                },
                navigationIcon = {
                    IconButton(onClick = { back() }) {
                        Icon(
                            Icons.AutoMirrored.Filled.ArrowBack,
                            contentDescription = stringResource(R.string.action_back),
                        )
                    }
                },
                actions = {
                    TextButton(onClick = { saveAndBack() }) {
                        Text(stringResource(R.string.action_save))
                    }
                },
            )
        },
    ) { inner ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(inner)
                .verticalScroll(rememberScrollState())
                .onPreviewKeyEvent(handleKeyEvent),
        ) {
            Column(
                modifier = Modifier.padding(MaterialTheme.spacing.xl),
                verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl),
            ) {
                SectionCard(title = stringResource(R.string.control_element_appearance)) {
                    ValueRow(
                        title = stringResource(R.string.control_element_type),
                        value = typeLabel,
                        summary = stringResource(R.string.control_element_type_locked),
                    )
                    SettingsDivider()
                    Column(
                        modifier = Modifier.padding(MaterialTheme.spacing.xl),
                        verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
                    ) {
                        Text(
                            text = stringResource(R.string.control_element_shape),
                            style = MaterialTheme.typography.bodyMedium,
                        )
                        OptionPillRow(
                            options = listOf(
                                stringResource(R.string.control_shape_circle),
                                stringResource(R.string.control_shape_round_rect),
                            ),
                            selectedIndex = if (draft.shape == ControlElementShape.CIRCLE) 0 else 1,
                            onSelected = { index ->
                                draft = draft.copy(
                                    shape = if (index == 0) {
                                        ControlElementShape.CIRCLE
                                    } else {
                                        ControlElementShape.ROUND_RECT
                                    },
                                )
                            },
                        )
                    }
                    LabeledSlider(
                        label = stringResource(R.string.control_element_scale),
                        valueLabel = stringResource(
                            R.string.control_element_scale_value,
                            (draft.scale * 100).roundToInt(),
                        ),
                    ) {
                        Slider(
                            value = draft.scale,
                            onValueChange = { draft = draft.copy(scale = it) },
                            valueRange = SCALE_MIN..SCALE_MAX,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                    LabeledSlider(
                        label = stringResource(R.string.control_element_opacity),
                        valueLabel = stringResource(
                            R.string.control_element_opacity_value,
                            (draft.opacity * 100).roundToInt(),
                        ),
                    ) {
                        Slider(
                            value = draft.opacity,
                            onValueChange = { draft = draft.copy(opacity = it) },
                            valueRange = OPACITY_MIN..OPACITY_MAX,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                }

                SectionCard(title = stringResource(R.string.control_element_behavior)) {
                    Column(
                        modifier = Modifier.padding(MaterialTheme.spacing.xl),
                        verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
                    ) {
                        OutlinedTextField(
                            value = draft.label,
                            onValueChange = { draft = draft.copy(label = it) },
                            label = { Text(stringResource(R.string.control_element_label)) },
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                            keyboardActions = KeyboardActions(
                                onDone = { focusManager.clearFocus() },
                            ),
                            // Focar o rótulo para digitar cancela a escuta:
                            // sem isto, a primeira tecla digitada viraria
                            // ligação em vez de texto.
                            modifier = Modifier.fillMaxWidth().onFocusChanged {
                                if (it.isFocused && listening) {
                                    listening = false
                                }
                            },
                        )
                    }
                    SettingsDivider()
                    SwitchRow(
                        title = stringResource(R.string.control_element_toggle),
                        summary = stringResource(R.string.control_element_toggle_summary),
                        checked = draft.toggle,
                        onCheckedChange = { draft = draft.copy(toggle = it) },
                    )
                    SettingsDivider()
                    SwitchRow(
                        title = stringResource(R.string.control_element_visible),
                        summary = stringResource(R.string.control_element_visible_summary),
                        checked = draft.visible,
                        onCheckedChange = { draft = draft.copy(visible = it) },
                    )
                }

                SectionCard(title = stringResource(R.string.control_element_position)) {
                    MovePad(
                        positionText = stringResource(
                            R.string.drawer_position,
                            (draft.x * 100).roundToInt(),
                            (draft.y * 100).roundToInt(),
                        ),
                        onMove = { dx, dy ->
                            draft = draft.copy(
                                x = (draft.x + dx).coerceIn(0f, 1f),
                                y = (draft.y + dy).coerceIn(0f, 1f),
                            )
                        },
                        modifier = Modifier.padding(MaterialTheme.spacing.xl),
                    )
                }

                SectionCard(title = stringResource(R.string.control_element_bindings)) {
                    Column(
                        modifier = Modifier.padding(MaterialTheme.spacing.xl),
                        verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
                    ) {
                        if (draft.bindings.isEmpty()) {
                            Text(
                                text = stringResource(R.string.control_element_no_bindings),
                                style = MaterialTheme.typography.bodyMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        } else {
                            draft.bindings.forEach { binding ->
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(
                                        MaterialTheme.spacing.sm,
                                    ),
                                ) {
                                    Text(
                                        text = binding.label,
                                        style = MaterialTheme.typography.bodyLarge,
                                        modifier = Modifier.weight(1f),
                                    )
                                    Text(
                                        text = stringResource(
                                            if (binding.target == BindingTarget.KEYBOARD) {
                                                R.string.control_element_binding_keyboard
                                            } else {
                                                R.string.control_element_binding_gamepad
                                            },
                                        ),
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                    IconButton(
                                        onClick = {
                                            draft = draft.copy(
                                                bindings = draft.bindings - binding,
                                            )
                                        },
                                    ) {
                                        Icon(
                                            Icons.Filled.Close,
                                            contentDescription = stringResource(
                                                R.string.control_element_binding_clear,
                                                binding.label,
                                            ),
                                        )
                                    }
                                }
                            }
                        }
                        OutlinedButton(
                            onClick = {
                                if (listening) {
                                    listening = false
                                } else {
                                    captureError = false
                                    listening = true
                                }
                            },
                            modifier = Modifier.fillMaxWidth().sizeIn(
                                minHeight = MaterialTheme.spacing.touchTarget,
                            ),
                        ) {
                            Text(
                                stringResource(
                                    if (listening) {
                                        R.string.action_cancel
                                    } else {
                                        R.string.control_element_capture
                                    },
                                ),
                            )
                        }
                        if (listening) {
                            Box(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .focusRequester(focusRequester)
                                    .focusable(),
                            ) {
                                Text(
                                    text = stringResource(R.string.control_element_listening),
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = MaterialTheme.colorScheme.primary,
                                    // C3-09 (rodada 7): o TalkBack anuncia a
                                    // mudança de estado ("ouvindo") sem
                                    // precisar focar a linha de novo.
                                    modifier = Modifier.semantics {
                                        liveRegion = LiveRegionMode.Polite
                                    },
                                )
                            }
                        }
                        if (captureError) {
                            Text(
                                text = stringResource(R.string.control_element_binding_unknown),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.error,
                            )
                        }
                    }
                }

                OutlinedButton(
                    onClick = { deleteDialogOpen = true },
                    modifier = Modifier.fillMaxWidth().sizeIn(
                        minHeight = MaterialTheme.spacing.touchTarget,
                    ),
                    colors = ButtonDefaults.outlinedButtonColors(
                        contentColor = MaterialTheme.colorScheme.error,
                    ),
                ) {
                    Text(stringResource(R.string.control_element_delete))
                }
            }
        }
    }

    if (deleteDialogOpen) {
        AlertDialog(
            onDismissRequest = { deleteDialogOpen = false },
            title = { Text(stringResource(R.string.control_element_delete_title)) },
            text = {
                Text(stringResource(R.string.control_element_delete_text, title))
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        deleteDialogOpen = false
                        onDelete()
                        onBack()
                    },
                ) {
                    Text(stringResource(R.string.action_delete))
                }
            },
            dismissButton = {
                TextButton(onClick = { deleteDialogOpen = false }) {
                    Text(stringResource(R.string.action_cancel))
                }
            },
        )
    }

    if (discardDialogOpen) {
        AlertDialog(
            onDismissRequest = { discardDialogOpen = false },
            title = { Text(stringResource(R.string.control_element_discard_title)) },
            text = { Text(stringResource(R.string.control_element_discard_text)) },
            confirmButton = {
                TextButton(
                    onClick = {
                        discardDialogOpen = false
                        onBack()
                    },
                ) {
                    Text(stringResource(R.string.action_discard))
                }
            },
            dismissButton = {
                TextButton(onClick = { discardDialogOpen = false }) {
                    Text(stringResource(R.string.action_cancel))
                }
            },
        )
    }
}
