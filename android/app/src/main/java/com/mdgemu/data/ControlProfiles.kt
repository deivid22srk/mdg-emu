package com.mdgemu.data

import java.util.UUID
import org.json.JSONArray
import org.json.JSONObject

/**
 * Modelo de perfis de controles (estilo Winlator: perfis nomeados, um por
 * jogo ou global, com criar/duplicar/renomear/apagar/importar/exportar).
 *
 * AVISO DE CONSOLIDAÇÃO — este arquivo é o CONTRATO da frente 1
 * (`ui/control-editor-winlator-profiles`), reproduzido aqui palavra por
 * palavra para esta frente compilar e testar sozinha: a frente 1 ainda não
 * tinha commitado o modelo quando esta frente começou (a worktree dela
 * estava na base `a6702a9`). Na consolidação, fica UMA só cópia — a da
 * frente 1 — e esta é apagada se for idêntica, ou o diff é resolvido a
 * favor do contrato abaixo. Nada fora deste arquivo depende de detalhes
 * que só existem aqui: os enums [ControlElementType], [ControlElementShape]
 * e [BindingTarget] e os campos de [ControlBinding] são suposições mínimas
 * desta frente (o contrato só fixou os nomes dos tipos e os campos de
 * [ControlProfile]/[ControlElement]) e a frente 1 pode estreitá-los —
 * desde que os nomes dos tipos e os campos listados no contrato não mudem,
 * nenhuma outra frente quebra.
 *
 * O que o contrato fixou (não mudar sem avisar as frentes 2/3/4):
 * - `ControlProfile(id, name, mode, elements, cursorSpeed = 1f)`
 * - `ControlElement(id, type, shape, x, y, scale, opacity, bindings,
 *   label, toggle, visible)`
 * - Perfis vivem no [SettingsRepository]: lista + ativo global por modo +
 *   ativo por jogo (gameKey → profileId).
 *
 * O perfil embutido ([DEFAULT_PROFILE_ID], "Padrão") sempre existe: é o
 * overlay como hoje, sem elementos próprios — a frente 3 define o conjunto
 * de elementos que o padrão representa no canvas. Ele nunca é apagado nem
 * exportado como arquivo (não há o que exportar além do nome/modo).
 */

/** Id do perfil embutido ("Padrão"). */
const val DEFAULT_PROFILE_ID = "default"

/** Um elemento do overlay: botão, analógico ou D-pad. */
enum class ControlElementType(val id: String) {
    BUTTON("button"),
    STICK("stick"),
    DPAD("dpad");

    companion object {
        fun fromId(id: String?): ControlElementType =
            entries.firstOrNull { it.id == id } ?: BUTTON
    }
}

/** Forma de desenho do elemento no canvas (a frente 3 renderiza). */
enum class ControlElementShape(val id: String) {
    CIRCLE("circle"),
    RECT("rect");

    companion object {
        fun fromId(id: String?): ControlElementShape =
            entries.firstOrNull { it.id == id } ?: CIRCLE
    }
}

/** Para onde vai o disparo de um elemento. */
enum class BindingTarget(val id: String) {
    /** Tecla DirectInput (DIK, ver [Dik]). */
    KEY("key"),

    /** Botão do gamepad ([EmuInput][com.mdgemu.EmuInput]). */
    GAMEPAD_BUTTON("pad_button"),

    /** Eixo do gamepad (analógico). */
    GAMEPAD_AXIS("pad_axis");

    companion object {
        fun fromId(id: String?): BindingTarget =
            entries.firstOrNull { it.id == id } ?: KEY
    }
}

/**
 * Uma ligação de um elemento: o que ele dispara. `code` é o DIK (alvo
 * [BindingTarget.KEY]) ou o código do botão/eixo do gamepad; `label` é o
 * rótulo curto mostrado no elemento.
 */
data class ControlBinding(
    val target: BindingTarget,
    val code: Int,
    val label: String,
)

