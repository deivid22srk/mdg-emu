package com.mdgemu.ui.screens

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Redo
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.filled.GridView
import androidx.compose.material.icons.filled.RestartAlt
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.DisposableEffect
import com.mdgemu.ui.controls.ControlsEngine
import com.mdgemu.ui.controls.EngineListener
import com.mdgemu.ui.controls.ControlElementsLayer
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.FormatListBulleted
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import com.mdgemu.R
import com.mdgemu.data.BindingTarget
import com.mdgemu.data.ControlElement
import com.mdgemu.data.ControlElementShape
import com.mdgemu.data.ControlElementType
import com.mdgemu.data.ControlProfile
import com.mdgemu.data.isMixedTargets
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
    ControlElementType.RANGE_BUTTON -> stringResource(R.string.control_type_range)
    ControlElementType.TRACKPAD -> stringResource(R.string.control_type_trackpad)
    ControlElementType.TRIGGER -> stringResource(R.string.control_type_trigger)
}

/**
 * Editor de perfil de controles em paisagem e tela cheia (frente 3;
 * reimplementação do editor embutido no drawer, apagado na consolidação
 * junto com ControlEditor.kt).
 *
 * A rota trava a orientação em paisagem (ver App.kt): o overlay do jogo
 * é paisagem e o editor espelha ele — o canvas ocupa toda a tela abaixo
 * da barra superior, sem faixa preta vazia embaixo e sem ficar cortado
 * em retrato, como no print do usuário (D-pad cortado e gigante, sticks
 * sobrepostos, "S..." truncado).
 *
 * - Canvas em tela cheia, grade sutil e desligável, snap à grade (passo
 *   2%), arrastar move (persiste ao soltar), tocar abre a tela dedicada
 *   do controle. Sem painel lateral, sem catálogo de chips, sem
 *   linhas-guia. A dica vive numa linha só sobre o topo do canvas, no
 *   espaço vazio entre os ombros.
 * - Top bar compacta: voltar, nome do perfil, adicionar, grade,
 *   restaurar. "Adicionar controle" é um botão de texto discreto, não
 *   uma barra de largura total.
 * - Barra de navegação do sistema: o app desenha edge-to-edge
 *   (`enableEdgeToEdge()` + barra transparente), então a barra de 3
 *   botões — que em paisagem vai para a lateral ou fica embaixo — é
 *   desenhada POR CIMA do conteúdo e rouba os toques da área dela. O
 *   canvas consome os insets dela (ver o Scaffold abaixo): nenhum
 *   elemento fica sob os botões do sistema, nas duas variantes. A
 *   TopAppBar já consumia os insets horizontais por default do M3
 *   (`TopAppBarDefaults.windowInsets` = statusBars +
 *   navigationBars.only(Horizontal)) — o D1 real era só o canvas, e
 *   o `windowInsets` explícito abaixo é só explicitude, sem efeito.
 *   Com navegação por gestos os insets são zero e o layout é o mesmo
 *   de antes.
 * - O perfil chega pronto e sai por [onProfileChange]; a persistência é
 *   do chamador (repositório da frente 1).
 */
