package com.mdgemu.data

import com.mdgemu.EmuInput
import java.util.UUID
import org.json.JSONArray
import org.json.JSONObject

/**
 * Perfis de controles, no modelo do editor do Winlator: um perfil é uma
 * lista de elementos posicionáveis em coordenadas normalizadas (0..1),
 * cada um com suas ligações (tecla DIK ou ação do gamepad). Não há
 * ligação de mouse: não existe caminho de injeção de botão de mouse no
 * emulador, só teclado e gamepad.
 *
 * Os layouts antigos ([KeyboardLayout]/[GamepadLayout]) continuam
 * existindo como origem da migração ([migrateKeyboardLayout],
 * [migrateGamepadLayout]) e não são apagados até a migração ser validada
 * (ver [SettingsRepository.migrateControlProfilesIfNeeded]).
 */
enum class ControlElementType(val id: String) {
    BUTTON("button"),
    STICK("stick"),
    D_PAD("dpad"),
    RANGE_BUTTON("range_button"),
    TRACKPAD("trackpad"),
    TRIGGER("trigger");

    companion object {
        fun fromId(id: String?): ControlElementType =
            entries.firstOrNull { it.id == id } ?: BUTTON
    }
}

enum class ControlElementShape(val id: String) {
    CIRCLE("circle"),
    ROUND_RECT("round_rect"),
    SQUARE("square"),
    RECT("rect");

    companion object {
        fun fromId(id: String?): ControlElementShape =
            entries.firstOrNull { it.id == id } ?: CIRCLE
    }
}

enum class BindingTarget(val id: String) {
    KEYBOARD("key"),
    GAMEPAD("pad"),
    MOUSE("mouse");

    companion object {
        fun fromId(id: String?): BindingTarget =
            entries.firstOrNull { it.id == id } ?: KEYBOARD
    }
}

/**
 * Uma ligação de um elemento: `code` é um DIK ([Dik]) quando
 * [target] é [BindingTarget.KEYBOARD], ou uma constante de [EmuInput]
 * quando é [BindingTarget.GAMEPAD]. `label` é o rótulo curto exibido
 * (ex.: "A", "↑", "SPACE").
 */
data class ControlBinding(
    val target: BindingTarget,
    val code: Int,
    val label: String,
)

/**
 * Opções por tipo de elemento (v2). Campos sem sentido para o tipo são
 * simplesmente ignorados pelo engine. Defaults = comportamento v1.
 */
data class ElementOptions(
    /** D-pad/stick: 8 direções (diagonais) além das 4 cardinais. */
    val dpad8: Boolean = false,
    /** Stick: zona morta (fração do raio), saturação e curva (1=linear, >1 responde mais no centro). */
    val deadzone: Float = 0.12f,
    val saturation: Float = 1f,
    val curve: Float = 1f,
    /** Stick flutuante: a base segue o primeiro toque dentro da área. */
    val floating: Boolean = false,
    /** Stick → 4 direções digitais (teclas dos bindings) com limiar. */
    val digital: Boolean = false,
    val digitalThreshold: Float = 0.5f,
    /** Trackpad: sensibilidade do movimento e gestos. */
    val sensitivity: Float = 1f,
    val tapClick: Boolean = true,
    val twoFingerRightClick: Boolean = true,
    /** Faixa/trigger: nível de curso (reservado p/ gatilho analógico). */
    val analogLevel: Float = 1f,
    /** Stick: qual eixo o elemento alimenta (0 = esquerdo, 1 = direito). */
    val axis: Int = 0,
)

/**
 * Um elemento posicionável de um perfil. `x`/`y` são o centro em fração
 * da largura/altura da tela (0..1); `scale` é o multiplicador de tamanho
 * (1 = botão padrão de 48dp); `visible = false` é um cluster escondido
 * do layout antigo, preservado para o usuário poder reexibi-lo.
 */
