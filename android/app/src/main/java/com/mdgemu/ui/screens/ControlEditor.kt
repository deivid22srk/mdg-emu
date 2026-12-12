package com.mdgemu.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowLeft
import androidx.compose.material.icons.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Slider
import androidx.compose.material3.SuggestionChip
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import com.mdgemu.EmuInput
import com.mdgemu.R
import com.mdgemu.data.ButtonKind
import com.mdgemu.data.ClusterOffset
import com.mdgemu.data.ControlButton
import com.mdgemu.data.ControlMode
import com.mdgemu.data.GamepadCluster
import com.mdgemu.data.GamepadLayout
import com.mdgemu.data.KEY_CATALOG
import com.mdgemu.data.KeyGroup
import com.mdgemu.data.KeyboardLayout
import com.mdgemu.ui.components.ControlKeyMetrics
import com.mdgemu.ui.components.SectionCard
import com.mdgemu.ui.components.SwitchRow
import com.mdgemu.ui.theme.spacing
import java.util.UUID
import kotlin.math.roundToInt

/**
 * Editor de layout dos controles, dentro do drawer (nível 3). Um editor por
 * modo: no teclado, os botões são as teclas; no gamepad, os botões extras
 * mais os clusters do overlay (D-pad, botões, analógicos, ombros, sistema)
 * como fantasmas arrastáveis.
 *
 * - Arrastar um botão move (e seleciona); tocar seleciona sem mover.
 * - O botão selecionado ganha slider de tamanho e botão Remover.
 * - Adicionar: chips do catálogo de teclas (agrupado) e, no gamepad, das
 *   ações do gamepad.
 * - "Restaurar padrão" volta o layout do modo ao padrão.
 * - "Só deste jogo" (o mesmo padrão do override de tamanho do touch):
 *   ligado, o layout vira override do jogo; desligado, volta ao global.
 *
 * As edições trabalham numa cópia e só persistem ao fim do gesto
 * (soltar o arraste, trocar o slider, remover/adicionar) — para não
 * escrever no DataStore a cada pixel. A prévia é aproximada: o canvas é
 * 16:9 e as posições são frações da tela, então o layout vale em qualquer
 * tamanho de tela.
 */
