@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)

package com.mdgemu.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.clickable
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import com.mdgemu.ui.theme.spacing
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.foundation.focusable
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import com.mdgemu.data.BindingCatalog
import com.mdgemu.data.BindingTarget
import com.mdgemu.data.ControlBinding
import com.mdgemu.data.ControlElement
import com.mdgemu.data.ControlElementShape
import com.mdgemu.data.ControlElementType
import com.mdgemu.data.ElementOptions
import com.mdgemu.ui.controls.ICON_CATALOG

/** Recentes do seletor (sessão do editor, E-17). */
object BindingRecents {
    val list = mutableStateListOf<ControlBinding>()
    fun push(b: ControlBinding) {
        list.removeAll { it == b }
        list.add(0, b)
        while (list.size > 12) list.removeAt(list.lastIndex)
    }
}

/**
 * Painel de propriedades do elemento (E-04): bottom sheet — nunca cobre
 * o elemento selecionado (ele continua visível atrás, na metade inferior
 * a folha cobre por design do M3; o usuário arrasta para expandir e o
 * canvas acima segue visível). Valores por slider E numéricos.
 */
@Composable
fun ElementPropertiesSheet(
    element: ControlElement,
    onSave: (ControlElement) -> Unit,
    onDismiss: () -> Unit,
    onOpenFullEditor: () -> Unit,
) {
    var draft by remember(element.id) { mutableStateOf(element) }
    var selectorOpen by remember { mutableStateOf(false) }

    ModalBottomSheet(onDismissRequest = onDismiss) {
        Column(Modifier.padding(horizontal = MaterialTheme.spacing.lg), verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm + MaterialTheme.spacing.xs / 2)) {
            val typeLabel = stringTypeLabel(draft.type)
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm)) {
                Text(
                    text = typeLabel,
                    style = MaterialTheme.typography.titleMedium,
                    modifier = Modifier.semantics { contentDescription = typeLabel },
                )
                Spacer10()
                TextButton(onClick = onOpenFullEditor) { Text(stringResourceFullEditor()) }
            }

            // Rótulo + ícone
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm)) {
                OutlinedTextField(
                    value = draft.label,
                    onValueChange = { draft = draft.copy(label = it.take(8)) },
                    label = { Text(stringResourceLabel()) },
                    singleLine = true,
                    modifier = Modifier.weight(1f),
                )
            }
            Row(horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xs * 1.5f)) {
                ICON_CATALOG.take(8).forEach { glyph ->
                    FilterChip(
                        selected = draft.icon == glyph,
                        onClick = {
                            draft = draft.copy(icon = if (draft.icon == glyph) null else glyph)
                        },
                        label = { Text(glyph) },
                    )
                }
            }

            sliderRow(
                label = stringResourcePosX(),
                value = draft.x,
                onValue = { v -> draft = draft.copy(x = v) },
                range = 0f..1f,
                steps = 99,
                format = { "%.2f".format(it) },
            )
            sliderRow(
                label = stringResourcePosY(),
                value = draft.y,
                onValue = { v -> draft = draft.copy(y = v) },
                range = 0f..1f,
                steps = 99,
                format = { "%.2f".format(it) },
            )
            sliderRow(
                label = stringResourceScale(),
                value = draft.scale,
                onValue = { v -> draft = draft.copy(scale = v) },
                range = 0.4f..4f,
                steps = 0,
                format = { "%.1f×".format(it) },
            )
            sliderRow(
                label = stringResourceOpacity(),
                value = draft.opacity,
                onValue = { v -> draft = draft.copy(opacity = v) },
                range = 0.1f..1f,
                steps = 0,
                format = { "%d%%".format((it * 100).toInt()) },
            )

            // Forma
            Row(horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xs * 1.5f)) {
                ControlElementShape.entries.forEach { shape ->
                    FilterChip(
                        selected = draft.shape == shape,
                        onClick = { draft = draft.copy(shape = shape) },
                        label = { Text(shapeLabel(shape)) },
                    )
                }
            }

            // Opções por tipo (E-09..E-13)
            if (draft.type == ControlElementType.BUTTON || draft.type == ControlElementType.RANGE_BUTTON) {
                optionSwitch(stringResourceToggle(), draft.toggle, onChange = { v -> draft = draft.copy(toggle = v) })
                if (!draft.toggle) {
                    sliderRow(
                        label = stringResourceHold(),
                        value = draft.holdMs / 1000f,
                        onValue = { draft = draft.copy(holdMs = (it * 1000).toInt()) },
                        range = 0f..3f,
                        steps = 5,
                        format = { _ -> if (draft.holdMs == 0) "—" else "%dms".format(draft.holdMs) },
                    )
                }
            }
            if (draft.type == ControlElementType.STICK || draft.type == ControlElementType.D_PAD) {
                optionSwitch(stringResourceEightDir(), draft.options.dpad8) { v ->
                    draft = draft.copy(options = draft.options.copy(dpad8 = v))
                }
            }
            if (draft.type == ControlElementType.STICK) {
                optionSwitch(stringResourceRightAxis(), draft.options.axis == 1) {
                    draft = draft.copy(options = draft.options.copy(axis = if (it) 1 else 0))
                }
                optionSwitch(stringResourceFloating(), draft.options.floating) { v ->
                    draft = draft.copy(options = draft.options.copy(floating = v))
                }
                optionSwitch(stringResourceDigital(), draft.options.digital) { v ->
                    draft = draft.copy(options = draft.options.copy(digital = v))
                }
                sliderRow(
                    label = stringResourceDeadzone(),
                    value = draft.options.deadzone,
                    onValue = { v -> draft = draft.copy(options = draft.options.copy(deadzone = v)) },
                    range = 0f..0.6f,
                    steps = 11,
                    format = { "%d%%".format((it * 100).toInt()) },
                )
                sliderRow(
                    label = stringResourceCurve(),
                    value = draft.options.curve,
                    onValue = { v -> draft = draft.copy(options = draft.options.copy(curve = v)) },
                    range = 0.5f..3f,
                    steps = 9,
                    format = { "%.1f".format(it) },
                )
            }
            if (draft.type == ControlElementType.TRACKPAD) {
                optionSwitch(stringResourceTapClick(), draft.options.tapClick) { v ->
                    draft = draft.copy(options = draft.options.copy(tapClick = v))
                }
                optionSwitch(stringResourceTwoFinger(), draft.options.twoFingerRightClick) { v ->
                    draft = draft.copy(options = draft.options.copy(twoFingerRightClick = v))
                }
                sliderRow(
                    label = stringResourceSensitivity(),
                    value = draft.options.sensitivity,
                    onValue = { v -> draft = draft.copy(options = draft.options.copy(sensitivity = v)) },
                    range = 0.25f..4f,
                    steps = 0,
                    format = { "%.2f×".format(it) },
                )
            }

            // Bindings (E-11: combo ≥4 — o seletor permite até 8)
            Text(stringResourceBindings(), style = MaterialTheme.typography.titleSmall)
            draft.bindings.forEachIndexed { idx, b ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    AssistChip(
                        onClick = { },
                        label = { Text("${idx + 1}. ${b.label} (${targetLabel(b.target)})") },
                    )
                    Spacer10()
                    TextButton(onClick = {
                        val list = draft.bindings.toMutableList()
                        list.removeAt(idx)
                        draft = draft.copy(bindings = list)
                    }) { Text(stringResourceRemove()) }
                }
            }
            if (draft.bindings.size < 8) {
                Button(onClick = { selectorOpen = true }) { Text(stringResourceAddBinding()) }
            }
            Text(
                text = stringResourceComboHint(),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            Row(horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm), modifier = Modifier.padding(bottom = MaterialTheme.spacing.touchTarget / 2)) {
                Button(onClick = { onSave(draft) }, enabled = draft != element) {
                    Text(stringResourceSave())
                }
                TextButton(onClick = onDismiss) { Text(stringResourceCancel()) }
            }
        }
    }

    if (selectorOpen) {
        BindingSelectorDialog(
            recent = BindingRecents.list.toList(),
            onSelect = {
                BindingRecents.push(it)
                val list = draft.bindings + it
                draft = draft.copy(bindings = list.take(8))
                selectorOpen = false
            },
            onDismiss = { selectorOpen = false },
        )
    }
}