data class ControlElement(
    val id: String,
    val type: ControlElementType,
    val shape: ControlElementShape,
    val x: Float,
    val y: Float,
    val scale: Float = 1f,
    val opacity: Float = 1f,
    val bindings: List<ControlBinding> = emptyList(),
    val label: String = "",
    val toggle: Boolean = false,
    val visible: Boolean = true,
    /** v2: ícone do catálogo (null = usa [label]). */
    val icon: String? = null,
    /** v2: ms de hold para soltar (0 = solta no dedo). */
    val holdMs: Int = 0,
    /** v2: feedback tátil ao pressionar. */
    val haptic: Boolean = true,
    /** v2: opções por tipo ([ElementOptions]). */
    val options: ElementOptions = ElementOptions(),
)

/** Um perfil de controles: elementos + modo + velocidade do cursor. */
data class ControlProfile(
    val id: String,
    val name: String,
    val mode: ControlMode,
    val elements: List<ControlElement>,
    val cursorSpeed: Float = 1f,
    /** Schema: 1 = pré-editor-v2 (sem opções/ícone), 2 = atual. */
    val version: Int = 2,
)

const val DEFAULT_KEYBOARD_PROFILE_ID = "default-keyboard"
const val DEFAULT_GAMEPAD_PROFILE_ID = "default-gamepad"
const val DEFAULT_KEYBOARD_AS_GAMEPAD_PROFILE_ID = "default-keyboard-as-gamepad"

/**
 * Âncora de um cluster do overlay do gamepad, em fração da tela — os
 * centros reais dos clusters no overlay (GamepadOverlay, em
 * ui/components) na tela de referência 800×360dp, arredondados para a
 * grade de 2% do editor:
 *
 * - D-pad (101, 267)dp e face (699, 267)dp: caixa de 162dp (3 botões)
 *   alinhada embaixo, com margem de 20dp nas laterais e 12dp embaixo;
 * - analógicos (151, 118)dp e (649, 118)dp: 116,6dp, 72,9dp para dentro
 *   e 172dp acima da base — as âncoras antigas (0,24/0,76; 0,52)
 *   desenhavam os sticks 70dp abaixo e 40dp para dentro do lugar, um
 *   por cima do outro no centro;
 * - ombros (47, 39)dp e (753, 39)dp: botão de 54dp no topo, margem 20dp;
 * - sistema y=0,90: pílulas de 42dp, 4dp acima da base.
 *
 * As âncoras antigas vinham do editor antigo e não batiam com o overlay:
 * o editor mostrava um layout que o jogo nunca usa. O deslocamento
 * editado do cluster ([GamepadLayout.offsets]) soma aqui, sem perda.
 */
fun gamepadClusterAnchor(cluster: GamepadCluster): Pair<Float, Float> = when (cluster) {
    GamepadCluster.DPAD -> 0.12f to 0.74f
    GamepadCluster.FACE -> 0.88f to 0.74f
    GamepadCluster.STICK_LEFT -> 0.18f to 0.32f
    GamepadCluster.STICK_RIGHT -> 0.82f to 0.32f
    GamepadCluster.SHOULDERS -> 0.50f to 0.10f
    GamepadCluster.SYSTEM -> 0.50f to 0.90f
}

/** Perfil padrão do modo teclado: o teclado padrão atual, como elementos. */
fun defaultKeyboardProfile(): ControlProfile =
    migrateKeyboardLayout(KeyboardLayout()).copy(
        id = DEFAULT_KEYBOARD_PROFILE_ID,
        name = "Teclado padrão",
        mode = ControlMode.KEYBOARD,
    )

/**
 * Perfil padrão do modo gamepad: os clusters atuais do overlay como
 * elementos nas âncoras de [gamepadClusterAnchor]. O D-pad é um elemento
 * [ControlElementType.D_PAD] com as 4 direções; cada analógico é um
 * [ControlElementType.STICK]; face, ombros e sistema são botões nas
 * posições relativas que o overlay usa hoje (face em cruz dentro de um
 * quadrado de 3 botões de lado, ombros nas bordas do topo, SELECT/START
 * lado a lado no centro inferior).
 */