@Composable
fun ControlEditorScreen(
    mode: ControlMode,
    keyboardLayout: KeyboardLayout,
    gamepadLayout: GamepadLayout,
    perGame: Boolean,
    onPerGameChange: (Boolean) -> Unit,
    onSaveKeyboardGlobal: (KeyboardLayout) -> Unit,
    onSaveKeyboardOverride: (KeyboardLayout?) -> Unit,
    onSaveGamepadGlobal: (GamepadLayout) -> Unit,
    onSaveGamepadOverride: (GamepadLayout?) -> Unit,
) {
    var kbd by remember { mutableStateOf(keyboardLayout) }
    var pad by remember { mutableStateOf(gamepadLayout) }
    var selectedId by remember { mutableStateOf<String?>(null) }

    fun persist() {
        if (mode == ControlMode.KEYBOARD) {
            if (perGame) onSaveKeyboardOverride(kbd) else onSaveKeyboardGlobal(kbd)
        } else {
            if (perGame) onSaveGamepadOverride(pad) else onSaveGamepadGlobal(pad)
        }
    }
    val persistNow by rememberUpdatedState(::persist)

    val selectedButton: ControlButton? = remember(mode, kbd, pad, selectedId) {
        if (mode == ControlMode.KEYBOARD) {
            kbd.buttons.firstOrNull { it.id == selectedId }
        } else {
            pad.extras.firstOrNull { it.id == selectedId }
        }
    }
    val selectedCluster: GamepadCluster? = remember(selectedId) {
        selectedId?.removePrefix("cluster:")?.let(GamepadCluster::fromId)
    }

    // Mover sem persistir (arraste: persiste só ao soltar) e mover com
    // persistência imediata (botões de mover e ações de acessibilidade:
    // cada toque é uma edição completa).
    fun moveButton(id: String, dx: Float, dy: Float) {
        if (mode == ControlMode.KEYBOARD) {
            kbd = kbd.copy(buttons = kbd.buttons.map {
                if (it.id == id) it.copy(
                    x = (it.x + dx).coerceIn(0f, 1f),
                    y = (it.y + dy).coerceIn(0f, 1f),
                ) else it
            })
        } else {
            pad = pad.copy(extras = pad.extras.map {
                if (it.id == id) it.copy(
                    x = (it.x + dx).coerceIn(0f, 1f),
                    y = (it.y + dy).coerceIn(0f, 1f),
                ) else it
            })
        }
    }

    fun moveCluster(cluster: GamepadCluster, dx: Float, dy: Float) {
        val current = pad.offsetFor(cluster)
        val next = ClusterOffset(
            x = (current.x + dx).coerceIn(-0.2f, 0.2f),
            y = (current.y + dy).coerceIn(-0.2f, 0.2f),
        )
        pad = pad.copy(offsets = pad.offsets + (cluster to next))
    }

    fun moveButtonCommitted(id: String, dx: Float, dy: Float) {
        moveButton(id, dx, dy)
        persistNow()
    }

    fun moveClusterCommitted(cluster: GamepadCluster, dx: Float, dy: Float) {
        moveCluster(cluster, dx, dy)
        persistNow()
    }

    // Sem verticalScroll próprio: o editor é composto DENTRO do Column
    // com rolagem do drawer (GameDrawerSheet). Um scroll dentro de outro
    // mede o interno com altura infinita e derruba o app com
    // IllegalStateException — foi o crash ao abrir o editor. O scroll do
    // drawer já rola esta página inteira.
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
    ) {
        Text(
            text = stringResource(R.string.drawer_editor_hint),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )

        SwitchRow(
            title = stringResource(R.string.drawer_layout_this_game),
            summary = stringResource(R.string.drawer_layout_this_game_summary),
            checked = perGame,
            onCheckedChange = onPerGameChange,
        )

        EditorCanvas(
            mode = mode,
            keyboardLayout = kbd,
            gamepadLayout = pad,
            selectedId = selectedId,
            onSelect = { selectedId = it },
            onMoveButton = ::moveButton,
            onMoveCluster = ::moveCluster,
            onNudgeButton = ::moveButtonCommitted,
            onNudgeCluster = ::moveClusterCommitted,
            onDragEnd = { persistNow() },
        )

        if (selectedButton != null) {
            SectionCard(title = selectedButton.label) {
                Column(
                    modifier = Modifier.padding(MaterialTheme.spacing.xl),
                    verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
                ) {
                // Rótulo + valor falados junto com o controle: sem o merge,
                // o Slider anunciava só a fração do intervalo (0,5–3 vira
                // "67%"), não o tamanho real ("150%"). A ação de ajuste
                // sobrevive ao merge. O stringResource fica fora do bloco
                // semantics: ele não é contexto @Composable.
                val sizeValueDescription = stringResource(
                    R.string.drawer_key_size_value,
                    (selectedButton.size * 100).roundToInt(),
                )
                Column(
                    modifier = Modifier.semantics(mergeDescendants = true) {
                        contentDescription = sizeValueDescription
                    },
                    verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
                ) {
                    Text(
                        text = stringResource(R.string.drawer_key_size),
                        style = MaterialTheme.typography.bodyMedium,
                    )
                    Slider(
                        value = selectedButton.size,
                        onValueChange = { size ->
                            val update: (ControlButton) -> ControlButton =
                                { it.copy(size = size) }
                            if (mode == ControlMode.KEYBOARD) {
                                kbd = kbd.copy(buttons = kbd.buttons.map {
                                    if (it.id == selectedButton.id) update(it) else it
                                })
                            } else {
                                pad = pad.copy(extras = pad.extras.map {
                                    if (it.id == selectedButton.id) update(it) else it
                                })
                            }
                        },
                        onValueChangeFinished = { persistNow() },
                        valueRange = 0.5f..3f,
                    )
                }
                MovePad(
                    positionText = stringResource(
                        R.string.drawer_position,
                        (selectedButton.x * 100).roundToInt(),
                        (selectedButton.y * 100).roundToInt(),
                    ),
                    onMove = { dx, dy -> moveButtonCommitted(selectedButton.id, dx, dy) },
                )
                OutlinedButton(
                    onClick = {
                        if (mode == ControlMode.KEYBOARD) {
                            kbd = kbd.copy(buttons = kbd.buttons.filterNot {
                                it.id == selectedButton.id
                            })
                        } else {
                            pad = pad.copy(extras = pad.extras.filterNot {
                                it.id == selectedButton.id
                            })
                        }
                        selectedId = null
                        persistNow()
                    },
                ) {
                    Text(stringResource(R.string.settings_driver_remove))
                }
                }
            }
        }
        if (selectedCluster != null && mode == ControlMode.GAMEPAD) {
            SectionCard(title = clusterLabel(selectedCluster)) {
                SwitchRow(
                    title = stringResource(R.string.drawer_cluster_visible),
                    summary = stringResource(R.string.drawer_cluster_visible_summary),
                    checked = selectedCluster !in pad.hiddenClusters,
                    onCheckedChange = { visible ->
                        pad = pad.copy(
                            hiddenClusters = if (visible) {
                                pad.hiddenClusters - selectedCluster
                            } else {
                                pad.hiddenClusters + selectedCluster
                            },
                        )
                        persistNow()
                    },
                )
                // Posição do cluster = âncora + deslocamento editado.
                val clusterOffset = pad.offsetFor(selectedCluster)
                val clusterAnchor = clusterAnchor(selectedCluster)
                MovePad(
                    positionText = stringResource(
                        R.string.drawer_position,
                        ((clusterAnchor.x + clusterOffset.x) * 100).roundToInt(),
                        ((clusterAnchor.y + clusterOffset.y) * 100).roundToInt(),
                    ),
                    onMove = { dx, dy -> moveClusterCommitted(selectedCluster, dx, dy) },
                    modifier = Modifier.padding(
                        horizontal = MaterialTheme.spacing.lg,
                        vertical = MaterialTheme.spacing.sm,
                    ),
                )
            }
        }

        SectionCard(title = stringResource(R.string.drawer_add_button)) {
            Column(
                modifier = Modifier.padding(MaterialTheme.spacing.xl),
                verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
            ) {
            if (mode == ControlMode.GAMEPAD) {
                Text(
                    text = stringResource(R.string.drawer_add_gamepad_actions),
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
                    verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
                ) {
                    for ((code, label) in GAMEPAD_ACTION_DEFS) {
                        SuggestionChip(
                            onClick = {
                                pad = pad.copy(
                                    extras = pad.extras + ControlButton(
                                        id = "btn-${UUID.randomUUID()}",
                                        kind = ButtonKind.GAMEPAD,
                                        code = code,
                                        label = label,
                                        x = 0.5f,
                                        y = 0.5f,
                                    ),
                                )
                                persistNow()
                            },
                            label = { Text(label) },
                        )
                    }
                }
            }
            for (group in KeyGroup.entries) {
                Text(
                    text = keyGroupLabel(group),
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(top = MaterialTheme.spacing.sm),
                )
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
                    verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
                ) {
                    for (key in KEY_CATALOG.filter { it.group == group }) {
                        SuggestionChip(
                            onClick = {
                                val button = ControlButton(
                                    id = "btn-${UUID.randomUUID()}",
                                    kind = ButtonKind.KEY,
                                    code = key.dik,
                                    label = key.label,
                                    x = 0.5f,
                                    y = 0.5f,
                                )
                                if (mode == ControlMode.KEYBOARD) {
                                    kbd = kbd.copy(buttons = kbd.buttons + button)
                                } else {
                                    pad = pad.copy(extras = pad.extras + button)
                                }
                                selectedId = button.id
                                persistNow()
                            },
                            label = { Text(key.label) },
                        )
                    }
                }
            }
            }
        }

        Button(
            onClick = {
                if (mode == ControlMode.KEYBOARD) {
                    kbd = KeyboardLayout()
                } else {
                    pad = GamepadLayout()
                }
                selectedId = null
                persistNow()
            },
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(stringResource(R.string.action_reset))
        }
    }
}

