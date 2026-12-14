package com.mdgemu.data

import org.json.JSONArray
import org.json.JSONObject

/**
 * Serialização de [AppSettings] para a ponte Pigeon (contrato único Dart⇄Kotlin).
 *
 * O DataStore continua sendo a fonte única — o Dart só decodifica o JSON e
 * escreve de volta por setters granulares (ver `MdgHostApi`). Formato:
 * tipos escalares por chave; listas/sets como arrays; mapas como objetos;
 * layouts e perfis reaproveitam o JSON de `InputLayouts`/`ControlProfiles`.
 */
fun AppSettings.toSettingsJson(): String {
    val root = JSONObject()
    root.put("onboardingDone", onboardingDone)
    root.put("themeMode", themeMode.id)
    root.put("languageTag", languageTag ?: JSONObject.NULL)
    root.put("cpuMode", cpuMode.id)
    root.put("fpsLimit", fpsLimit)
    root.put("resolution", resolution.id)
    root.put("showFps", showFps)
    root.put("touchControls", touchControlsEnabled)
    root.put("touchOpacity", touchOpacity.toDouble())
    root.put("touchScale", touchScale.toDouble())
    root.put("leftHanded", leftHanded)
    root.put("haptics", haptics)
    root.put("analogSticks", analogSticksEnabled)
    root.put("gamepadEnabled", gamepadEnabled)
    root.put("gameFolderUri", gameFolderUri ?: JSONObject.NULL)
    root.put("lastExe", lastExe ?: JSONObject.NULL)
    root.put("customDriverPath", customDriverPath ?: JSONObject.NULL)
    root.put("customDriverName", customDriverName ?: JSONObject.NULL)
    root.put("favorites", JSONArray(favorites.sorted()))
    root.put("recentGames", JSONArray(recentGames))
    root.put("recentFolders", JSONArray(recentFolders))
    root.put("controlMode", controlMode.id)
    root.put("touchMouseMode", touchMouseMode.id)
    root.put("touchMouseSensitivity", touchMouseSensitivity.toDouble())
    root.put("touchMouseAcceleration", touchMouseAcceleration.toDouble())
    root.put("touchMouseButtons", touchMouseButtons)
    root.put("leftStickKeys", leftStickKeys.id)
    root.put("keyboardLayout", keyboardLayout?.let(::encodeKeyboardLayout) ?: JSONObject.NULL)
    root.put("gamepadLayout", gamepadLayout?.let(::encodeGamepadLayout) ?: JSONObject.NULL)
    root.put(
        "profiles",
        JSONArray().apply {
            controlProfiles.forEach { profile ->
                put(
                    JSONObject().apply {
                        put("id", profile.id)
                        put("name", profile.name)
                        put("mode", profile.mode.id)
                        put("cursorSpeed", profile.cursorSpeed.toDouble())
                        put("elements", profile.elementsJsonArray())
                    },
                )
            }
        },
    )
    root.put(
        "activeByMode",
        JSONObject().apply {
            activeControlProfileByMode.forEach { (mode, id) -> put(mode.id, id) }
        },
    )
    root.put(
        "activeByGame",
        JSONObject().apply {
            controlProfileByGame.forEach { (game, id) -> put(game, id) }
        },
    )
    root.put(
        "physicalMapping",
        JSONObject().apply {
            put(
                "buttons",
                JSONObject().apply {
                    PhysicalGamepadMapping.MAPPABLE_BUTTONS.forEach { control ->
                        put(control.toString(), physicalGamepadMapping.keyCodeFor(control) ?: -1)
                    }
                },
            )
            put(
                "sticks",
                JSONObject().apply {
                    PhysicalGamepadMapping.MAPPABLE_STICK_AXES.forEach { (stick, axisIndex) ->
                        val axis = physicalGamepadMapping.stickAxes(stick)
                        put(
                            "$stick:$axisIndex",
                            when (axisIndex) {
                                0 -> axis.first
                                else -> axis.second
                            },
                        )
                    }
                },
            )
        },
    )
    root.put("activeGamepadId", physicalGamepadActiveId)
    root.put(
        "gameOverrides",
        JSONObject().apply {
            gameOverrides.forEach { (game, override) ->
                put(game, override.toPublicJson())
            }
        },
    )
    root.put(
        "exeOverrides",
        JSONObject().apply {
            exeOverrides.forEach { (game, exe) -> put(game, exe) }
        },
    )
    return root.toString()
}

private fun ControlProfile.elementsJsonArray(): JSONArray = JSONArray().apply {
    elements.forEach { element ->
        put(
            JSONObject().apply {
                put("id", element.id)
                put("type", element.type.id)
                put("shape", element.shape.id)
                put("x", element.x.toDouble())
                put("y", element.y.toDouble())
                put("scale", element.scale.toDouble())
                put("opacity", element.opacity.toDouble())
                put("label", element.label)
                put("toggle", element.toggle)
                put("visible", element.visible)
                put(
                    "bindings",
                    JSONArray().apply {
                        element.bindings.forEach { binding ->
                            put(
                                JSONObject().apply {
                                    put("target", binding.target.id)
                                    put("code", binding.code)
                                    put("label", binding.label)
                                },
                            )
                        }
                    },
                )
            },
        )
    }
}

private fun GameOverrides.toPublicJson(): JSONObject = JSONObject().apply {
    put("cpuMode", cpuMode?.id ?: JSONObject.NULL)
    put("fpsLimit", fpsLimit ?: JSONObject.NULL)
    put("resolution", resolution?.id ?: JSONObject.NULL)
    put("touchScale", touchScale?.toDouble() ?: JSONObject.NULL)
    put("cmdlineArgs", cmdlineArgs ?: JSONObject.NULL)
    put("controlMode", controlMode?.id ?: JSONObject.NULL)
    put("leftStickKeys", leftStickKeys?.id ?: JSONObject.NULL)
    put("keyboardLayout", keyboardLayout?.let(::encodeKeyboardLayout) ?: JSONObject.NULL)
    put("gamepadLayout", gamepadLayout?.let(::encodeGamepadLayout) ?: JSONObject.NULL)
}

/** Decodifica o JSON de override por jogo enviado pelo editor Dart. */
fun gameOverridesFromJson(json: String?): GameOverrides {
    if (json.isNullOrBlank()) return GameOverrides()
    return runCatching {
        val root = JSONObject(json)
        fun String?.toIdOrNull(): String? = this?.takeIf { s -> s.isNotBlank() }
        GameOverrides(
            cpuMode = root.optString("cpuMode").toIdOrNull()?.let(CpuMode::fromId),
            fpsLimit = if (root.isNull("fpsLimit")) null else root.optInt("fpsLimit").coerceIn(0, 240),
            resolution = root.optString("resolution").toIdOrNull()?.let(Resolution::fromId),
            touchScale = if (root.isNull("touchScale")) null else root.optDouble("touchScale").toFloat().coerceIn(0.75f, 1.5f),
            cmdlineArgs = root.optString("cmdlineArgs").toIdOrNull(),
            controlMode = root.optString("controlMode").toIdOrNull()?.let(ControlMode::fromId),
            leftStickKeys = root.optString("leftStickKeys").toIdOrNull()?.let(StickKeyMap::fromId),
            keyboardLayout = root.optString("keyboardLayout").toIdOrNull()?.let(::decodeKeyboardLayout),
            gamepadLayout = root.optString("gamepadLayout").toIdOrNull()?.let(::decodeGamepadLayout),
        )
    }.getOrDefault(GameOverrides())
}