fun defaultGamepadProfile(): ControlProfile =
    migrateGamepadLayout(GamepadLayout()).copy(
        id = DEFAULT_GAMEPAD_PROFILE_ID,
        name = "Gamepad padrão",
        mode = ControlMode.GAMEPAD,
    )

/** Perfil padrão de um modo; teclado-como-gamepad reusa o teclado padrão. */
fun defaultProfileFor(mode: ControlMode): ControlProfile = when (mode) {
    ControlMode.KEYBOARD -> defaultKeyboardProfile()
    ControlMode.GAMEPAD -> defaultGamepadProfile()
    // O modo mouse não usa perfil (opções globais); o contrato do tipo
    // exige um valor — devolve o padrão do gamepad sem efeito aqui.
    ControlMode.TOUCH_MOUSE -> defaultGamepadProfile()
    ControlMode.KEYBOARD_AS_GAMEPAD -> defaultKeyboardProfile().copy(
        id = DEFAULT_KEYBOARD_AS_GAMEPAD_PROFILE_ID,
        name = "Teclado como gamepad padrão",
        mode = ControlMode.KEYBOARD_AS_GAMEPAD,
    )
}

private fun buttonToElement(button: ControlButton): ControlElement =
    ControlElement(
        id = button.id,
        type = ControlElementType.BUTTON,
        shape = ControlElementShape.ROUND_RECT,
        x = button.x,
        y = button.y,
        scale = button.size,
        bindings = listOf(
            ControlBinding(
                target = if (button.kind == ButtonKind.KEY) {
                    BindingTarget.KEYBOARD
                } else {
                    BindingTarget.GAMEPAD
                },
                code = button.code,
                label = button.label,
            ),
        ),
        label = button.label,
    )

/**
 * Migração sem perda do teclado virtual: cada botão vira um elemento
 * BUTTON com mesma posição, tamanho (`size` → `scale`), rótulo e ligação.
 */
fun migrateKeyboardLayout(layout: KeyboardLayout): ControlProfile =
    ControlProfile(
        id = "migrated-keyboard",
        name = "Teclado (migrado)",
        mode = ControlMode.KEYBOARD,
        elements = layout.buttons.map(::buttonToElement),
    )

private fun gamepadButton(
    id: String,
    code: Int,
    label: String,
    x: Float,
    y: Float,
    scale: Float = 1f,
    shape: ControlElementShape = ControlElementShape.CIRCLE,
    visible: Boolean = true,
): ControlElement = ControlElement(
    id = id,
    type = ControlElementType.BUTTON,
    shape = shape,
    x = x,
    y = y,
    scale = scale,
    bindings = listOf(
        ControlBinding(BindingTarget.GAMEPAD, code, label),
    ),
    label = label,
    visible = visible,
)

/**
 * Migração sem perda do gamepad: os botões extras viram elementos BUTTON
 * como no teclado; cada cluster vira elemento(s) na âncora +
 * deslocamento editado, com `visible = false` quando estava escondido.
 * O deslocamento de um botão da face/ombro/sistema move o cluster todo:
 * a posição do elemento é âncora + deslocamento + posição relativa do
 * botão dentro do cluster.
 */