/** Ações do gamepad que o editor oferece como botão extra. */
private val GAMEPAD_ACTION_DEFS: List<Pair<Int, String>> = listOf(
    EmuInput.BUTTON_A to "A",
    EmuInput.BUTTON_B to "B",
    EmuInput.BUTTON_X to "X",
    EmuInput.BUTTON_Y to "Y",
    EmuInput.START to "START",
    EmuInput.SELECT to "SELECT",
    EmuInput.SHOULDER_L to "L",
    EmuInput.SHOULDER_R to "R",
    EmuInput.DPAD_UP to "↑",
    EmuInput.DPAD_DOWN to "↓",
    EmuInput.DPAD_LEFT to "←",
    EmuInput.DPAD_RIGHT to "→",
)

/** Âncora aproximada de cada cluster no canvas 16:9 (fração da tela). */
private fun clusterAnchor(cluster: GamepadCluster): Offset = when (cluster) {
    GamepadCluster.DPAD -> Offset(0.13f, 0.78f)
    GamepadCluster.FACE -> Offset(0.87f, 0.78f)
    GamepadCluster.STICK_LEFT -> Offset(0.24f, 0.52f)
    GamepadCluster.STICK_RIGHT -> Offset(0.76f, 0.52f)
    GamepadCluster.SHOULDERS -> Offset(0.50f, 0.10f)
    GamepadCluster.SYSTEM -> Offset(0.50f, 0.92f)
}

