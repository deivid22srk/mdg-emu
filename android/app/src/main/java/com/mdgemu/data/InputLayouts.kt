package com.mdgemu.data

import org.json.JSONArray
import org.json.JSONObject

/**
 * Modo do overlay de controles na tela do jogo: o gamepad virtual atual, o
 * teclado virtual (teclas DirectInput), o teclado virtual como gamepad
 * ([KEYBOARD_AS_GAMEPAD]: as teclas disparam botões/eixos do gamepad pelo
 * mesmo caminho dos botões do overlay de gamepad — ver o keymap em
 * `com.mdgemu.KEYBOARD_AS_GAMEPAD_KEYS`) ou o **mouse por toque**
 * ([TOUCH_MOUSE]: a tela inteira é um touchpad/absoluto que move o cursor
 * do guest — ver `com.mdgemu.ui.components.TouchMouseOverlay`). Global,
 * com override por jogo — o mesmo padrão dos outros settings
 * ([AppSettings.effectiveFor]).
 */
enum class ControlMode(val id: String) {
    GAMEPAD("gamepad"),
    KEYBOARD("keyboard"),
    KEYBOARD_AS_GAMEPAD("keyboard_as_gamepad"),
    TOUCH_MOUSE("touch_mouse");

    companion object {
        fun fromId(id: String?): ControlMode =
            entries.firstOrNull { it.id == id } ?: GAMEPAD
    }
}

/** Como o toque move o cursor no modo mouse ([ControlMode.TOUCH_MOUSE]). */
enum class TouchMouseMode(val id: String) {
    /** Trackpad: mover o dedo move o cursor relativo (padrão). */
    TRACKPAD("trackpad"),

    /** Absoluto: o cursor vai para onde o dedo toca (mapeado ao jogo). */
    ABSOLUTE("absolute");

    companion object {
        fun fromId(id: String?): TouchMouseMode =
            entries.firstOrNull { it.id == id } ?: TRACKPAD
    }
}

/** Para onde vai a direção do analógico esquerdo no modo gamepad. */
enum class StickKeyMap(val id: String) {
    OFF("off"),
    WASD("wasd"),
    ARROWS("arrows");

    /** DIK da direção; `null` = o analógico manda o eixo normal. */
    fun dikFor(direction: StickDirection): Int? = when (this) {
        OFF -> null
        WASD -> when (direction) {
            StickDirection.UP -> Dik.W
            StickDirection.LEFT -> Dik.A
            StickDirection.DOWN -> Dik.S
            StickDirection.RIGHT -> Dik.D
        }
        ARROWS -> when (direction) {
            StickDirection.UP -> Dik.UP
            StickDirection.LEFT -> Dik.LEFT
            StickDirection.DOWN -> Dik.DOWN
            StickDirection.RIGHT -> Dik.RIGHT
        }
    }

    companion object {
        fun fromId(id: String?): StickKeyMap =
            entries.firstOrNull { it.id == id } ?: OFF
    }
}

enum class StickDirection { UP, LEFT, DOWN, RIGHT }

/** Scan-codes DirectInput (DIK) usados pelo teclado virtual. */
object Dik {
    const val ESCAPE = 0x01
    const val TAB = 0x0F
    const val RETURN = 0x1C
    const val LCONTROL = 0x1D
    const val LSHIFT = 0x2A
    const val RSHIFT = 0x36
    const val LALT = 0x38
    const val SPACE = 0x39
    const val CAPITAL = 0x3A
    const val BACKSPACE = 0x0E
    const val DELETE = 0xD3
    const val INSERT = 0xD2
    const val HOME = 0xC7
    const val END = 0xCF
    const val PGUP = 0xC9
    const val PGDN = 0xD1
    const val UP = 0xC8
    const val DOWN = 0xD0
    const val LEFT = 0xCB
    const val RIGHT = 0xCD
    const val W = 0x11
    const val A = 0x1E
    const val S = 0x1F
    const val D = 0x20
    // Letras do perfil teclado-como-gamepad (ver KEYBOARD_AS_GAMEPAD_KEYS).
    const val Q = 0x10
    const val E = 0x12
    const val I = 0x17
    const val J = 0x24
    const val K = 0x25
    const val L = 0x26