fun migrateGamepadLayout(layout: GamepadLayout): ControlProfile {
    fun at(cluster: GamepadCluster): Pair<Float, Float> {
        val anchor = gamepadClusterAnchor(cluster)
        val offset = layout.offsetFor(cluster)
        return (anchor.first + offset.x) to (anchor.second + offset.y)
    }
    fun hidden(cluster: GamepadCluster): Boolean = cluster in layout.hiddenClusters

    val elements = buildList {
        // D-pad: um elemento com as 4 direções (padSize = 3× o botão).
        val (dpadX, dpadY) = at(GamepadCluster.DPAD)
        add(
            ControlElement(
                id = "cluster-dpad",
                type = ControlElementType.D_PAD,
                shape = ControlElementShape.CIRCLE,
                x = dpadX,
                y = dpadY,
                scale = 3f,
                bindings = listOf(
                    ControlBinding(BindingTarget.GAMEPAD, EmuInput.DPAD_UP, "↑"),
                    ControlBinding(BindingTarget.GAMEPAD, EmuInput.DPAD_DOWN, "↓"),
                    ControlBinding(BindingTarget.GAMEPAD, EmuInput.DPAD_LEFT, "←"),
                    ControlBinding(BindingTarget.GAMEPAD, EmuInput.DPAD_RIGHT, "→"),
                ),
                label = "D-pad",
                visible = !hidden(GamepadCluster.DPAD),
            ),
        )
        // Face: 4 botões em cruz; o centro de cada um fica a um botão de
        // distância do centro do cluster (54dp em 800×360dp de referência).
        val (faceX, faceY) = at(GamepadCluster.FACE)
        val dx = 54f / LAYOUT_REFERENCE_WIDTH_DP
        val dy = 54f / LAYOUT_REFERENCE_HEIGHT_DP
        val faceVisible = !hidden(GamepadCluster.FACE)
        add(gamepadButton("pad-y", EmuInput.BUTTON_Y, "Y", faceX, faceY - dy, visible = faceVisible))
        add(gamepadButton("pad-a", EmuInput.BUTTON_A, "A", faceX, faceY + dy, visible = faceVisible))
        add(gamepadButton("pad-x", EmuInput.BUTTON_X, "X", faceX - dx, faceY, visible = faceVisible))
        add(gamepadButton("pad-b", EmuInput.BUTTON_B, "B", faceX + dx, faceY, visible = faceVisible))
        // Analógicos: um elemento STICK por lado (stickSize = 2,16× o botão).
        val (stickLX, stickLY) = at(GamepadCluster.STICK_LEFT)
        add(
            ControlElement(
                id = "stick-left",
                type = ControlElementType.STICK,
                shape = ControlElementShape.CIRCLE,
                x = stickLX,
                y = stickLY,
                scale = 2.16f,
                bindings = listOf(
                    ControlBinding(BindingTarget.GAMEPAD, EmuInput.STICK_LEFT, "L"),
                ),
                label = "Analógico esquerdo",
                visible = !hidden(GamepadCluster.STICK_LEFT),
            ),
        )
        val (stickRX, stickRY) = at(GamepadCluster.STICK_RIGHT)
        add(
            ControlElement(
                id = "stick-right",
                type = ControlElementType.STICK,
                shape = ControlElementShape.CIRCLE,
                x = stickRX,
                y = stickRY,
                scale = 2.16f,
                bindings = listOf(
                    ControlBinding(BindingTarget.GAMEPAD, EmuInput.STICK_RIGHT, "R"),
                ),
                label = "Analógico direito",
                // Sem axis=1 o stick direito alimentava o eixo esquerdo
                // (o engine também infere pela ligação, p/ perfis já
                // salvos sem o campo).
                options = ElementOptions(axis = 1),
                visible = !hidden(GamepadCluster.STICK_RIGHT),
            ),
        )
        // Ombros: botões nas bordas do topo (centro a 47dp da borda:
        // margem de 20dp + meio botão de 54dp).
        val (_, shouldersY) = at(GamepadCluster.SHOULDERS)
        val shouldersVisible = !hidden(GamepadCluster.SHOULDERS)
        add(gamepadButton("pad-l", EmuInput.SHOULDER_L, "L", 0.06f, shouldersY, visible = shouldersVisible))
        add(gamepadButton("pad-r", EmuInput.SHOULDER_R, "R", 0.94f, shouldersY, visible = shouldersVisible))
        // Sistema: SELECT/START lado a lado, em pílula (0,78× o botão).
        val (systemX, systemY) = at(GamepadCluster.SYSTEM)
        val systemVisible = !hidden(GamepadCluster.SYSTEM)
        add(
            gamepadButton(
                "pad-select", EmuInput.SELECT, "SELECT",
                systemX - 0.05f, systemY, scale = 0.78f,
                shape = ControlElementShape.ROUND_RECT, visible = systemVisible,
            ),
        )
        add(
            gamepadButton(
                "pad-start", EmuInput.START, "START",
                systemX + 0.05f, systemY, scale = 0.78f,
                shape = ControlElementShape.ROUND_RECT, visible = systemVisible,
            ),
        )
        // Extras posicionáveis do layout antigo, sem perda.
        layout.extras.mapTo(this, ::buttonToElement)
    }
    return ControlProfile(
        id = "migrated-gamepad",
        name = "Gamepad (migrado)",
        mode = ControlMode.GAMEPAD,
        elements = elements,
    )
}