@Composable
private fun clusterLabel(cluster: GamepadCluster): String = when (cluster) {
    GamepadCluster.DPAD -> stringResource(R.string.drawer_cluster_dpad)
    GamepadCluster.FACE -> stringResource(R.string.drawer_cluster_face)
    GamepadCluster.STICK_LEFT -> stringResource(R.string.drawer_cluster_stick_left)
    GamepadCluster.STICK_RIGHT -> stringResource(R.string.drawer_cluster_stick_right)
    GamepadCluster.SHOULDERS -> stringResource(R.string.drawer_cluster_shoulders)
    GamepadCluster.SYSTEM -> stringResource(R.string.drawer_cluster_system)
}

@Composable
private fun keyGroupLabel(group: KeyGroup): String = when (group) {
    KeyGroup.LETTERS -> stringResource(R.string.drawer_key_group_letters)
    KeyGroup.DIGITS -> stringResource(R.string.drawer_key_group_digits)
    KeyGroup.FUNCTION -> stringResource(R.string.drawer_key_group_function)
    KeyGroup.ARROWS -> stringResource(R.string.drawer_key_group_arrows)
    KeyGroup.MODIFIERS -> stringResource(R.string.drawer_key_group_modifiers)
    KeyGroup.SYSTEM -> stringResource(R.string.drawer_key_group_system)
}

/** Passo de cada toque nos botões de mover (2% da tela): ajuste fino sem
 * campo numérico — e o mesmo passo das ações de acessibilidade do canvas.
 */
private const val EDITOR_NUDGE_STEP = 0.02f

/**
 * Alternativa sem arrastar para posicionar o item selecionado: quatro
 * botões de direção (IconButton do M3, 48dp cada) mais a posição atual em
 * texto. O TalkBack não enxerga o arraste, então o editor precisa deste
 * caminho — dentro do painel do item que já existe, sem card novo. Cada
 * toque move 2% e persiste na hora.
 */