    private val LETTER_DIK = mapOf(
        'q' to 0x10, 'w' to 0x11, 'e' to 0x12, 'r' to 0x13, 't' to 0x14,
        'y' to 0x15, 'u' to 0x16, 'i' to 0x17, 'o' to 0x18, 'p' to 0x19,
        'a' to 0x1E, 's' to 0x1F, 'd' to 0x20, 'f' to 0x21, 'g' to 0x22,
        'h' to 0x23, 'j' to 0x24, 'k' to 0x25, 'l' to 0x26,
        'z' to 0x2C, 'x' to 0x2D, 'c' to 0x2E, 'v' to 0x2F, 'b' to 0x30,
        'n' to 0x31, 'm' to 0x32,
    )

    /** (DIK, shift?) p/ um caractere digitado no diálogo de nome (IME). */
    fun forChar(c: Char): Pair<Int, Boolean>? = when (c) {
        in 'a'..'z' -> LETTER_DIK.getValue(c) to false
        in 'A'..'Z' -> LETTER_DIK.getValue(c.lowercaseChar()) to true
        '1' -> 0x02 to false; '!' -> 0x02 to true
        '2' -> 0x03 to false; '@' -> 0x03 to true
        '3' -> 0x04 to false; '#' -> 0x04 to true
        '4' -> 0x05 to false; '$' -> 0x05 to true
        '5' -> 0x06 to false; '%' -> 0x06 to true
        '6' -> 0x07 to false; '^' -> 0x07 to true
        '7' -> 0x08 to false; '&' -> 0x08 to true
        '8' -> 0x09 to false; '*' -> 0x09 to true
        '9' -> 0x0A to false; '(' -> 0x0A to true
        '0' -> 0x0B to false; ')' -> 0x0B to true
        '-' -> 0x0C to false; '_' -> 0x0C to true
        '=' -> 0x0D to false; '+' -> 0x0D to true
        '[' -> 0x1A to false; '{' -> 0x1A to true
        ']' -> 0x1B to false; '}' -> 0x1B to true
        ';' -> 0x27 to false; ':' -> 0x27 to true
        '\'' -> 0x28 to false; '"' -> 0x28 to true
        '`' -> 0x29 to false; '~' -> 0x29 to true
        '\\' -> 0x2B to false; '|' -> 0x2B to true
        ',' -> 0x33 to false; '<' -> 0x33 to true
        '.' -> 0x34 to false; '>' -> 0x34 to true
        '/' -> 0x35 to false; '?' -> 0x35 to true
        ' ' -> SPACE to false
        else -> null
    }
}

/** Uma tecla do catálogo do editor (rótulo curto + DIK). */
data class KeyDef(val dik: Int, val label: String, val group: KeyGroup)

enum class KeyGroup { LETTERS, DIGITS, FUNCTION, ARROWS, MODIFIERS, SYSTEM }