/**
 * Perfil ativo para um jogo: o perfil por jogo vence; sem entrada por
 * jogo, o ativo global do modo; sem entrada global, o padrão do modo.
 * Uma entrada presente mas inválida (id desconhecido ou de outro modo)
 * cai direto no padrão do modo — não desce para o nível seguinte.
 */
fun resolveActiveProfile(
    profiles: List<ControlProfile>,
    activeByMode: Map<ControlMode, String>,
    perGame: Map<String, String>,
    mode: ControlMode,
    gameKey: String?,
): ControlProfile {
    val byId = profiles.associateBy { it.id }
    val perGameId = gameKey?.let { perGame[it] }
    if (perGameId != null) {
        return byId[perGameId]?.takeIf { it.mode == mode } ?: defaultProfileFor(mode)
    }
    val globalId = activeByMode[mode]
    if (globalId != null) {
        return byId[globalId]?.takeIf { it.mode == mode } ?: defaultProfileFor(mode)
    }
    return defaultProfileFor(mode)
}

/** Resultado da migração dos layouts antigos para perfis. */
data class MigratedControlProfiles(
    val profiles: List<ControlProfile>,
    val activeByMode: Map<ControlMode, String>,
    val perGame: Map<String, String>,
)

/**
 * Migração dos layouts salvos (global + overrides por jogo) para perfis.
 * Layout global padrão (ou ausente) vira o perfil padrão do modo; layout
 * editado vira um perfil "migrado" e passa a ser o ativo global do modo.
 * Cada jogo com layout próprio ganha um perfil migrado; o ativo por jogo
 * aponta para o do modo efetivo dele (override de modo ou o global) —
 * quando o jogo tem layout dos dois modos, o outro perfil continua na
 * lista para o editor oferecer depois. Sem nenhum layout editado, só os
 * dois padrões.
 */
