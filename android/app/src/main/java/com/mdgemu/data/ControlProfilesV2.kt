package com.mdgemu.data

import org.json.JSONArray
import org.json.JSONObject

/**
 * Rodada v2 do editor de controles (missão "nível Winlator"):
 * migração v1→v2, sanitização de importação (E-08/D6), modelos prontos
 * (E-07) e detecção de perfil misto (E-21). Tudo puro (sem Android),
 * testável em JVM.
 */

/**
 * Migra um perfil v1 (ou v0) para o schema v2 SEM perda: ids, nome,
 * modo, elementos, bindings e coordenadas são preservados; campos novos
 * recebem defaults ([ElementOptions] por tipo). Idempotente.
 */
fun migrateProfileV1toV2(profile: ControlProfile): ControlProfile {
    if (profile.version >= 2) return profile
    return profile.copy(
        version = 2,
        elements = profile.elements.map { el ->
            el.copy(
                options = when (el.type) {
                    ControlElementType.STICK -> el.options.copy(deadzone = el.options.deadzone)
                    ControlElementType.TRACKPAD -> el.options.copy(
                        sensitivity = el.options.sensitivity,
                        tapClick = el.options.tapClick,
                    )
                    else -> el.options
                },
            )
        },
    )
}

/** Migra uma lista (mantém a ordem) — usada ao carregar do storage. */
fun migrateProfilesV1toV2(profiles: List<ControlProfile>): List<ControlProfile> =
    profiles.map(::migrateProfileV1toV2)

/** Limite de tamanho do JSON de importação (D6: 256 KiB). */
const val IMPORT_MAX_BYTES = 256 * 1024

/** Limites estruturais de um perfil importado. */
const val IMPORT_MAX_ELEMENTS = 100
const val IMPORT_MAX_BINDINGS = 8

/**
 * Valida e normaliza um perfil importado (export SAF ou arquivo): rejeita
 * JSON inválido/tamanho além do limite; tipos/enum desconhecidos degradam
 * (feito no [decodeControlProfile]); posições/escala clampadas (idem);
 * bindings cortados ao máximo; v1 é migrado para v2. Nunca lança.
 */
fun sanitizeImportedProfile(raw: String?): ControlProfile? {
    if (raw == null) return null
    if (raw.toByteArray(Charsets.UTF_8).size > IMPORT_MAX_BYTES) return null
    val profile = decodeControlProfile(raw) ?: return null
    val migrated = migrateProfileV1toV2(profile)
    val elements = migrated.elements
        .take(IMPORT_MAX_ELEMENTS)
        .map { it.copy(bindings = it.bindings.take(IMPORT_MAX_BINDINGS)) }
    return migrated.copy(elements = elements)
}

/** Exporta um perfil para o SAF com o schema versionado (E-07). */
fun exportProfileJson(profile: ControlProfile): String = encodeControlProfile(migrateProfileV1toV2(profile))

/**
 * Perfil misto (E-21): tem elementos ligados a Gamepad E elementos ligados
 * a Teclado/Mouse com binding visível. O modo do perfil continua ditando a
 * ponte automática; misto é SINALIZADO na UI e os alvos explícitos são
 * respeitados (A7: gamepad nunca gera tecla).
 */
fun ControlProfile.isMixedTargets(): Boolean {
    val hasPad = elements.any { el -> el.visible && el.bindings.any { it.target == BindingTarget.GAMEPAD } }
    val hasKbMouse = elements.any { el ->
        el.visible && el.bindings.any { it.target == BindingTarget.KEYBOARD || it.target == BindingTarget.MOUSE }
    }
    return hasPad && hasKbMouse
}

/** Ids fixos dos modelos prontos (nomes localizados na UI). */
object ProfileTemplateIds {
    const val XBOX = "tpl-xbox"
    const val FPS = "tpl-fps"
    const val RTS = "tpl-rts"
    const val PLATFORMER = "tpl-2d"
    const val DPAD_ONLY = "tpl-dpad"
    val ALL = listOf(XBOX, FPS, RTS, PLATFORMER, DPAD_ONLY)
}

private fun binding(target: BindingTarget, code: Int, label: String) =
    ControlBinding(target = target, code = code, label = label)

private fun element(
    id: String,
    type: ControlElementType,
    x: Float,
    y: Float,
    label: String,
    bindings: List<ControlBinding>,
    shape: ControlElementShape = ControlElementShape.CIRCLE,
    scale: Float = 1f,
    opacity: Float = 0.85f,
    options: ElementOptions = ElementOptions(),
): ControlElement = ControlElement(
    id = id, type = type, shape = shape, x = x, y = y,
    scale = scale, opacity = opacity, bindings = bindings, label = label,
    options = options,
)