@Composable
fun ControlEditorScreen(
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
    // v2 (E-03..E-06): histórico de desfazer/refazer, elemento selecionado,
    // modo Testar e diálogos de lista/painel de propriedades.
    val history = remember { ControlHistory() }
    var selectedId by remember { mutableStateOf<String?>(null) }
    var testMode by remember { mutableStateOf(false) }
    var listOpen by remember { mutableStateOf(false) }
    var propsFor by remember { mutableStateOf<String?>(null) }
    var selectedMenuOpen by remember { mutableStateOf(false) }
    val elementsById = remember(profile) { profile.elements.associateBy { it.id } }
    val selected = selectedId?.let { elementsById[it] }

    fun mutate(next: ControlProfile) {
        history.record(profile)
        onProfileChange(next)
    }

    fun undo() { history.undo(profile)?.let(onProfileChange) }
    fun redo() { history.redo(profile)?.let(onProfileChange) }

    fun duplicateSelected() {
        val el = selected ?: return
        val copy = el.copy(id = java.util.UUID.randomUUID().toString())
        val moved = copy.movedBy(EDITOR_GRID_STEP, EDITOR_GRID_STEP).snapped()
        mutate(profile.withAddedElement(moved))
        selectedId = moved.id
    }

    fun deleteSelected() {
        val el = selected ?: return
        mutate(profile.withoutElement(el.id))
        selectedId = null
    }
    // Posições ao vivo durante o arraste (fração da tela), por elemento:
    // o perfil só é atualizado ao soltar (com snap), como no editor antigo.
    var dragPositions by remember { mutableStateOf<Map<String, Offset>>(emptyMap()) }

    val typeButtonLabel = stringResource(R.string.control_type_button)
    val typeStickLabel = stringResource(R.string.control_type_stick)
    val typeDpadLabel = stringResource(R.string.control_type_dpad)
    val typeRangeLabel = stringResource(R.string.control_type_range)
    val typeTrackpadLabel = stringResource(R.string.control_type_trackpad)
    val typeTriggerLabel = stringResource(R.string.control_type_trigger)
    val mixedLabel = stringResource(R.string.control_editor_mixed_profile)

    Scaffold(
        modifier = modifier,
        // Zero DE PROPÓSITO: os insets da barra de navegação são
        // consumidos exatamente onde pertencem — no canvas
        // (navigationBarsPadding, no conteúdo). A TopAppBar não precisa
        // de nada aqui: o default do M3 já aplica os insets horizontais
        // da navegação a ela (`TopAppBarDefaults.windowInsets`), então
        // voltar e reset nunca ficaram sob a barra lateral. O Scaffold
        // só repassa o contentWindowInsets ao conteúdo — pedir
        // `WindowInsets.navigationBars` aqui também bastaria para o
        // canvas (não há bottomBar, então o inset inferior chegaria ao
        // conteúdo) — mas o consumo direto no canvas isola o inset no
        // lugar que usa. O Scaffold exclui do contentWindowInsets os
        // insets já consumidos por ANCESTRAIS (safeInsets, KDoc do
        // Scaffold), não por descendentes ou irmãos: o consumo da
        // TopAppBar, irmã do conteúdo, não afeta os insets do canvas.
        contentWindowInsets = WindowInsets(0, 0, 0, 0),
        topBar = {
            TopAppBar(
                // Sem `windowInsets` explícito de propósito: o default
                // do M3 (`TopAppBarDefaults.windowInsets`) já aplica
                // status bar + navegação só na horizontal — a barra se
                // protege da navegação lateral por conta própria.
                title = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            text = profile.name,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.semantics { heading() },
                        )
                        // E-21: perfil misto (gamepad + teclado/mouse
                        // explícitos) é permitido e SINALIZADO.
                        if (profile.isMixedTargets()) {
                            Text(
                                text = "⚠",
                                style = MaterialTheme.typography.titleMedium,
                                color = MaterialTheme.colorScheme.tertiary,
                                modifier = Modifier.semantics {
                                    contentDescription = mixedLabel
                                },
                            )
                        }
                    }
                },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(
                            Icons.AutoMirrored.Filled.ArrowBack,
                            contentDescription = stringResource(R.string.action_back),
                        )
                    }
                },
                actions = {
                    // Adicionar é um botão de texto discreto na barra — a
                    // barra de largura total comia o canvas em retrato.
                    // O menu abre o elemento novo direto na tela dedicada
                    // para receber a ligação.
                    Box {
                        TextButton(onClick = { addMenuOpen = true }) {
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
                                    mutate(profile.withAddedElement(element))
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
                                    mutate(profile.withAddedElement(element))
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
                                    mutate(profile.withAddedElement(element))
                                    onOpenElement(element.id)
                                },
                            )
                            DropdownMenuItem(
                                text = { Text(typeRangeLabel) },
                                onClick = {
                                    addMenuOpen = false
                                    val element = newControlElement(
                                        ControlElementType.RANGE_BUTTON,
                                        typeRangeLabel,
                                    )
                                    mutate(profile.withAddedElement(element))
                                    propsFor = element.id
                                    selectedId = element.id
                                },
                            )
                            DropdownMenuItem(
                                text = { Text(typeTrackpadLabel) },
                                onClick = {
                                    addMenuOpen = false
                                    val element = newControlElement(
                                        ControlElementType.TRACKPAD,
                                        typeTrackpadLabel,
                                    )
                                    mutate(profile.withAddedElement(element))
                                    propsFor = element.id
                                    selectedId = element.id
                                },
                            )
                            DropdownMenuItem(
                                text = { Text(typeTriggerLabel) },
                                onClick = {
                                    addMenuOpen = false
                                    val element = newControlElement(
                                        ControlElementType.TRIGGER,
                                        typeTriggerLabel,
                                    )
                                    mutate(profile.withAddedElement(element))
                                    propsFor = element.id
                                    selectedId = element.id
                                },
                            )
                        }
                    }
                    IconButton(onClick = ::undo, enabled = history.canUndo) {
                        Icon(
                            Icons.AutoMirrored.Filled.Undo,
                            contentDescription = stringResource(R.string.control_editor_undo),
                            tint = if (history.canUndo) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            },
                        )
                    }
                    IconButton(onClick = ::redo, enabled = history.canRedo) {
                        Icon(
                            Icons.AutoMirrored.Filled.Redo,
                            contentDescription = stringResource(R.string.control_editor_redo),
                            tint = if (history.canRedo) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            },
                        )
                    }
                    IconButton(onClick = { testMode = !testMode }) {
                        Icon(
                            Icons.Filled.PlayArrow,
                            contentDescription = stringResource(
                                if (testMode) {
                                    R.string.control_editor_test_exit
                                } else {
                                    R.string.control_editor_test_enter
                                },
                            ),
                            tint = if (testMode) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            },
                        )
                    }
                    IconButton(onClick = { listOpen = true }) {
                        Icon(
                            Icons.Filled.FormatListBulleted,
                            contentDescription = stringResource(R.string.control_editor_element_list),
                        )
                    }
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
                    IconButton(
                        onClick = { selectedMenuOpen = true },
                        enabled = selected != null && !testMode,
                    ) {
                        Icon(
                            Icons.Filled.Edit,
                            contentDescription = stringResource(R.string.control_editor_selected_menu),
                            tint = if (selected != null) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            },
                        )
                    }
                },
            )
        },
    ) { inner ->
        // O canvas é o conteúdo inteiro: tela cheia abaixo da barra, sem
        // faixa vazia embaixo — a coluna inferior (botão + dica) morreu.
        // navigationBarsPadding: o canvas termina onde a barra de
        // navegação começa, na variante que o aparelho usar — lateral
        // (direita ou esquerda, 48dp) ou embaixo. Sem isto o canvas ia
        // até a borda da tela e o B/R/L, o A e as pílulas SELECT/START
        // ficavam sob os botões do sistema, parcialmente sem toque.
        // É só a reserva da barra: com navegação por gestos os insets
        // são zero e o canvas volta ao tamanho cheio, sem faixa vazia.
        if (testMode) {
            val testEngine = remember(profile) {
                ControlsEngine(profile.elements, object : EngineListener {
                    override fun onPadButton(code: Int, pressed: Boolean) {}
                    override fun onPadAxis(stick: Int, x: Float, y: Float) {}
                    override fun onKey(dik: Int, pressed: Boolean) {}
                    override fun onMouseButton(code: Int, pressed: Boolean) {}
                    override fun onMouseMove(dx: Int, dy: Int) {}
                    override fun onMouseWheel(notches: Int) {}
                })
            }
            DisposableEffect(testEngine) { onDispose { testEngine.releaseAll() } }
            // E-05: toque dispara os bindings reais (visualmente), sem o
            // jogo — o rastro do engine alimenta a legenda (poll 100 ms:
            // o trace não é estado observável).
            var lastTrace by remember(testEngine) { mutableStateOf<com.mdgemu.ui.controls.TriggeredBinding?>(null) }
            LaunchedEffect(testEngine) {
                while (true) {
                    kotlinx.coroutines.delay(100)
                    lastTrace = testEngine.trace.lastOrNull()
                }
            }
            // Fundo preto: o modo Testar é a prévia do overlay sobre o
            // jogo (paleta preto/branco translúcida), não sobre o tema.
            Column(
                Modifier.fillMaxSize().padding(inner).navigationBarsPadding()
                    .background(androidx.compose.ui.graphics.Color.Black),
            ) {
                Text(
                    text = lastTrace?.let { testTraceLabel(it.label, it.target) }
                        ?: stringResource(R.string.control_editor_test_hint),
                    style = MaterialTheme.typography.bodyMedium,
                    color = androidx.compose.ui.graphics.Color.White,
                    modifier = Modifier.padding(MaterialTheme.spacing.sm),
                )
                ControlElementsLayer(
                    elements = profile.elements,
                    engine = testEngine,
                    modifier = Modifier.fillMaxSize(),
                )
            }
        } else ControlEditorCanvas(
            profile = profile,
            dragPositions = dragPositions,
            gridOn = gridOn,
            onOpenElement = { id ->
                selectedId = id
                propsFor = id
            },
            onDragElement = { id, dx, dy ->
                val current = dragPositions[id] ?: Offset.Zero
                dragPositions = dragPositions + (id to (current + Offset(dx, dy)))
            },
            onDragElementEnd = { id ->
                val drag = dragPositions[id]
                dragPositions = dragPositions - id
                val element = profile.elements.firstOrNull { it.id == id }
                if (drag != null && element != null) {
                    mutate(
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
                    mutate(profile.withElement(element.movedBy(dx, dy)))
                }
            },
            modifier = Modifier.fillMaxSize().padding(inner).navigationBarsPadding(),
        )
    }

    Box {
        DropdownMenu(expanded = selectedMenuOpen, onDismissRequest = { selectedMenuOpen = false }) {
            DropdownMenuItem(
                text = { Text(stringResource(R.string.control_editor_edit_details)) },
                onClick = {
                    selectedMenuOpen = false
                    selected?.let { onOpenElement(it.id) }
                },
            )
            DropdownMenuItem(
                text = { Text(stringResource(R.string.control_editor_duplicate)) },
                onClick = {
                    selectedMenuOpen = false
                    duplicateSelected()
                },
            )
            DropdownMenuItem(
                text = { Text(stringResource(R.string.action_remove)) },
                onClick = {
                    selectedMenuOpen = false
                    deleteSelected()
                },
            )
        }
    }
    if (listOpen) {
        AlertDialog(
            onDismissRequest = { listOpen = false },
            title = { Text(stringResource(R.string.control_editor_element_list)) },
            text = {
                Column {
                    profile.elements.forEach { el ->
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
                        ) {
                            Text(
                                text = "${if (el.visible) "" else "* "}${el.label.ifBlank { el.id.take(6) }}",
                                modifier = Modifier
                                    .clickable {
                                        listOpen = false
                                        selectedId = el.id
                                        propsFor = el.id
                                    }
                                    .padding(MaterialTheme.spacing.md),
                            )
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = { listOpen = false }) {
                    Text(stringResource(R.string.action_cancel))
                }
            },
        )
    }
    propsFor?.let { id ->
        val el = elementsById[id]
        if (el != null) {
            ElementPropertiesSheet(
                element = el,
                onSave = { next ->
                    propsFor = null
                    mutate(profile.withElement(next))
                },
                onDismiss = { propsFor = null },
                onOpenFullEditor = {
                    propsFor = null
                    onOpenElement(id)
                },
            )
        } else {
            propsFor = null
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
            val (previewWidth, previewHeight) = elementPreviewSize(
                maxWidth,
                maxHeight,
                element,
            )
            CanvasElement(
                element = element,
                width = previewWidth,
                height = previewHeight,
                description = canvasElementDescription(element, cx, cy, hiddenLabel),
                moveActions = moveActions { dx, dy ->
                    onNudgeElement(element.id, dx, dy)
                },
                onOpen = { onOpenElement(element.id) },
                modifier = Modifier
                    .offset {
                        IntOffset(
                            (cx * widthPx - previewWidth.toPx() / 2f).roundToInt(),
                            (cy * heightPx - previewHeight.toPx() / 2f).roundToInt(),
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

        // Dica numa linha só sobre o topo do canvas, no espaço vazio entre
        // os ombros (o centro do topo é livre no overlay): não come
        // altura do canvas como a coluna inferior fazia. Sem gesto — o
        // toque atravessa para o elemento abaixo, se houver. A largura é
        // limitada a 75% do canvas: a dica trunca com elipse, mas sem
        // limite ela chegaria aos ombros no canvas mais estreito
        // (1920px, dens 3,0, barra lateral: canvas de 592dp, ombros até
        // 55dp da borda — a estimativa pessimista de 490dp para a dica
        // passava por cima deles). Com 75% a caixa fica a 18dp dos
        // ombros no pior caso, e o texto continua centralizado.
        Text(
            text = stringResource(R.string.control_editor_hint),
            // C3-08 (rodada 7): hint curto em bodySmall (labelSmall era
            // pequeno demais para uma instrução).
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            textAlign = TextAlign.Center,
            modifier = Modifier
                .align(Alignment.TopCenter)
                .padding(top = MaterialTheme.spacing.sm)
                .fillMaxWidth(0.75f),
        )
    }
}

/**
 * Lado-base da prévia por elemento, antes da escala: a base UNITÁRIA do
 * overlay — botão de gamepad 54dp, tecla 48dp ([ControlKeyMetrics]). O
 * `scale` do elemento já carrega o multiplicador do cluster (D-pad 3×,
 * analógico 2,16×, botão 1×, sistema 0,78×), então a base não pode
 * multiplicar de novo: a prévia antiga usava 54×2dp de base para o stick
 * e 48×3dp para o D-pad e multiplicava pela escala outra vez — o D-pad
 * saía com 222dp num canvas de 231dp, cortado e gigante (o print do
 * usuário). A base é da ligação do elemento: tecla ligada ao teclado é
 * 48dp, o resto é 54dp; elemento novo, sem ligação ainda, usa 54dp.
 */
private fun elementBaseSize(element: ControlElement): Dp {
    val keyboardBound = element.bindings.any { it.target == BindingTarget.KEYBOARD }
    return if (keyboardBound) {
        ControlKeyMetrics.keyboardKeySize
    } else {
        ControlKeyMetrics.gamepadExtraSize
    }
}

/**
 * Largura × altura da prévia de um elemento no canvas, em dp — as mesmas
 * regras do overlay, em proporção ao canvas (ver [ControlKeyMetrics]):
 *
 * - D-pad/analógico: quadrado, unidade × escala;
 * - botão de teclado: altura = tecla, largura = tecla × vão (`scale` é
 *   o multiplicador de largura — BKSP/SPACE/ENTER no overlay);
 * - botão de gamepad: quadrado, unidade × escala — salvo a pílula
 *   (SELECT/START: ROUND_RECT com escala < 1), que é 1,55× mais larga,
 *   como no overlay, para o rótulo caber sem truncar ("SELECT" virava
 *   "S..." no círculo de 22dp do print).
 *
 * Geometria do padrão de gamepad (2400×1080px, dens 2,625): o canvas
 * encolhe com os insets da barra de navegação — 866×323dp com a barra
 * na lateral (48dp) ou 914×275dp com a barra embaixo. D-pad 145dp em
 * (104, 239) na variante lateral e 124dp em (110, 204) na variante
 * embaixo, sticks 105dp / 89dp, face 41–48dp, ombros 41–48dp,
 * pílulas 59×38dp / 50×32dp — tudo dentro, sem sobreposição (prova em
 * out/creator-report.md; o mesmo vale em 731×323dp e nas densidades
 * 2,5/2,75/3,0).
 */
private fun elementPreviewSize(
    canvasWidth: Dp,
    canvasHeight: Dp,
    element: ControlElement,
): Pair<Dp, Dp> {
    val unit = ControlKeyMetrics.previewKeySize(
        canvasWidth,
        canvasHeight,
        elementBaseSize(element),
    )
    return when (element.type) {
        ControlElementType.TRACKPAD -> {
            val side = unit * element.scale
            (side * 1.6f) to (side * 1.1f)
        }
        ControlElementType.STICK, ControlElementType.D_PAD -> {
            val side = unit * element.scale
            side to side
        }
        ControlElementType.BUTTON, ControlElementType.RANGE_BUTTON, ControlElementType.TRIGGER -> {
            val keyboardBound = element.bindings.any { it.target == BindingTarget.KEYBOARD }
            if (keyboardBound) {
                unit * element.scale to unit
            } else if (element.shape == ControlElementShape.ROUND_RECT &&
                element.scale < 1f
            ) {
                val height = unit * element.scale
                height * ControlKeyMetrics.gamepadPillWidthFactor to height
            } else {
                val side = unit * element.scale
                side to side
            }
        }
    }
}

@Composable
private fun CanvasElement(
    element: ControlElement,
    width: Dp,
    height: Dp,
    description: String,
    moveActions: List<CustomAccessibilityAction>,
    onOpen: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val shape = when (element.shape) {
        ControlElementShape.CIRCLE -> CircleShape
        ControlElementShape.ROUND_RECT -> MaterialTheme.shapes.medium
        ControlElementShape.SQUARE, ControlElementShape.RECT -> MaterialTheme.shapes.small
    }
    Box(
        modifier = modifier
            .size(width, height)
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
            ControlElementType.BUTTON, ControlElementType.RANGE_BUTTON, ControlElementType.TRIGGER, ControlElementType.TRACKPAD -> Text(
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