@Composable
private fun MovePad(
    positionText: String,
    onMove: (dx: Float, dy: Float) -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier,
        verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
    ) {
        Text(
            text = stringResource(R.string.drawer_move_label),
            style = MaterialTheme.typography.bodyMedium,
        )
        Text(
            text = positionText,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Row(horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm)) {
            IconButton(onClick = { onMove(-EDITOR_NUDGE_STEP, 0f) }) {
                Icon(
                    Icons.Filled.KeyboardArrowLeft,
                    contentDescription = stringResource(R.string.drawer_move_left),
                )
            }
            IconButton(onClick = { onMove(0f, -EDITOR_NUDGE_STEP) }) {
                Icon(
                    Icons.Filled.KeyboardArrowUp,
                    contentDescription = stringResource(R.string.drawer_move_up),
                )
            }
            IconButton(onClick = { onMove(0f, EDITOR_NUDGE_STEP) }) {
                Icon(
                    Icons.Filled.KeyboardArrowDown,
                    contentDescription = stringResource(R.string.drawer_move_down),
                )
            }
            IconButton(onClick = { onMove(EDITOR_NUDGE_STEP, 0f) }) {
                Icon(
                    Icons.Filled.KeyboardArrowRight,
                    contentDescription = stringResource(R.string.drawer_move_right),
                )
            }
        }
    }
}

/** Descrição falada de um item do canvas: rótulo + posição em texto. */
@Composable
private fun canvasItemDescription(label: String, x: Float, y: Float): String =
    "$label, " + stringResource(
        R.string.drawer_position,
        (x * 100).roundToInt(),
        (y * 100).roundToInt(),
    )