/**
 * Um elemento posicionável de um perfil. `x`/`y` são o centro em fração
 * da tela (0..1), como os botões de [ControlButton]; `scale` multiplica o
 * tamanho base; `opacity` é 0..1; `toggle` = o botão trava ligado ao
 * tocar (em vez de segurar); `visible` = o elemento aparece no overlay.
 */
data class ControlElement(
    val id: String,
    val type: ControlElementType,
    val shape: ControlElementShape = ControlElementShape.CIRCLE,
    val x: Float = 0.5f,
    val y: Float = 0.5f,
    val scale: Float = 1f,
    val opacity: Float = 1f,
    val bindings: List<ControlBinding> = emptyList(),
    val label: String = "",
    val toggle: Boolean = false,
    val visible: Boolean = true,
)

/** Um perfil de controles nomeado: modo + elementos + velocidade do cursor. */
data class ControlProfile(
    val id: String,
    val name: String,
    val mode: ControlMode,
    val elements: List<ControlElement>,
    val cursorSpeed: Float = 1f,
)

/** Perfil embutido de um modo: o overlay como hoje, sem elementos próprios. */
fun defaultControlProfile(mode: ControlMode): ControlProfile =
    ControlProfile(
        id = DEFAULT_PROFILE_ID,
        name = "Padrão",
        mode = mode,
        elements = emptyList(),
    )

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
 * Apaga [profileId]. O padrão ([DEFAULT_PROFILE_ID]) nunca é apagado e
 * um id desconhecido não muda nada. Quem chamava o perfil apagado como
 * ativo volta ao padrão — ver [dropActiveProfileReferences].
 */
fun deleteProfileIn(
    profiles: List<ControlProfile>,
    profileId: String,
): List<ControlProfile> {
    if (profileId == DEFAULT_PROFILE_ID) return profiles
    return profiles.filterNot { it.id == profileId }
}

/**
 * Importa [imported] para dentro de [profiles]: id novo quando o id já
 * existe (o arquivo pode vir de outro aparelho) e nome desambiguado.
 * O padrão importado vira um perfil normal com id novo — o embutido não
 * é sobrescrito.
 */
fun importProfileInto(
    profiles: List<ControlProfile>,
    imported: ControlProfile,
): List<ControlProfile> {
    val takenIds = profiles.map { it.id }.toSet()
    val clean = imported.copy(
        id = if (imported.id == DEFAULT_PROFILE_ID || imported.id in takenIds) {
            newProfileId()
        } else {
            imported.id
        },
        name = uniqueProfileName(profiles, imported.name),
    )
    return profiles + clean
}

/**
 * Remove as referências ao perfil [profileId] dos mapas de ativo
 * (global por modo e por jogo): quem apontava para ele volta a não ter
 * escolha explícita, ou seja, ao padrão. Usado junto com
 * [deleteProfileIn].
 */
fun dropActiveProfileReferences(
    activeByMode: Map<String, String>,
    activeByGame: Map<String, String>,
    profileId: String,
): Pair<Map<String, String>, Map<String, String>> =
    activeByMode.filterValues { it != profileId } to
        activeByGame.filterValues { it != profileId }

/**
 * Resolve o perfil ativo para um jogo: 1º o ativo por jogo ([gameKey]),
 * 2º o ativo global do modo ([mode]), 3º o padrão do modo, 4º o primeiro
 * perfil da lista. Ids que não existem mais (perfil apagado) são
 * ignorados e caem para o próximo nível — nunca devolve `null` quando há
 * pelo menos um perfil.
 */
fun resolveActiveProfile(
    profiles: List<ControlProfile>,
    activeByMode: Map<String, String>,
    activeByGame: Map<String, String>,
    gameKey: String?,
    mode: ControlMode,
): ControlProfile? {
    if (profiles.isEmpty()) return null
    val byId = profiles.associateBy { it.id }
    val perGame = gameKey?.let { activeByGame[it] }?.let(byId::get)
    if (perGame != null) return perGame
    val global = activeByMode[mode.id]?.let(byId::get)
    if (global != null) return global
    profiles.firstOrNull { it.id == DEFAULT_PROFILE_ID }?.let { return it }
    return profiles.first()
}