private sealed interface SelTab
private data object TabRecent : SelTab
private data object TabKeyboard : SelTab
private data object TabMouse : SelTab
private data object TabGamepad : SelTab

/**
 * Seletor de binding (E-17): busca, categorias, teclado visual, recentes
 * e captura física (teclado OU gamepad, via [ControlBindingCapture]).
 */
@Composable
fun BindingSelectorDialog(
    recent: List<ControlBinding>,
    onSelect: (ControlBinding) -> Unit,
    onDismiss: () -> Unit,
) {
    var tab by remember { mutableStateOf<SelTab>(if (recent.isEmpty()) TabKeyboard else TabRecent) }
    var query by remember { mutableStateOf("") }
    var capturing by remember { mutableStateOf(false) }
    val focusRequester = remember { FocusRequester() }
    LaunchedEffect(capturing) { if (capturing) focusRequester.requestFocus() }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResourcePickBinding()) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm)) {
                Row(horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xs * 1.5f)) {
                    FilterChip(selected = tab == TabRecent, onClick = { tab = TabRecent }, label = { Text(stringResourceRecent()) })
                    FilterChip(selected = tab == TabKeyboard, onClick = { tab = TabKeyboard }, label = { Text(stringResourceCatKeyboard()) })
                    FilterChip(selected = tab == TabMouse, onClick = { tab = TabMouse }, label = { Text(stringResourceCatMouse()) })
                    FilterChip(selected = tab == TabGamepad, onClick = { tab = TabGamepad }, label = { Text(stringResourceCatGamepad()) })
                }
                if (tab != TabRecent) {
                    OutlinedTextField(
                        value = query,
                        onValueChange = { query = it },
                        singleLine = true,
                        label = { Text(stringResourceSearch()) },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                // Captura física (teclado OU controle): consumir a tecla
                // sempre em captura, como na tela dedicada.
                Column(
                    Modifier
                        .fillMaxWidth()
                        .heightIn(min = MaterialTheme.spacing.touchTarget + MaterialTheme.spacing.sm)
                        .focusRequester(focusRequester)
                        .focusable()
                        .onPreviewKeyEvent { event ->
                            if (!capturing) return@onPreviewKeyEvent false
                            if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent true
                            val native = event.nativeKeyEvent
                            if (native.repeatCount > 0 || ControlBindingCapture.isSystemKey(native.keyCode)) {
                                true
                            } else {
                                val binding = ControlBindingCapture.capture(native.keyCode, native.source)
                                if (binding != null) {
                                    capturing = false
                                    BindingRecents.push(binding)
                                    onSelect(binding)
                                }
                                true
                            }
                        },
                ) {
                    Button(onClick = { capturing = !capturing }) {
                        Text(if (capturing) stringResourceCapturing() else stringResourceCapture())
                    }
                }
                val options: List<ControlBinding> = when (tab) {
                    TabRecent -> recent
                    TabKeyboard -> BindingCatalog.KEYBOARD
                        .filter { query.isBlank() || it.label.contains(query, ignoreCase = true) }
                        .map { ControlBinding(BindingTarget.KEYBOARD, it.dik, it.label) }
                    TabMouse -> BindingCatalog.MOUSE
                        .filter { query.isBlank() || it.label.contains(query, ignoreCase = true) }
                        .map { ControlBinding(BindingTarget.MOUSE, it.code, it.label) }
                    TabGamepad -> BindingCatalog.GAMEPAD_BUTTONS
                        .filter { query.isBlank() || it.label.contains(query, ignoreCase = true) }
                        .map { ControlBinding(BindingTarget.GAMEPAD, it.code, it.label) }
                }
                // Teclado visual: grade de chips (E-17); demais: lista.
                if (tab == TabKeyboard) {
                    LazyVerticalGrid(
                        columns = GridCells.Adaptive(minSize = MaterialTheme.spacing.touchTarget + MaterialTheme.spacing.sm),
                        modifier = Modifier.heightIn(max = MaterialTheme.spacing.touchTarget * 6),
                    ) {
                        items(options) { b ->
                            FilterChip(
                                selected = false,
                                onClick = { BindingRecents.push(b); onSelect(b) },
                                label = { Text(b.label) },
                                modifier = Modifier.padding(MaterialTheme.spacing.xs / 2).sizeIn(minWidth = MaterialTheme.spacing.touchTarget, minHeight = MaterialTheme.spacing.touchTarget),
                            )
                        }
                    }
                } else {
                    LazyColumn(Modifier.heightIn(max = MaterialTheme.spacing.touchTarget * 6)) {
                        items(options) { b ->
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = MaterialTheme.spacing.touchTarget)
                                    .clickable { BindingRecents.push(b); onSelect(b) }
                                    .padding(horizontal = MaterialTheme.spacing.sm),
                            ) {
                                Text(b.label, style = MaterialTheme.typography.bodyLarge)
                            }
                        }
                    }
                }
            }
        },
        confirmButton = {},
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResourceCancel()) } },
    )
}