/**
 * Um dos 5 modelos prontos (E-07). [name] chega localizado da UI.
 * Coordenadas na tela de referência 800×360dp (fração 0..1) — sobrevivem
 * a resolução/aspecto diferentes (D1).
 */
fun templateProfile(templateId: String, name: String): ControlProfile? {
    val pad = BindingTarget.GAMEPAD
    val kb = BindingTarget.KEYBOARD
    val mouse = BindingTarget.MOUSE
    val base = when (templateId) {
        ProfileTemplateIds.XBOX -> ControlProfile(
            id = ProfileTemplateIds.XBOX, name = name, mode = ControlMode.GAMEPAD,
            version = 2,
            elements = listOf(
                element("xb-a", ControlElementType.BUTTON, 0.78f, 0.78f, "A", listOf(binding(pad, 5, "A"))),
                element("xb-b", ControlElementType.BUTTON, 0.88f, 0.65f, "B", listOf(binding(pad, 6, "B"))),
                element("xb-x", ControlElementType.BUTTON, 0.68f, 0.65f, "X", listOf(binding(pad, 7, "X"))),
                element("xb-y", ControlElementType.BUTTON, 0.78f, 0.52f, "Y", listOf(binding(pad, 8, "Y"))),
                element("xb-lb", ControlElementType.BUTTON, 0.28f, 0.10f, "LB", listOf(binding(pad, 11, "LB"))),
                element("xb-rb", ControlElementType.BUTTON, 0.72f, 0.10f, "RB", listOf(binding(pad, 12, "RB"))),
                element("xb-lt", ControlElementType.TRIGGER, 0.18f, 0.10f, "LT", listOf(binding(pad, 15, "LT"))),
                element("xb-rt", ControlElementType.TRIGGER, 0.82f, 0.10f, "RT", listOf(binding(pad, 16, "RT"))),
                element("xb-start", ControlElementType.BUTTON, 0.55f, 0.30f, "▶", listOf(binding(pad, 9, "START"))),
                element("xb-back", ControlElementType.BUTTON, 0.45f, 0.30f, "◀", listOf(binding(pad, 10, "BACK"))),
                element("xb-ls", ControlElementType.STICK, 0.15f, 0.70f, "L", emptyList(), scale = 2.16f, options = ElementOptions(deadzone = 0.15f)),
                element("xb-rs", ControlElementType.STICK, 0.62f, 0.82f, "R", emptyList(), scale = 2.16f, options = ElementOptions(axis = 1)),
                element("xb-dp", ControlElementType.D_PAD, 0.35f, 0.75f, "", emptyList(), scale = 3f, options = ElementOptions(dpad8 = true)),
            ),
        )
        ProfileTemplateIds.FPS -> ControlProfile(
            id = ProfileTemplateIds.FPS, name = name, mode = ControlMode.KEYBOARD, version = 2,
            elements = listOf(
                element("fps-w", ControlElementType.BUTTON, 0.14f, 0.68f, "W", listOf(binding(kb, 0x11, "W")), shape = ControlElementShape.SQUARE),
                element("fps-a", ControlElementType.BUTTON, 0.06f, 0.80f, "A", listOf(binding(kb, 0x1E, "A")), shape = ControlElementShape.SQUARE),
                element("fps-s", ControlElementType.BUTTON, 0.14f, 0.80f, "S", listOf(binding(kb, 0x1F, "S")), shape = ControlElementShape.SQUARE),
                element("fps-d", ControlElementType.BUTTON, 0.22f, 0.80f, "D", listOf(binding(kb, 0x20, "D")), shape = ControlElementShape.SQUARE),
                element("fps-lmb", ControlElementType.BUTTON, 0.80f, 0.72f, "FOGO", listOf(binding(mouse, 0, "LMB"))),
                element("fps-rmb", ControlElementType.BUTTON, 0.92f, 0.72f, "MIRA", listOf(binding(mouse, 1, "RMB"))),
                element("fps-r", ControlElementType.BUTTON, 0.90f, 0.55f, "R", listOf(binding(kb, 0x13, "R")), shape = ControlElementShape.SQUARE),
                element("fps-sp", ControlElementType.BUTTON, 0.30f, 0.90f, "SHIFT", listOf(binding(kb, 0x2A, "LSHIFT")), shape = ControlElementShape.RECT),
                element("fps-c", ControlElementType.BUTTON, 0.40f, 0.90f, "CTRL", listOf(binding(kb, 0x1D, "LCTRL")), shape = ControlElementShape.RECT),
                element("fps-sp1", ControlElementType.BUTTON, 0.72f, 0.88f, "ESPAÇO", listOf(binding(kb, 0x39, "SPACE")), shape = ControlElementShape.RECT),
                element("fps-look", ControlElementType.TRACKPAD, 0.58f, 0.55f, "OLHAR", emptyList(), scale = 4f),
                element("fps-1", ControlElementType.BUTTON, 0.50f, 0.72f, "1", listOf(binding(kb, 0x02, "1"))),
                element("fps-2", ControlElementType.BUTTON, 0.58f, 0.72f, "2", listOf(binding(kb, 0x03, "2"))),
            ),
        )
        ProfileTemplateIds.RTS -> ControlProfile(
            id = ProfileTemplateIds.RTS, name = name, mode = ControlMode.KEYBOARD, version = 2,
            elements = listOf(
                element("rts-look", ControlElementType.TRACKPAD, 0.30f, 0.55f, "CÂMERA", emptyList(), scale = 4f),
                element("rts-lmb", ControlElementType.BUTTON, 0.75f, 0.80f, "SELEC", listOf(binding(mouse, 0, "LMB"))),
                element("rts-rmb", ControlElementType.BUTTON, 0.90f, 0.80f, "MOVER", listOf(binding(mouse, 1, "RMB"))),
                element("rts-1", ControlElementType.BUTTON, 0.62f, 0.62f, "1", listOf(binding(kb, 0x02, "1"))),
                element("rts-2", ControlElementType.BUTTON, 0.70f, 0.62f, "2", listOf(binding(kb, 0x03, "2"))),
                element("rts-3", ControlElementType.BUTTON, 0.78f, 0.62f, "3", listOf(binding(kb, 0x04, "3"))),
                element("rts-4", ControlElementType.BUTTON, 0.86f, 0.62f, "4", listOf(binding(kb, 0x05, "4"))),
                element("rts-space", ControlElementType.BUTTON, 0.72f, 0.94f, "CENTRALIZA", listOf(binding(kb, 0x39, "SPACE")), shape = ControlElementShape.RECT),
            ),
        )
        ProfileTemplateIds.PLATFORMER -> ControlProfile(
            id = ProfileTemplateIds.PLATFORMER, name = name, mode = ControlMode.KEYBOARD, version = 2,
            elements = listOf(
                element("pf-left", ControlElementType.BUTTON, 0.10f, 0.78f, "←", listOf(binding(kb, 0xCB, "LEFT")), shape = ControlElementShape.SQUARE),
                element("pf-right", ControlElementType.BUTTON, 0.24f, 0.78f, "→", listOf(binding(kb, 0xCD, "RIGHT")), shape = ControlElementShape.SQUARE),
                element("pf-down", ControlElementType.BUTTON, 0.17f, 0.90f, "↓", listOf(binding(kb, 0xD0, "DOWN")), shape = ControlElementShape.SQUARE),
                element("pf-jump", ControlElementType.BUTTON, 0.85f, 0.72f, "PULO", listOf(binding(kb, 0x39, "SPACE")), scale = 1.4f),
                element("pf-act", ControlElementType.BUTTON, 0.72f, 0.86f, "AÇÃO", listOf(binding(kb, 0x2C, "Z"))),
                element("pf-run", ControlElementType.BUTTON, 0.60f, 0.90f, "CORRER", listOf(binding(kb, 0x2A, "LSHIFT")), shape = ControlElementShape.RECT),
            ),
        )
        ProfileTemplateIds.DPAD_ONLY -> ControlProfile(
            id = ProfileTemplateIds.DPAD_ONLY, name = name, mode = ControlMode.KEYBOARD, version = 2,
            elements = listOf(
                element("dp-dp", ControlElementType.D_PAD, 0.15f, 0.75f, "", listOf(
                    binding(kb, 0xC8, "UP"), binding(kb, 0xD0, "DOWN"),
                    binding(kb, 0xCB, "LEFT"), binding(kb, 0xCD, "RIGHT"),
                ), scale = 3f, options = ElementOptions(dpad8 = true)),
                element("dp-a", ControlElementType.BUTTON, 0.82f, 0.78f, "A", listOf(binding(kb, 0x1C, "ENTER")), scale = 1.3f),
                element("dp-b", ControlElementType.BUTTON, 0.92f, 0.66f, "B", listOf(binding(kb, 0x0E, "BKSP"))),
            ),
        )
        else -> return null
    }
    return base
}