// --- Serialização (org.json, mesmo estilo de InputLayouts.kt) ------------

private fun encodeBinding(binding: ControlBinding): JSONObject = JSONObject().apply {
    put("t", binding.target.id)
    put("c", binding.code)
    put("l", binding.label)
}

private fun decodeBinding(raw: JSONObject?): ControlBinding? {
    if (raw == null) return null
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
    put("ty", element.type.id)
    put("sh", element.shape.id)
    put("x", element.x.toDouble())
    put("y", element.y.toDouble())
    put("s", element.scale.toDouble())
    put("o", element.opacity.toDouble())
    put("b", JSONArray().apply {
        element.bindings.forEach { put(encodeBinding(it)) }
    })
    put("l", element.label)
    put("tg", element.toggle)
    put("v", element.visible)
}

private fun decodeElement(raw: JSONObject?): ControlElement? {
    if (raw == null) return null
    return runCatching {
        ControlElement(
            id = raw.optString("id").takeIf { it.isNotBlank() } ?: return null,
            type = ControlElementType.fromId(raw.optString("ty")),
            shape = ControlElementShape.fromId(raw.optString("sh")),
            x = raw.optDouble("x", 0.5).toFloat().coerceIn(0f, 1f),
            y = raw.optDouble("y", 0.5).toFloat().coerceIn(0f, 1f),
            scale = raw.optDouble("s", 1.0).toFloat().coerceIn(0.25f, 4f),
            opacity = raw.optDouble("o", 1.0).toFloat().coerceIn(0f, 1f),
            bindings = buildList {
                val array = raw.optJSONArray("b") ?: return@buildList
                for (i in 0 until array.length()) {
                    decodeBinding(array.optJSONObject(i))?.let(::add)
                }
            },
            label = raw.optString("l"),
            toggle = raw.optBoolean("tg", false),
            visible = raw.optBoolean("v", true),
        )
    }.getOrNull()
}

/** Um perfil como JSON (o formato do arquivo de importar/exportar). */
fun encodeControlProfile(profile: ControlProfile): String = JSONObject().apply {
    put("id", profile.id)
    put("name", profile.name)
    put("mode", profile.mode.id)
    put("cursorSpeed", profile.cursorSpeed.toDouble())
    put("elements", JSONArray().apply {
        profile.elements.forEach { put(encodeElement(it)) }
    })
}.toString()

/** Decodifica um perfil do JSON de [encodeControlProfile]; `null` se inválido. */
fun decodeControlProfile(raw: String?): ControlProfile? {
    if (raw.isNullOrBlank()) return null
    return runCatching {
        val root = JSONObject(raw)
        val id = root.optString("id").takeIf { it.isNotBlank() } ?: return null
        val name = root.optString("name").takeIf { it.isNotBlank() } ?: return null
        val elements = buildList {
            val array = root.optJSONArray("elements") ?: return@buildList
            for (i in 0 until array.length()) {
                decodeElement(array.optJSONObject(i))?.let(::add)
            }
        }
        ControlProfile(
            id = id,
            name = name,
            mode = ControlMode.fromId(root.optString("mode")),
            elements = elements,
            cursorSpeed = root.optDouble("cursorSpeed", 1.0)
                .toFloat().coerceIn(0.25f, 4f),
        )
    }.getOrNull()
}

/** A lista de perfis como JSON (o formato guardado no DataStore). */
fun encodeControlProfiles(profiles: List<ControlProfile>): String =
    JSONArray().apply {
        profiles.forEach { put(JSONObject(encodeControlProfile(it))) }
    }.toString()

/** Decodifica a lista guardada; vazia/inválida = lista vazia (o padrão entra depois). */
fun decodeControlProfiles(raw: String?): List<ControlProfile> {
    if (raw.isNullOrBlank()) return emptyList()
    return runCatching {
        val array = JSONArray(raw)
        buildList {
            for (i in 0 until array.length()) {
                decodeControlProfile(array.optJSONObject(i)?.toString())?.let(::add)
            }
        }
    }.getOrDefault(emptyList())
}