// --- helpers locais (strings do módulo; nenhum literal de tamanho novo) ---
@Composable
internal fun stringTypeLabel(type: ControlElementType): String = when (type) {
    ControlElementType.BUTTON -> androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_type_button)
    ControlElementType.STICK -> androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_type_stick)
    ControlElementType.D_PAD -> androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_type_dpad)
    ControlElementType.RANGE_BUTTON -> androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_type_range)
    ControlElementType.TRACKPAD -> androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_type_trackpad)
    ControlElementType.TRIGGER -> androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_type_trigger)
}

@Composable
internal fun shapeLabel(shape: ControlElementShape): String = when (shape) {
    ControlElementShape.CIRCLE -> androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_shape_circle)
    ControlElementShape.ROUND_RECT -> androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_shape_round)
    ControlElementShape.SQUARE -> androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_shape_square)
    ControlElementShape.RECT -> androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_shape_rect)
}

@Composable
internal fun targetLabel(target: BindingTarget): String = when (target) {
    BindingTarget.KEYBOARD -> androidx.compose.ui.res.stringResource(com.mdgemu.R.string.binding_cat_keyboard)
    BindingTarget.MOUSE -> androidx.compose.ui.res.stringResource(com.mdgemu.R.string.binding_cat_mouse)
    BindingTarget.GAMEPAD -> androidx.compose.ui.res.stringResource(com.mdgemu.R.string.binding_cat_gamepad)
}