fun migrateLayoutsToProfiles(
    globalKeyboard: KeyboardLayout?,
    globalGamepad: GamepadLayout?,
    gameOverrides: Map<String, GameOverrides>,
    globalControlMode: ControlMode = ControlMode.GAMEPAD,
): MigratedControlProfiles {
    fun slug(gameKey: String): String =
        gameKey.map { if (it.isLetterOrDigit()) it.lowercaseChar() else '-' }
            .joinToString("").trim('-').takeIf { it.isNotBlank() } ?: "jogo"

    val profiles = mutableListOf<ControlProfile>()
    val activeByMode = mutableMapOf<ControlMode, String>()
    val perGame = mutableMapOf<String, String>()

    val keyboardProfile = if (globalKeyboard != null && globalKeyboard.buttons != defaultKeyboardLayout()) {
        migrateKeyboardLayout(globalKeyboard)
    } else {
        defaultKeyboardProfile()
    }
    val gamepadProfile = if (globalGamepad != null && !globalGamepad.isDefault) {
        migrateGamepadLayout(globalGamepad)
    } else {
        defaultGamepadProfile()
    }
    profiles += keyboardProfile
    profiles += gamepadProfile
    activeByMode[ControlMode.KEYBOARD] = keyboardProfile.id
    activeByMode[ControlMode.GAMEPAD] = gamepadProfile.id

    for ((gameKey, override) in gameOverrides) {
        val gameKeyboard = override.keyboardLayout
            ?.takeIf { it.buttons != defaultKeyboardLayout() }
            ?.let { migrateKeyboardLayout(it).copy(id = "migrated-kbd-${slug(gameKey)}") }
        val gameGamepad = override.gamepadLayout
            ?.takeIf { !it.isDefault }
            ?.let { migrateGamepadLayout(it).copy(id = "migrated-pad-${slug(gameKey)}") }
        if (gameKeyboard == null && gameGamepad == null) continue
        gameKeyboard?.let { profiles += it }
        gameGamepad?.let { profiles += it }
        val effectiveMode = override.controlMode ?: globalControlMode
        val chosen = when (effectiveMode) {
            ControlMode.KEYBOARD, ControlMode.KEYBOARD_AS_GAMEPAD -> gameKeyboard ?: gameGamepad
            ControlMode.GAMEPAD -> gameGamepad ?: gameKeyboard
            // Mouse por toque: sem perfil por jogo (nada a resolver).
            ControlMode.TOUCH_MOUSE -> null
        }
        chosen?.let { perGame[gameKey] = it.id }
    }
    return MigratedControlProfiles(
        profiles = profiles,
        activeByMode = activeByMode,
        perGame = perGame,
    )
}

/** `true` se [id] é um dos perfis padrão (um por modo): nunca é apagado. */
fun isDefaultControlProfileId(id: String): Boolean =
    id == DEFAULT_KEYBOARD_PROFILE_ID ||
        id == DEFAULT_GAMEPAD_PROFILE_ID ||
        id == DEFAULT_KEYBOARD_AS_GAMEPAD_PROFILE_ID

/** Id novo e único para um perfil criado/duplicado/importado. */
fun newProfileId(): String = UUID.randomUUID().toString()

/**
 * Nome livre dentro de [profiles]: se [base] já existe, acrescenta
 * " (cópia)", " (cópia 2)", ... — o mesmo padrão de "duplicar" dos
 * editores de perfil. A comparação ignora maiúsculas/minúsculas.
 */
fun uniqueProfileName(profiles: List<ControlProfile>, base: String): String {
    val taken = profiles.map { it.name.trim().lowercase() }.toSet()
    // Nome `trimmed` em vez de `clean`: o regex de buzzword do
    // detektDesign casa com a variável clean interpolada em string (o
    // mesmo falso positivo já documentado na baseline para IsoConverter).
    val trimmed = base.trim().takeIf { it.isNotEmpty() } ?: "Perfil"
    if (trimmed.lowercase() !in taken) return trimmed
    var n = 1
    while (true) {
        val candidate = if (n == 1) "$trimmed (cópia)" else "$trimmed (cópia $n)"
        if (candidate.lowercase() !in taken) return candidate
        n++
    }
}

// --- Operações puras sobre a lista (o ViewModel só persiste o resultado) ---

/**
 * Duplica [profileId]: novo id, nome com " (cópia)", mesmos elementos e
 * velocidade do cursor. O original fica onde estava; a cópia vai para o
 * fim. `null` se o id não existe. O padrão também pode ser duplicado —
 * é a forma de "criar a partir do padrão".
 */
fun duplicateProfileIn(
    profiles: List<ControlProfile>,
    profileId: String,
): List<ControlProfile>? {
    val source = profiles.firstOrNull { it.id == profileId } ?: return null
    val copy = source.copy(
        id = newProfileId(),
        name = uniqueProfileName(profiles, "${source.name} (cópia)"),
    )
    return profiles + copy
}

/** Renomeia [profileId] para [name] (em branco = sem efeito). */
fun renameProfileIn(
    profiles: List<ControlProfile>,
    profileId: String,
    name: String,
): List<ControlProfile> {
    val trimmed = name.trim()
    if (trimmed.isEmpty()) return profiles
    return profiles.map {
        if (it.id == profileId) it.copy(name = trimmed) else it
    }
}

