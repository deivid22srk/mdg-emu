package com.mdgemu.data

import org.json.JSONArray
import org.json.JSONObject

/**
 * Modo do overlay de controles na tela do jogo: o gamepad virtual atual ou
 * o teclado virtual (teclas DirectInput). Global, com override por jogo —
 * o mesmo padrão dos outros settings ([AppSettings.effectiveFor]).
 */
enum class ControlMode(val id: String) {
    GAMEPAD("gamepad"),
    KEYBOARD("keyboard");

    companion object {
        fun fromId(id: String?): ControlMode =
            entries.firstOrNull { it.id == id } ?: GAMEPAD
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
 * Teclado padrão: grade 14 colunas × 4 fileiras, inspirado no teclado
 * virtual do print do usuário — ESC/TAB/BKSP e setas em cima, fileiras de
 * letras e números, modificadores e SPACE embaixo.
 */
fun defaultKeyboardLayout(): List<ControlButton> {
    fun key(dik: Int, label: String, col: Int, row: Int, span: Float = 1f): ControlButton {
        val x = (col + span / 2f) / 14f
        val y = (row + 0.5f) / 4f
        return ControlButton(
            id = "kbd-%02x".format(dik),
            kind = ButtonKind.KEY,
            code = dik,
            label = label,
            x = x,
            y = y,
            size = span,
        )
    }
    return listOf(
        // Fileira 0: sistema + números + seta para cima.
        key(Dik.ESCAPE, "ESC", 0, 0),
        key(0x02, "1", 1, 0),
        key(0x03, "2", 2, 0),
        key(0x04, "3", 3, 0),
        key(0x05, "4", 4, 0),
        key(0x06, "5", 5, 0),
        key(Dik.TAB, "TAB", 7, 0, span = 2f),
        key(Dik.BACKSPACE, "BKSP", 10, 0, span = 2f),
        key(Dik.UP, "↑", 13, 0),
        // Fileira 1: Q–P + setas.
        key(0x10, "Q", 0, 1),
        key(0x11, "W", 1, 1),
        key(0x12, "E", 2, 1),
        key(0x13, "R", 3, 1),
        key(0x14, "T", 4, 1),
        key(0x15, "Y", 5, 1),
        key(0x16, "U", 6, 1),
        key(0x17, "I", 7, 1),
        key(0x18, "O", 8, 1),
        key(0x19, "P", 9, 1),
        key(Dik.LEFT, "←", 11, 1),
        key(Dik.DOWN, "↓", 12, 1),
        key(Dik.RIGHT, "→", 13, 1),
        // Fileira 2: A–L + ENTER + DEL.
        key(0x1E, "A", 0, 2),
        key(0x1F, "S", 1, 2),
        key(0x20, "D", 2, 2),
        key(0x21, "F", 3, 2),
        key(0x22, "G", 4, 2),
        key(0x23, "H", 5, 2),
        key(0x24, "J", 6, 2),
        key(0x25, "K", 7, 2),
        key(0x26, "L", 8, 2),
        key(Dik.RETURN, "ENTER", 10, 2, span = 2f),
        key(Dik.DELETE, "DEL", 12, 2),
        // Fileira 3: SHIFT, Z–M, SPACE, CTRL, ALT.
        key(Dik.LSHIFT, "SHIFT", 0, 3, span = 2f),
        key(0x2C, "Z", 2, 3),
        key(0x2D, "X", 3, 3),
        key(0x2E, "C", 4, 3),
        key(0x2F, "V", 5, 3),
        key(0x30, "B", 6, 3),
        key(0x31, "N", 7, 3),
        key(0x32, "M", 8, 3),
        key(Dik.SPACE, "SPACE", 9, 3, span = 3f),
        key(Dik.LCONTROL, "CTRL", 12, 3),
        key(Dik.LALT, "ALT", 13, 3),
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