/** Catálogo de teclas que o editor oferece (letras, números, F1–F12, setas, modificadores, sistema). */
val KEY_CATALOG: List<KeyDef> = buildList {
    // Letras (A–Z): DIK 0x10–0x19, 0x1E–0x26, 0x2C–0x32.
    val letters = listOf(
        "Q" to 0x10, "W" to 0x11, "E" to 0x12, "R" to 0x13, "T" to 0x14,
        "Y" to 0x15, "U" to 0x16, "I" to 0x17, "O" to 0x18, "P" to 0x19,
        "A" to 0x1E, "S" to 0x1F, "D" to 0x20, "F" to 0x21, "G" to 0x22,
        "H" to 0x23, "J" to 0x24, "K" to 0x25, "L" to 0x26,
        "Z" to 0x2C, "X" to 0x2D, "C" to 0x2E, "V" to 0x2F, "B" to 0x30,
        "N" to 0x31, "M" to 0x32,
    )
    letters.forEach { (label, dik) -> add(KeyDef(dik, label, KeyGroup.LETTERS)) }
    listOf(
        "1" to 0x02, "2" to 0x03, "3" to 0x04, "4" to 0x05, "5" to 0x06,
        "6" to 0x07, "7" to 0x08, "8" to 0x09, "9" to 0x0A, "0" to 0x0B,
    ).forEach { (label, dik) -> add(KeyDef(dik, label, KeyGroup.DIGITS)) }
    (1..12).forEach { n -> add(KeyDef(0x3A + n, "F$n", KeyGroup.FUNCTION)) }
    add(KeyDef(Dik.UP, "↑", KeyGroup.ARROWS))
    add(KeyDef(Dik.DOWN, "↓", KeyGroup.ARROWS))
    add(KeyDef(Dik.LEFT, "←", KeyGroup.ARROWS))
    add(KeyDef(Dik.RIGHT, "→", KeyGroup.ARROWS))
    add(KeyDef(Dik.HOME, "Home", KeyGroup.ARROWS))
    add(KeyDef(Dik.END, "End", KeyGroup.ARROWS))
    add(KeyDef(Dik.PGUP, "PgUp", KeyGroup.ARROWS))
    add(KeyDef(Dik.PGDN, "PgDn", KeyGroup.ARROWS))
    add(KeyDef(Dik.LSHIFT, "Shift", KeyGroup.MODIFIERS))
    add(KeyDef(Dik.RSHIFT, "Shift R", KeyGroup.MODIFIERS))
    add(KeyDef(Dik.LCONTROL, "Ctrl", KeyGroup.MODIFIERS))
    add(KeyDef(0x9D, "Ctrl R", KeyGroup.MODIFIERS))
    add(KeyDef(Dik.LALT, "Alt", KeyGroup.MODIFIERS))
    add(KeyDef(0xB8, "Alt R", KeyGroup.MODIFIERS))
    add(KeyDef(Dik.CAPITAL, "Caps", KeyGroup.MODIFIERS))
    add(KeyDef(Dik.ESCAPE, "ESC", KeyGroup.SYSTEM))
    add(KeyDef(Dik.TAB, "TAB", KeyGroup.SYSTEM))
    add(KeyDef(Dik.RETURN, "ENTER", KeyGroup.SYSTEM))
    add(KeyDef(Dik.SPACE, "SPACE", KeyGroup.SYSTEM))
    add(KeyDef(Dik.BACKSPACE, "BKSP", KeyGroup.SYSTEM))
    add(KeyDef(Dik.DELETE, "DEL", KeyGroup.SYSTEM))
    add(KeyDef(Dik.INSERT, "INS", KeyGroup.SYSTEM))
}

/** O que um botão posicionável dispara: ação do gamepad ([EmuInput]) ou tecla (DIK). */
enum class ButtonKind { GAMEPAD, KEY }

/**
 * Um botão posicionável dos overlays (teclado virtual ou extra do gamepad).
 * `x`/`y` são o centro do botão em fração da largura/altura da tela
 * (0..1), para o layout valer em qualquer tamanho de tela; `size` é o
 * multiplicador de largura (teclas largas como SPACE/ENTER usam 2–3).
 */
data class ControlButton(
    val id: String,
    val kind: ButtonKind,
    val code: Int,
    val label: String,
    val x: Float,
    val y: Float,
    val size: Float = 1f,
)

/** Tela de referência dos layouts posicionáveis, em dp (paisagem 800×360).
 * Os centros das teclas do padrão são escritos em dp nesta tela e
 * convertidos para fração — o layout vale em qualquer tamanho de tela.
 * Também é a base da prévia do editor (`ControlKeyMetrics`). */
const val LAYOUT_REFERENCE_WIDTH_DP = 800f
const val LAYOUT_REFERENCE_HEIGHT_DP = 360f

/** Layout do teclado virtual: só a lista de botões (o padrão vem de [defaultKeyboardLayout]). */
data class KeyboardLayout(val buttons: List<ControlButton> = defaultKeyboardLayout())

/** Clusters do overlay do gamepad que o editor pode esconder/mover. */
enum class GamepadCluster(val id: String) {
    DPAD("dpad"),
    FACE("face"),
    STICK_LEFT("stick_left"),
    STICK_RIGHT("stick_right"),
    SHOULDERS("shoulders"),
    SYSTEM("system");

    companion object {
        fun fromId(id: String?): GamepadCluster? =
            entries.firstOrNull { it.id == id }
    }
}

/** Deslocamento de um cluster, em fração da tela (-0,2..0,2). */
data class ClusterOffset(val x: Float = 0f, val y: Float = 0f)

/**
 * Layout do modo gamepad: botões extras posicionáveis + clusters
 * escondidos + deslocamentos dos clusters. Vazio = o overlay como hoje.
 */
