package com.mdgemu.ui.screens

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ArrowBack
import androidx.compose.material.icons.filled.GridView
import androidx.compose.material.icons.filled.RestartAlt
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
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
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import com.mdgemu.R
import com.mdgemu.data.ControlElement
import com.mdgemu.data.ControlElementShape
import com.mdgemu.data.ControlElementType
import com.mdgemu.data.ControlProfile
import com.mdgemu.ui.components.ControlKeyMetrics
import com.mdgemu.ui.components.MOVE_PAD_STEP
import com.mdgemu.ui.theme.spacing
import kotlin.math.roundToInt

// Opacidade da grade: linhas a 4% do onSurface — visível o bastante para
// alinhar, fraca o bastante para não dominar o fundo (o editor antigo
// tinha a grade forte demais).
private const val GRID_LINE_ALPHA = 0.04f

// Elemento oculto: 35% de opacidade, como os clusters fantasmas do editor
// antigo — dá para ver que existe, sem confundir com os visíveis.
private const val HIDDEN_ALPHA = 0.35f

// Detalhes internos (miolo do analógico, braços do D-pad): cinza a 55%.
private const val DETAIL_ALPHA = 0.55f

// Miolo do analógico: 45% do lado do elemento.
private const val STICK_KNOB_FRACTION = 0.45f

// Braços do D-pad: 1/3 do lado do elemento (o D-pad mede 3 botões).
private const val DPAD_ARM_FRACTION = 1f / 3f

// Cantos dos braços do D-pad, em percentual (não dp).
private const val DPAD_ARM_CORNER_PERCENT = 25

/**
 * Rótulo falado/visível de um tipo de controle. Fica aqui (e não na
 * lógica pura) porque precisa de recursos.
 */
@Composable
internal fun controlElementTypeLabel(type: ControlElementType): String = when (type) {
    ControlElementType.BUTTON -> stringResource(R.string.control_type_button)
    ControlElementType.STICK -> stringResource(R.string.control_type_stick)
    ControlElementType.D_PAD -> stringResource(R.string.control_type_dpad)
}

/**
 * Editor de perfil de controles em tela cheia (frente 3; reimplementação
 * do editor embutido no drawer, que morre na consolidação).
 *
 * O composable se chama ControlProfileEditorScreen (e não
 * ControlEditorScreen) porque o editor antigo ainda ocupa esse nome no
 * mesmo pacote; na consolidação, ao apagar ControlEditor.kt, renomear
 * para ControlEditorScreen.
 *
 * - Canvas 16:9 limpo, grade sutil e desligável, snap à grade (passo
 *   2%), arrastar move (persiste ao soltar), tocar abre a tela dedicada
 *   do controle. Sem painel lateral, sem catálogo de chips, sem
 *   linhas-guia.
 * - Top bar limpa: voltar, nome do perfil, grade, restaurar.
 * - Adicionar: menu simples (botão / analógico / D-pad) no centro; o
 *   elemento novo já abre na tela dedicada para receber a ligação.
 * - O perfil chega pronto e sai por [onProfileChange]; a persistência é
 *   do chamador (repositório da frente 1).
 */