/**
 * Apaga [profileId]. Um padrão (ver [isDefaultControlProfileId]) nunca
 * é apagado e um id desconhecido não muda nada. Quem chamava o perfil
 * apagado como ativo volta ao padrão — ver
 * [SettingsRepository.deleteControlProfile].
 */
fun deleteProfileIn(
    profiles: List<ControlProfile>,
    profileId: String,
): List<ControlProfile> {
    if (isDefaultControlProfileId(profileId)) return profiles
    return profiles.filterNot { it.id == profileId }
}

/**
 * Importa [imported] para dentro de [profiles]: id novo quando o id já
 * existe (o arquivo pode vir de outro aparelho) ou é de um padrão. O
 * padrão importado vira um perfil normal com id novo — o embutido não
 * é sobrescrito.
 */
fun importProfileInto(
    profiles: List<ControlProfile>,
    imported: ControlProfile,
): List<ControlProfile> {
    val takenIds = profiles.map { it.id }.toSet()
    val clean = imported.copy(
        id = if (isDefaultControlProfileId(imported.id) || imported.id in takenIds) {
            newProfileId()
        } else {
            imported.id
        },
        name = uniqueProfileName(profiles, imported.name),
    )
    return profiles + clean
}

// --- Serialização (org.json, mesmo estilo tolerante de InputLayouts.kt) ---

private fun encodeBinding(binding: ControlBinding): JSONObject = JSONObject().apply {
    put("t", binding.target.id)
    put("c", binding.code)
    put("l", binding.label)
}

private fun decodeBinding(raw: JSONObject?): ControlBinding? {
    if (raw == null || !raw.has("c")) return null
    return runCatching {
        ControlBinding(
            target = BindingTarget.fromId(raw.optString("t")),
            code = raw.optInt("c"),
            label = raw.optString("l"),
        )
    }.getOrNull()
}

private fun encodeElement(element: ControlElement): JSONObject = JSONObject().apply {
    put("id", element.id)
    put("t", element.type.id)
    put("s", element.shape.id)
    put("x", element.x.toDouble())
    put("y", element.y.toDouble())
    put("sc", element.scale.toDouble())
    put("o", element.opacity.toDouble())
    put("v", element.visible)
    put("l", element.label)
    put("tg", element.toggle)
    if (element.icon != null) put("ic", element.icon)
    if (element.holdMs != 0) put("hd", element.holdMs)
    if (!element.haptic) put("hp", element.haptic)
    put("op", JSONObject().apply {
        put("d8", element.options.dpad8)
        put("dz", element.options.deadzone.toDouble())
        put("sat", element.options.saturation.toDouble())
        put("cv", element.options.curve.toDouble())
        put("fl", element.options.floating)
        put("dg", element.options.digital)
        put("dth", element.options.digitalThreshold.toDouble())
        put("se", element.options.sensitivity.toDouble())
        put("tc", element.options.tapClick)
        put("t2", element.options.twoFingerRightClick)
        put("al", element.options.analogLevel.toDouble())
        if (element.options.axis != 0) put("ax", element.options.axis)
    })
    put("b", JSONArray().apply {
        element.bindings.forEach { put(encodeBinding(it)) }
    })
}