data class GamepadLayout(
    val extras: List<ControlButton> = emptyList(),
    val hiddenClusters: Set<GamepadCluster> = emptySet(),
    val offsets: Map<GamepadCluster, ClusterOffset> = emptyMap(),
) {
    val isDefault: Boolean
        get() = extras.isEmpty() && hiddenClusters.isEmpty() &&
            offsets.values.all { it.x == 0f && it.y == 0f }

    fun offsetFor(cluster: GamepadCluster): ClusterOffset =
        offsets[cluster] ?: ClusterOffset()
}

/**
 * Teclado padrão: clusters compactos nas bordas, centro livre — como o
 * teclado virtual do print de referência do usuário (Warcraft III).
 *
 * O padrão antigo era uma grade QWERTY 14×4 cobrindo a tela inteira, com
 * teclas dimensionadas por fração da tela (`maxWidth/14`, `maxHeight/4`):
 * 44 teclas, ~77% da tela coberta, por cima do StatsPill, do botão de
 * menu e do R. O novo padrão tem 20 teclas em 3 grupos, tecla de 48dp
 * fixos (`ControlKeyMetrics`), nos centros abaixo (em dp na tela de
 * referência [LAYOUT_REFERENCE_WIDTH_DP]×[LAYOUT_REFERENCE_HEIGHT_DP],
 * convertidos para fração — o layout vale em qualquer tela):
 *
 * - Faixa superior (7 teclas, abaixo da faixa do topo): 1 2 3 U V W X.
 * - Esquerda, canto inferior (2 colunas × 5 fileiras): ESC DEL / TAB ↑ /
 *   ← → / SHIFT ↓ / CTRL ALT.
 * - Direita, canto inferior (2 colunas × 2 fileiras): BKSP largo em cima,
 *   SPACE e ENTER embaixo.
 *
 * A faixa do topo (72dp) fica livre para StatsPill, botão de menu e R, e
 * o centro da tela fica livre para o jogo (prova de geometria em
 * /tmp/kbd-geometry.py: 0 violações em 800×360dp e 960×540dp). Layouts já
 * salvos pelo usuário não mudam — só o padrão. O botão MRB do print de
 * referência não entra: não existe caminho de injeção de botão de mouse
 * no emulador (só teclado e gamepad), então não há como entregá-lo ao jogo.
 *
 * As teclas medem 48dp fixos (`ControlKeyMetrics`); os centros abaixo
 * são em dp na tela de referência.
 */
fun defaultKeyboardLayout(): List<ControlButton> {
    // Centro da tecla em dp na tela de referência; `size` é o multiplicador
    // de largura (BKSP ocupa 2 colunas). Margem 16dp, vão 6dp entre teclas.
    fun key(dik: Int, label: String, centerXDp: Float, centerYDp: Float, span: Float = 1f): ControlButton =
        ControlButton(
            id = "kbd-%02x".format(dik),
            kind = ButtonKind.KEY,
            code = dik,
            label = label,
            x = centerXDp / LAYOUT_REFERENCE_WIDTH_DP,
            y = centerYDp / LAYOUT_REFERENCE_HEIGHT_DP,
            size = span,
        )
    return listOf(
        // Faixa superior: 1 2 3 U V W X (topo 80dp, abaixo da faixa do topo).
        key(0x02, "1", 238f, 104f),
        key(0x03, "2", 292f, 104f),
        key(0x04, "3", 346f, 104f),
        key(0x16, "U", 400f, 104f),
        key(0x2F, "V", 454f, 104f),
        key(0x11, "W", 508f, 104f),
        key(0x2D, "X", 562f, 104f),
        // Esquerda: ESC DEL / TAB ↑ / ← → / SHIFT ↓ / CTRL ALT.
        key(Dik.ESCAPE, "ESC", 40f, 104f),
        key(Dik.DELETE, "DEL", 94f, 104f),
        key(Dik.TAB, "TAB", 40f, 158f),
        key(Dik.UP, "↑", 94f, 158f),
        key(Dik.LEFT, "←", 40f, 212f),
        key(Dik.RIGHT, "→", 94f, 212f),
        key(Dik.LSHIFT, "SHIFT", 40f, 266f),
        key(Dik.DOWN, "↓", 94f, 266f),
        key(Dik.LCONTROL, "CTRL", 40f, 320f),
        key(Dik.LALT, "ALT", 94f, 320f),
        // Direita: BKSP largo em cima, SPACE e ENTER embaixo.
        key(Dik.BACKSPACE, "BKSP", 733f, 266f, span = 2f),
        key(Dik.SPACE, "SPACE", 706f, 320f),
        key(Dik.RETURN, "ENTER", 760f, 320f),
    )
}