@Composable
fun ControlProfileEditorScreen(
    profile: ControlProfile,
    onProfileChange: (ControlProfile) -> Unit,
    onOpenElement: (elementId: String) -> Unit,
    onReset: () -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    var gridOn by remember { mutableStateOf(true) }
    var addMenuOpen by remember { mutableStateOf(false) }
    var resetDialogOpen by remember { mutableStateOf(false) }
    // Posições ao vivo durante o arraste (fração da tela), por elemento:
    // o perfil só é atualizado ao soltar (com snap), como no editor antigo.
    var dragPositions by remember { mutableStateOf<Map<String, Offset>>(emptyMap()) }

    val typeButtonLabel = stringResource(R.string.control_type_button)
    val typeStickLabel = stringResource(R.string.control_type_stick)
    val typeDpadLabel = stringResource(R.string.control_type_dpad)

    Scaffold(
        modifier = modifier,
        contentWindowInsets = WindowInsets(0, 0, 0, 0),
        topBar = {
            TopAppBar(
                title = {
                    Text(
                        text = profile.name,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.semantics { heading() },
                    )
                },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(
                            Icons.Filled.ArrowBack,
                            contentDescription = stringResource(R.string.action_back),
                        )
                    }
                },
                actions = {
                    IconButton(onClick = { gridOn = !gridOn }) {
                        Icon(
                            Icons.Filled.GridView,
                            contentDescription = stringResource(
                                if (gridOn) {
                                    R.string.control_editor_grid_hide
                                } else {
                                    R.string.control_editor_grid_show
                                },
                            ),
                            tint = if (gridOn) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            },
                        )
                    }
                    IconButton(onClick = { resetDialogOpen = true }) {
                        Icon(
                            Icons.Filled.RestartAlt,
                            contentDescription = stringResource(R.string.action_reset),
                        )
                    }
                },
            )
        },
    ) { inner ->
        Column(modifier = Modifier.fillMaxSize().padding(inner)) {
            ControlEditorCanvas(
                profile = profile,
                dragPositions = dragPositions,
                gridOn = gridOn,
                onOpenElement = onOpenElement,
                onDragElement = { id, dx, dy ->
                    val current = dragPositions[id] ?: Offset.Zero
                    dragPositions = dragPositions + (id to (current + Offset(dx, dy)))
                },
                onDragElementEnd = { id ->
                    val drag = dragPositions[id]
                    dragPositions = dragPositions - id
                    val element = profile.elements.firstOrNull { it.id == id }
                    if (drag != null && element != null) {
                        onProfileChange(
                            profile.withElement(element.movedBy(drag.x, drag.y).snapped()),
                        )
                    }
                },
                onDragElementCancel = { id ->
                    dragPositions = dragPositions - id
                },
                onNudgeElement = { id, dx, dy ->
                    val element = profile.elements.firstOrNull { it.id == id }
                    if (element != null) {
                        onProfileChange(profile.withElement(element.movedBy(dx, dy)))
                    }
                },
                modifier = Modifier.fillMaxWidth().aspectRatio(16f / 9f),
            )
            Column(
                modifier = Modifier.fillMaxWidth().padding(MaterialTheme.spacing.xl),
                verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
            ) {
                Box {
                    OutlinedButton(
                        onClick = { addMenuOpen = true },
                        modifier = Modifier.fillMaxWidth().sizeIn(
                            minHeight = MaterialTheme.spacing.touchTarget,
                        ),
                    ) {
                        Text(stringResource(R.string.control_editor_add))
                    }
                    DropdownMenu(
                        expanded = addMenuOpen,
                        onDismissRequest = { addMenuOpen = false },
                    ) {
                        DropdownMenuItem(
                            text = { Text(typeButtonLabel) },
                            onClick = {
                                addMenuOpen = false
                                val element = newControlElement(
                                    ControlElementType.BUTTON,
                                    typeButtonLabel,
                                )
                                onProfileChange(profile.withAddedElement(element))
                                onOpenElement(element.id)
                            },
                        )
                        DropdownMenuItem(
                            text = { Text(typeStickLabel) },
                            onClick = {
                                addMenuOpen = false
                                val element = newControlElement(
                                    ControlElementType.STICK,
                                    typeStickLabel,
                                )
                                onProfileChange(profile.withAddedElement(element))
                                onOpenElement(element.id)
                            },
                        )
                        DropdownMenuItem(
                            text = { Text(typeDpadLabel) },
                            onClick = {
                                addMenuOpen = false
                                val element = newControlElement(
                                    ControlElementType.D_PAD,
                                    typeDpadLabel,
                                )
                                onProfileChange(profile.withAddedElement(element))
                                onOpenElement(element.id)
                            },
                        )
                    }
                }
                Text(
                    text = stringResource(R.string.control_editor_hint),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }

    if (resetDialogOpen) {
        AlertDialog(
            onDismissRequest = { resetDialogOpen = false },
            title = { Text(stringResource(R.string.control_editor_reset_title)) },
            text = { Text(stringResource(R.string.control_editor_reset_text)) },
            confirmButton = {
                TextButton(
                    onClick = {
                        resetDialogOpen = false
                        onReset()
                    },
                ) {
                    Text(stringResource(R.string.action_reset))
                }
            },
            dismissButton = {
                TextButton(onClick = { resetDialogOpen = false }) {
                    Text(stringResource(R.string.action_cancel))
                }
            },
        )
    }
}

/** Descrição falada de um elemento do canvas: rótulo + posição em texto. */
@Composable
private fun canvasElementDescription(
    element: ControlElement,
    x: Float,
    y: Float,
    hiddenLabel: String,
): String {
    val label = element.label.ifBlank { controlElementTypeLabel(element.type) }
    val position = stringResource(
        R.string.drawer_position,
        (x * 100).roundToInt(),
        (y * 100).roundToInt(),
    )
    return if (element.visible) {
        "$label, $position"
    } else {
        "$label, $position, $hiddenLabel"
    }
}

@Composable
private fun ControlEditorCanvas(
    profile: ControlProfile,
    dragPositions: Map<String, Offset>,
    gridOn: Boolean,
    onOpenElement: (elementId: String) -> Unit,
    onDragElement: (id: String, dx: Float, dy: Float) -> Unit,
    onDragElementEnd: (id: String) -> Unit,
    onDragElementCancel: (id: String) -> Unit,
    onNudgeElement: (id: String, dx: Float, dy: Float) -> Unit,
    modifier: Modifier = Modifier,
) {
    val density = LocalDensity.current
    val moveUp = stringResource(R.string.drawer_move_up)
    val moveDown = stringResource(R.string.drawer_move_down)
    val moveLeft = stringResource(R.string.drawer_move_left)
    val moveRight = stringResource(R.string.drawer_move_right)
    val hiddenLabel = stringResource(R.string.control_element_hidden)
    val gridColor = MaterialTheme.colorScheme.onSurface.copy(alpha = GRID_LINE_ALPHA)

    // Ações de acessibilidade de mover (o TalkBack não arrasta): as mesmas
    // quatro direções do MovePad, com o mesmo passo (que é o passo da
    // grade, então o nudge nunca sai da grade). Cada toque persiste na hora.
    fun moveActions(nudge: (dx: Float, dy: Float) -> Unit): List<CustomAccessibilityAction> =
        listOf(
            CustomAccessibilityAction(moveUp) { nudge(0f, -MOVE_PAD_STEP); true },
            CustomAccessibilityAction(moveDown) { nudge(0f, MOVE_PAD_STEP); true },
            CustomAccessibilityAction(moveLeft) { nudge(-MOVE_PAD_STEP, 0f); true },
            CustomAccessibilityAction(moveRight) { nudge(MOVE_PAD_STEP, 0f); true },
        )

    BoxWithConstraints(
        modifier = modifier.background(MaterialTheme.colorScheme.surfaceContainerLow),
    ) {
        val widthPx = with(density) { maxWidth.toPx() }
        val heightPx = with(density) { maxHeight.toPx() }

        if (gridOn) {
            Canvas(Modifier.fillMaxSize()) {
                val stepX = size.width * EDITOR_GRID_STEP
                val stepY = size.height * EDITOR_GRID_STEP
                // strokeWidth em px: 1dp sem escrever literal .dp (a
                // baseline do detektDesign não permite literais novos).
                val lineWidth = density.density
                var x = stepX
                while (x < size.width) {
                    drawLine(gridColor, Offset(x, 0f), Offset(x, size.height), lineWidth)
                    x += stepX
                }
                var y = stepY
                while (y < size.height) {
                    drawLine(gridColor, Offset(0f, y), Offset(size.width, y), lineWidth)
                    y += stepY
                }
            }
        }

        for (element in profile.elements) {
            val drag = dragPositions[element.id] ?: Offset.Zero
            val cx = (element.x + drag.x).coerceIn(0f, 1f)
            val cy = (element.y + drag.y).coerceIn(0f, 1f)
            val size = ControlKeyMetrics.previewKeySize(
                maxWidth,
                maxHeight,
                elementBaseSize(element.type),
            ) * element.scale
            CanvasElement(
                element = element,
                size = size,
                description = canvasElementDescription(element, cx, cy, hiddenLabel),
                moveActions = moveActions { dx, dy ->
                    onNudgeElement(element.id, dx, dy)
                },
                onOpen = { onOpenElement(element.id) },
                modifier = Modifier
                    .offset {
                        IntOffset(
                            (cx * widthPx - size.toPx() / 2f).roundToInt(),
                            (cy * heightPx - size.toPx() / 2f).roundToInt(),
                        )
                    }
                    .pointerInput(element.id) {
                        detectTapGestures(onTap = { onOpenElement(element.id) })
                    }
                    .pointerInput(element.id) {
                        detectDragGestures(
                            onDragStart = { },
                            onDrag = { change, dragAmount ->
                                change.consume()
                                onDragElement(
                                    element.id,
                                    dragAmount.x / widthPx,
                                    dragAmount.y / heightPx,
                                )
                            },
                            onDragEnd = { onDragElementEnd(element.id) },
                            onDragCancel = { onDragElementCancel(element.id) },
                        )
                    },
            )
        }
    }
}

/**
 * Lado-base da prévia por tipo, antes da escala do elemento: as mesmas
 * bases do overlay ([ControlKeyMetrics]) — botão 54dp, analógico 2× o
 * botão, D-pad 3× a tecla — em proporção ao canvas, como a prévia do
 * editor antigo. Sem literais novos: tudo deriva das bases existentes.
 */
private fun elementBaseSize(type: ControlElementType): Dp = when (type) {
    ControlElementType.BUTTON -> ControlKeyMetrics.gamepadExtraSize
    ControlElementType.STICK -> ControlKeyMetrics.gamepadExtraSize * 2f
    ControlElementType.D_PAD -> ControlKeyMetrics.keyboardKeySize * 3f
}

@Composable
private fun CanvasElement(
    element: ControlElement,
    size: Dp,
    description: String,
    moveActions: List<CustomAccessibilityAction>,
    onOpen: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val shape = when (element.shape) {
        ControlElementShape.CIRCLE -> CircleShape
        ControlElementShape.ROUND_RECT -> MaterialTheme.shapes.medium
    }
    Box(
        modifier = modifier
            .size(size)
            .alpha(if (element.visible) element.opacity else element.opacity * HIDDEN_ALPHA)
            .clip(shape)
            .background(MaterialTheme.colorScheme.surfaceContainerHighest)
            // Sem isto o elemento é invisível para o TalkBack: sem nome,
            // sem ação, e o toque não é comunicável. O merge funde o texto
            // interno à descrição para não ler duas vezes. O alvo de toque
            // aqui é a prévia em escala (menor que 48dp); o caminho
            // acessível de mover é o MovePad da tela dedicada e estas
            // ações customizadas, não o toque preciso no canvas — o mesmo
            // compromisso do editor antigo.
            .semantics(mergeDescendants = true) {
                contentDescription = description
                role = Role.Button
                onClick { onOpen(); true }
                customActions = moveActions
            },
        contentAlignment = Alignment.Center,
    ) {
        when (element.type) {
            ControlElementType.BUTTON -> Text(
                text = element.label,
                style = if (element.label.length > 2) {
                    MaterialTheme.typography.labelSmall
                } else {
                    MaterialTheme.typography.titleMedium
                },
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                softWrap = false,
            )
            ControlElementType.STICK -> Box(
                Modifier
                    .fillMaxSize(STICK_KNOB_FRACTION)
                    .clip(CircleShape)
                    .background(
                        MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = DETAIL_ALPHA),
                    ),
            )
            ControlElementType.D_PAD -> {
                val armColor = MaterialTheme.colorScheme.onSurfaceVariant.copy(
                    alpha = DETAIL_ALPHA,
                )
                val armShape = RoundedCornerShape(DPAD_ARM_CORNER_PERCENT)
                // Cruz: barra vertical + barra horizontal, centradas.
                Box(
                    Modifier
                        .fillMaxWidth(DPAD_ARM_FRACTION)
                        .fillMaxHeight()
                        .clip(armShape)
                        .background(armColor),
                )
                Box(
                    Modifier
                        .fillMaxHeight(DPAD_ARM_FRACTION)
                        .fillMaxWidth()
                        .clip(armShape)
                        .background(armColor),
                )
            }
        }
    }
}