@Composable
private fun EditorCanvas(
    mode: ControlMode,
    keyboardLayout: KeyboardLayout,
    gamepadLayout: GamepadLayout,
    selectedId: String?,
    onSelect: (String) -> Unit,
    onMoveButton: (id: String, dx: Float, dy: Float) -> Unit,
    onMoveCluster: (cluster: GamepadCluster, dx: Float, dy: Float) -> Unit,
    onNudgeButton: (id: String, dx: Float, dy: Float) -> Unit,
    onNudgeCluster: (cluster: GamepadCluster, dx: Float, dy: Float) -> Unit,
    onDragEnd: () -> Unit,
) {
    val density = LocalDensity.current
    val selectedDescription = stringResource(R.string.drawer_item_selected)
    val moveUp = stringResource(R.string.drawer_move_up)
    val moveDown = stringResource(R.string.drawer_move_down)
    val moveLeft = stringResource(R.string.drawer_move_left)
    val moveRight = stringResource(R.string.drawer_move_right)

    // Ações de acessibilidade de mover (o TalkBack não arrasta): as mesmas
    // quatro direções do MovePad, com o mesmo passo.
    fun moveActions(nudge: (dx: Float, dy: Float) -> Unit): List<CustomAccessibilityAction> =
        listOf(
            CustomAccessibilityAction(moveUp) { nudge(0f, -EDITOR_NUDGE_STEP); true },
            CustomAccessibilityAction(moveDown) { nudge(0f, EDITOR_NUDGE_STEP); true },
            CustomAccessibilityAction(moveLeft) { nudge(-EDITOR_NUDGE_STEP, 0f); true },
            CustomAccessibilityAction(moveRight) { nudge(EDITOR_NUDGE_STEP, 0f); true },
        )
    BoxWithConstraints(
        modifier = Modifier
            .fillMaxWidth()
            .aspectRatio(16f / 9f)
            .clip(MaterialTheme.shapes.medium)
            .background(MaterialTheme.colorScheme.surfaceContainerLow)
            .border(1.dp, MaterialTheme.colorScheme.outlineVariant, MaterialTheme.shapes.medium),
    ) {
        val widthPx = with(density) { maxWidth.toPx() }
        val heightPx = with(density) { maxHeight.toPx() }
        // Tamanho das teclas na prévia: a mesma base do overlay
        // ([ControlKeyMetrics]: 48dp teclado, 54dp extras do gamepad), em
        // proporção ao canvas — não mais a grade 14×4, que media a prévia
        // com uma fórmula diferente da do overlay de verdade.
        val selectedBorder = MaterialTheme.colorScheme.primary

        fun Modifier.draggableButton(button: ControlButton): Modifier {
            val key = button.id
            return this
                .pointerInput(key) {
                    detectTapGestures(onTap = { onSelect(key) })
                }
                .pointerInput(key) {
                    detectDragGestures(
                        onDragStart = { onSelect(key) },
                        onDrag = { change, dragAmount ->
                            change.consume()
                            onMoveButton(
                                key,
                                dragAmount.x / widthPx,
                                dragAmount.y / heightPx,
                            )
                        },
                        onDragEnd = onDragEnd,
                        onDragCancel = onDragEnd,
                    )
                }
        }

        fun Modifier.draggableCluster(cluster: GamepadCluster): Modifier {
            val key = "cluster:${cluster.id}"
            return this
                .pointerInput(key) {
                    detectTapGestures(onTap = { onSelect(key) })
                }
                .pointerInput(key) {
                    detectDragGestures(
                        onDragStart = { onSelect(key) },
                        onDrag = { change, dragAmount ->
                            change.consume()
                            onMoveCluster(
                                cluster,
                                dragAmount.x / widthPx,
                                dragAmount.y / heightPx,
                            )
                        },
                        onDragEnd = onDragEnd,
                        onDragCancel = onDragEnd,
                    )
                }
        }

        if (mode == ControlMode.KEYBOARD) {
            for (button in keyboardLayout.buttons) {
                val k = ControlKeyMetrics.previewKeySize(
                    maxWidth, maxHeight, ControlKeyMetrics.keyboardKeySize,
                )
                val w = k * button.size
                val h = k
                EditorKey(
                    label = button.label,
                    width = w,
                    height = h,
                    selected = button.id == selectedId,
                    selectedBorder = selectedBorder,
                    description = canvasItemDescription(button.label, button.x, button.y),
                    selectedDescription = selectedDescription,
                    onSelect = { onSelect(button.id) },
                    customActions = moveActions { dx, dy -> onNudgeButton(button.id, dx, dy) },
                    modifier = Modifier
                        .offset {
                            IntOffset(
                                (button.x * widthPx - with(density) { w.toPx() } / 2f).roundToInt(),
                                (button.y * heightPx - with(density) { h.toPx() } / 2f).roundToInt(),
                            )
                        }
                        .draggableButton(button),
                )
            }
        } else {
            for (cluster in GamepadCluster.entries) {
                val anchor = clusterAnchor(cluster)
                val off = gamepadLayout.offsetFor(cluster)
                val hidden = cluster in gamepadLayout.hiddenClusters
                val cx = (anchor.x + off.x) * widthPx
                val cy = (anchor.y + off.y) * heightPx
                // Descrição fora do bloco semantics (não é escopo @Composable).
                val clusterDescription = canvasItemDescription(
                    clusterLabel(cluster),
                    cx / widthPx,
                    cy / heightPx,
                )
                val clusterSelected = "cluster:${cluster.id}" == selectedId
                // Fantasma do cluster em escala real: o cluster tem 3
                // botões de lado (ex.: o D-pad mede 3×54dp na tela).
                val k = ControlKeyMetrics.previewKeySize(
                    maxWidth, maxHeight, ControlKeyMetrics.gamepadExtraSize,
                )
                val w = k * 3f
                val h = k * 3f
                Box(
                    modifier = Modifier
                        .offset {
                            IntOffset(
                                (cx - with(density) { w.toPx() } / 2f).roundToInt(),
                                (cy - with(density) { h.toPx() } / 2f).roundToInt(),
                            )
                        }
                        .size(w, h)
                        .alpha(if (hidden) 0.35f else 1f)
                        .clip(RoundedCornerShape(8.dp))
                        .background(MaterialTheme.colorScheme.surfaceContainerHighest)
                        .border(
                            width = if ("cluster:${cluster.id}" == selectedId) 2.dp else 1.dp,
                            color = if ("cluster:${cluster.id}" == selectedId) {
                                selectedBorder
                            } else {
                                MaterialTheme.colorScheme.outline
                            },
                            shape = RoundedCornerShape(8.dp),
                        )
                        .draggableCluster(cluster)
                        // Sem isto o fantasma é invisível para o TalkBack:
                        // sem nome, sem ação, e a seleção só pela borda
                        // (cor) não é comunicada. O merge funde o texto
                        // interno à descrição para não ler duas vezes.
                        .semantics(mergeDescendants = true) {
                            contentDescription = clusterDescription
                            role = Role.Button
                            if (clusterSelected) {
                                stateDescription = selectedDescription
                            }
                            onClick { onSelect("cluster:${cluster.id}"); true }
                            customActions = moveActions { dx, dy ->
                                onNudgeCluster(cluster, dx, dy)
                            }
                        },
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = clusterLabel(cluster),
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            for (button in gamepadLayout.extras) {
                val k = ControlKeyMetrics.previewKeySize(
                    maxWidth, maxHeight, ControlKeyMetrics.gamepadExtraSize,
                )
                val w = k * button.size
                val h = k
                EditorKey(
                    label = button.label,
                    width = w,
                    height = h,
                    selected = button.id == selectedId,
                    selectedBorder = selectedBorder,
                    description = canvasItemDescription(button.label, button.x, button.y),
                    selectedDescription = selectedDescription,
                    onSelect = { onSelect(button.id) },
                    customActions = moveActions { dx, dy -> onNudgeButton(button.id, dx, dy) },
                    modifier = Modifier
                        .offset {
                            IntOffset(
                                (button.x * widthPx - with(density) { w.toPx() } / 2f).roundToInt(),
                                (button.y * heightPx - with(density) { h.toPx() } / 2f).roundToInt(),
                            )
                        }
                        .draggableButton(button),
                )
            }
        }
    }
}

@Composable
private fun EditorKey(
    label: String,
    width: Dp,
    height: Dp,
    selected: Boolean,
    selectedBorder: androidx.compose.ui.graphics.Color,
    description: String,
    selectedDescription: String,
    onSelect: () -> Unit,
    customActions: List<CustomAccessibilityAction>,
    modifier: Modifier = Modifier,
) {
    Box(
        modifier = modifier
            .size(width, height)
            .clip(RoundedCornerShape(8.dp))
            .background(MaterialTheme.colorScheme.surfaceContainerHighest)
            .border(
                width = if (selected) 2.dp else 1.dp,
                color = if (selected) selectedBorder else MaterialTheme.colorScheme.outline,
                shape = RoundedCornerShape(8.dp),
            )
            // Sem isto a tecla é invisível para o TalkBack: sem nome, sem
            // ação, e a seleção só pela borda (cor) não é comunicada. O
            // merge funde o texto interno à descrição para não ler duas
            // vezes. O alvo de toque aqui é a prévia em escala (menor que
            // 48dp); o caminho acessível de mover é o MovePad e estas
            // ações customizadas, não o toque preciso no canvas.
            .semantics(mergeDescendants = true) {
                contentDescription = description
                role = Role.Button
                if (selected) {
                    stateDescription = selectedDescription
                }
                onClick { onSelect(); true }
                this.customActions = customActions
            },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = if (label.length > 2) MaterialTheme.typography.labelSmall
            else MaterialTheme.typography.titleMedium,
        )
    }
}