// --- Serialização (org.json, mesmo estilo do SettingsRepository) -----------

private fun encodeButton(button: ControlButton): JSONObject = JSONObject().apply {
    put("id", button.id)
    put("k", if (button.kind == ButtonKind.KEY) "key" else "pad")
    put("c", button.code)
    put("l", button.label)
    put("x", button.x.toDouble())
    put("y", button.y.toDouble())
    put("s", button.size.toDouble())
}

private fun decodeButton(raw: JSONObject?): ControlButton? {
    if (raw == null) return null
    return runCatching {
        ControlButton(
            id = raw.optString("id").takeIf { it.isNotBlank() } ?: return null,
            kind = if (raw.optString("k") == "pad") ButtonKind.GAMEPAD else ButtonKind.KEY,
            code = raw.optInt("c"),
            label = raw.optString("l").takeIf { it.isNotBlank() } ?: return null,
            x = raw.optDouble("x").toFloat().coerceIn(0f, 1f),
            y = raw.optDouble("y").toFloat().coerceIn(0f, 1f),
            size = raw.optDouble("s", 1.0).toFloat().coerceIn(0.5f, 4f),
        )
    }.getOrNull()
}

fun encodeKeyboardLayout(layout: KeyboardLayout): String =
    JSONArray().apply {
        layout.buttons.forEach { put(encodeButton(it)) }
    }.toString()

fun decodeKeyboardLayout(raw: String?): KeyboardLayout {
    if (raw.isNullOrBlank()) return KeyboardLayout()
    return runCatching {
        val array = JSONArray(raw)
        val buttons = buildList {
            for (i in 0 until array.length()) {
                decodeButton(array.optJSONObject(i))?.let(::add)
            }
        }
        if (buttons.isEmpty()) KeyboardLayout() else KeyboardLayout(buttons)
    }.getOrDefault(KeyboardLayout())
}

fun encodeGamepadLayout(layout: GamepadLayout): String = JSONObject().apply {
    put("extras", JSONArray().apply {
        layout.extras.forEach { put(encodeButton(it)) }
    })
    put("hidden", JSONArray().apply {
        layout.hiddenClusters.forEach { put(it.id) }
    })
    put("off", JSONObject().apply {
        layout.offsets.forEach { (cluster, offset) ->
            put(cluster.id, JSONArray().apply {
                put(offset.x.toDouble())
                put(offset.y.toDouble())
            })
        }
    })
}.toString()

fun decodeGamepadLayout(raw: String?): GamepadLayout {
    if (raw.isNullOrBlank()) return GamepadLayout()
    return runCatching {
        val root = JSONObject(raw)
        val extras = buildList {
            val array = root.optJSONArray("extras") ?: return@buildList
            for (i in 0 until array.length()) {
                decodeButton(array.optJSONObject(i))?.let(::add)
            }
        }
        val hidden = buildSet {
            val array = root.optJSONArray("hidden") ?: return@buildSet
            for (i in 0 until array.length()) {
                GamepadCluster.fromId(array.optString(i))?.let(::add)
            }
        }
        val offsets = buildMap {
            val obj = root.optJSONObject("off") ?: return@buildMap
            val keys = obj.keys()
            while (keys.hasNext()) {
                val key = keys.next()
                val cluster = GamepadCluster.fromId(key) ?: continue
                val pair = obj.optJSONArray(key) ?: continue
                put(
                    cluster,
                    ClusterOffset(
                        x = pair.optDouble(0).toFloat().coerceIn(-0.2f, 0.2f),
                        y = pair.optDouble(1).toFloat().coerceIn(-0.2f, 0.2f),
                    ),
                )
            }
        }
        GamepadLayout(extras = extras, hiddenClusters = hidden, offsets = offsets)
    }.getOrDefault(GamepadLayout())
}