@Composable
private fun sliderRow(
    label: String,
    value: Float,
    onValue: (Float) -> Unit,
    range: ClosedFloatingPointRange<Float>,
    steps: Int,
    format: (Float) -> String,
) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(label, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.size(width = MaterialTheme.spacing.touchTarget * 2 + MaterialTheme.spacing.sm, height = MaterialTheme.spacing.touchTarget / 2))
        Slider(value = value, onValueChange = onValue, valueRange = range, steps = steps, modifier = Modifier.weight(1f))
        Text(format(value), style = MaterialTheme.typography.bodyMedium, modifier = Modifier.size(width = MaterialTheme.spacing.touchTarget + MaterialTheme.spacing.sm, height = MaterialTheme.spacing.touchTarget / 2))
    }
}

@Composable
private fun optionSwitch(label: String, value: Boolean, onChange: (Boolean) -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
        Text(label, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
        Switch(checked = value, onCheckedChange = onChange)
    }
}

@Composable
private fun Spacer10() = androidx.compose.foundation.layout.Spacer(Modifier.size(MaterialTheme.spacing.sm + MaterialTheme.spacing.xs / 2))

@Composable private fun stringResourceLabel(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_element_label)
@Composable private fun stringResourceFullEditor(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_editor_open_full)
@Composable private fun stringResourcePosX(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_prop_x)
@Composable private fun stringResourcePosY(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_prop_y)
@Composable private fun stringResourceScale(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_prop_scale)
@Composable private fun stringResourceOpacity(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_prop_opacity)
@Composable private fun stringResourceToggle(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_prop_toggle)
@Composable private fun stringResourceHold(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_prop_hold)
@Composable private fun stringResourceEightDir(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_prop_eight_dir)
@Composable private fun stringResourceRightAxis(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_prop_right_axis)
@Composable private fun stringResourceFloating(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_prop_floating)
@Composable private fun stringResourceDigital(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_prop_digital)
@Composable private fun stringResourceDeadzone(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_prop_deadzone)
@Composable private fun stringResourceCurve(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_prop_curve)
@Composable private fun stringResourceTapClick(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_prop_tap_click)
@Composable private fun stringResourceTwoFinger(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_prop_two_finger)
@Composable private fun stringResourceSensitivity(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_prop_sensitivity)
@Composable private fun stringResourceBindings(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_prop_bindings)
@Composable private fun stringResourceRemove(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.action_remove)
@Composable private fun stringResourceAddBinding(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_binding_add)
@Composable private fun stringResourceComboHint(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_binding_combo_hint)
@Composable private fun stringResourceSave(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.action_save)
@Composable private fun stringResourceCancel(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.action_cancel)
@Composable private fun stringResourcePickBinding(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.control_binding_pick)
@Composable private fun stringResourceRecent(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.binding_cat_recent)
@Composable private fun stringResourceCatKeyboard(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.binding_cat_keyboard)
@Composable private fun stringResourceCatMouse(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.binding_cat_mouse)
@Composable private fun stringResourceCatGamepad(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.binding_cat_gamepad)
@Composable private fun stringResourceSearch(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.binding_search)
@Composable private fun stringResourceCapture(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.binding_capture)
@Composable private fun stringResourceCapturing(): String = androidx.compose.ui.res.stringResource(com.mdgemu.R.string.binding_capture_on)

/** Legenda do modo Testar (E-05): "rótulo (categoria)". */
@Composable
internal fun testTraceLabel(label: String, target: com.mdgemu.data.BindingTarget): String =
    androidx.compose.ui.res.stringResource(
        com.mdgemu.R.string.control_editor_test_hit,
        label,
        targetLabel(target),
    )