private fun decodeElement(raw: JSONObject?): ControlElement? {
    if (raw == null) return null
    return runCatching {
        val id = raw.optString("id").takeIf { it.isNotBlank() } ?: return null
        val bindings = buildList {
            val array = raw.optJSONArray("b") ?: return@buildList
            for (i in 0 until array.length()) {
                decodeBinding(array.optJSONObject(i))?.let(::add)
            }
        }
        ControlElement(
            id = id,
            type = ControlElementType.fromId(raw.optString("t")),
            shape = ControlElementShape.fromId(raw.optString("s")),
            x = raw.optDouble("x", 0.5).toFloat().coerceIn(0f, 1f),
            y = raw.optDouble("y", 0.5).toFloat().coerceIn(0f, 1f),
            scale = raw.optDouble("sc", 1.0).toFloat().coerceIn(0.25f, 4f),
            opacity = raw.optDouble("o", 1.0).toFloat().coerceIn(0.05f, 1f),
            bindings = bindings,
            label = raw.optString("l"),
            toggle = raw.optBoolean("tg"),
            visible = raw.optBoolean("v", true),
            icon = raw.optString("ic").takeIf { raw.has("ic") && it.isNotBlank() },
            holdMs = raw.optInt("hd", 0).coerceIn(0, 5000),
            haptic = raw.optBoolean("hp", true),
            options = run {
                val op = raw.optJSONObject("op")
                ElementOptions(
                    dpad8 = op?.optBoolean("d8") ?: false,
                    deadzone = op?.optDouble("dz", 0.12)?.toFloat()?.coerceIn(0f, 0.9f) ?: 0.12f,
                    saturation = op?.optDouble("sat", 1.0)?.toFloat()?.coerceIn(0.5f, 1f) ?: 1f,
                    curve = op?.optDouble("cv", 1.0)?.toFloat()?.coerceIn(0.5f, 3f) ?: 1f,
                    floating = op?.optBoolean("fl") ?: false,
                    digital = op?.optBoolean("dg") ?: false,
                    digitalThreshold = op?.optDouble("dth", 0.5)?.toFloat()?.coerceIn(0.1f, 0.9f) ?: 0.5f,
                    sensitivity = op?.optDouble("se", 1.0)?.toFloat()?.coerceIn(0.25f, 4f) ?: 1f,
                    tapClick = op?.optBoolean("tc", true) ?: true,
                    twoFingerRightClick = op?.optBoolean("t2", true) ?: true,
                    analogLevel = op?.optDouble("al", 1.0)?.toFloat()?.coerceIn(0.25f, 1f) ?: 1f,
                    axis = (op?.optInt("ax", 0) ?: 0).coerceIn(0, 1),
                )
            },
        )
    }.getOrNull()
}

fun encodeControlProfile(profile: ControlProfile): String = JSONObject().apply {
    put("ver", profile.version)
    put("id", profile.id)
    put("name", profile.name)
    put("mode", profile.mode.id)
    put("cursor", profile.cursorSpeed.toDouble())
    put("elements", JSONArray().apply {
        profile.elements.forEach { put(encodeElement(it)) }
    })
}.toString()

fun decodeControlProfile(raw: String?): ControlProfile? {
    if (raw.isNullOrBlank()) return null
    return runCatching {
        val root = JSONObject(raw)
        val id = root.optString("id").takeIf { it.isNotBlank() } ?: return null
        val elements = buildList {
            val array = root.optJSONArray("elements") ?: return@buildList
            for (i in 0 until array.length()) {
                decodeElement(array.optJSONObject(i))?.let(::add)
            }
        }
        ControlProfile(
            id = id,
            name = root.optString("name"),
            mode = ControlMode.fromId(root.optString("mode")),
            elements = elements,
            cursorSpeed = root.optDouble("cursor", 1.0).toFloat().coerceIn(0.25f, 4f),
            version = root.optInt("ver", 1),
        )
    }.getOrNull()
}

fun encodeControlProfiles(profiles: List<ControlProfile>): String =
    JSONArray().apply {
        profiles.forEach { put(JSONObject(encodeControlProfile(it))) }
    }.toString()

fun decodeControlProfiles(raw: String?): List<ControlProfile> {
    if (raw.isNullOrBlank()) return emptyList()
    return runCatching {
        val array = JSONArray(raw)
        buildList {
            for (i in 0 until array.length()) {
                val item = array.optJSONObject(i) ?: continue
                decodeControlProfile(item.toString())?.let(::add)
            }
        }
    }.getOrDefault(emptyList())
}
