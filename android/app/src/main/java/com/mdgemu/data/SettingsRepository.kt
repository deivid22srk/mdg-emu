package com.mdgemu.data

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.MutablePreferences
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.emptyPreferences
import androidx.datastore.preferences.core.floatPreferencesKey
import androidx.datastore.preferences.core.intPreferencesKey
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.core.stringSetPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

private val Context.settingsDataStore: DataStore<Preferences> by preferencesDataStore(
    name = "mdg_settings",
)

/**
 * Fonte única das preferências. A UI só fala com este repositório; o
 * ViewModel combina com o estado da biblioteca/sessão.
 *
 * A migração lê o SharedPreferences antigo (`mdg_emu_prefs`) uma vez, para não
 * perder a pasta/último jogo de quem já usava o app.
 */
class SettingsRepository(private val context: Context) {

    val settings: Flow<AppSettings> = context.settingsDataStore.data
        .catch { error ->
            if (error is IOException) emit(emptyPreferences()) else throw error
        }
        .map(::toSettings)

    suspend fun migrateLegacyIfNeeded() = withContext(Dispatchers.IO) {
        val snapshot = context.settingsDataStore.data.first()
        if (snapshot[KEY_MIGRATED] == true) return@withContext

        val legacy = context.getSharedPreferences(LEGACY_PREFS, Context.MODE_PRIVATE)
        val legacyFolder = legacy.getString(LEGACY_FOLDER, null)
        val legacyLastExe = legacy.getString(LEGACY_LAST_EXE, null)
        val legacyFps = legacy.getInt(LEGACY_FPS, -1)
        val legacyResolution = legacy.getString(LEGACY_RESOLUTION, null)

        context.settingsDataStore.edit { prefs ->
            if (prefs[KEY_GAME_FOLDER] == null && !legacyFolder.isNullOrBlank()) {
                prefs[KEY_GAME_FOLDER] = legacyFolder
                prefs[KEY_ONBOARDING_DONE] = true
                prefs[KEY_RECENT_FOLDERS] = encodeList(listOf(legacyFolder))
            }
            if (prefs[KEY_LAST_EXE] == null && !legacyLastExe.isNullOrBlank()) {
                prefs[KEY_LAST_EXE] = legacyLastExe
            }
            if (prefs[KEY_FPS] == null && legacyFps > 0) prefs[KEY_FPS] = legacyFps
            if (prefs[KEY_RESOLUTION] == null && !legacyResolution.isNullOrBlank()) {
                prefs[KEY_RESOLUTION] = legacyResolution
            }
            prefs[KEY_MIGRATED] = true
        }
    }

    suspend fun setOnboardingDone(done: Boolean) = edit { it[KEY_ONBOARDING_DONE] = done }

    suspend fun setThemeMode(mode: ThemeMode) = edit { it[KEY_THEME] = mode.id }

    suspend fun setDynamicColor(enabled: Boolean) = edit { it[KEY_DYNAMIC] = enabled }

    suspend fun setLanguageTag(tag: String?) = edit {
        val clean = tag?.trim().orEmpty()
        if (clean.isEmpty()) it.remove(KEY_LANGUAGE) else it[KEY_LANGUAGE] = clean
    }

    suspend fun setCpuMode(mode: CpuMode) = edit { it[KEY_CPU] = mode.id }

    suspend fun setFpsLimit(fps: Int) = edit { it[KEY_FPS] = fps.coerceIn(0, 240) }

    suspend fun setResolution(resolution: Resolution) = edit { it[KEY_RESOLUTION] = resolution.id }

    suspend fun setShowFps(enabled: Boolean) = edit { it[KEY_SHOW_FPS] = enabled }

    suspend fun setTouchControlsEnabled(enabled: Boolean) = edit { it[KEY_TOUCH] = enabled }

    suspend fun setTouchOpacity(value: Float) = edit { it[KEY_TOUCH_OPACITY] = value.coerceIn(0.15f, 1f) }

    suspend fun setTouchScale(value: Float) = edit { it[KEY_TOUCH_SCALE] = value.coerceIn(0.75f, 1.5f) }

    suspend fun setLeftHanded(enabled: Boolean) = edit { it[KEY_LEFT_HANDED] = enabled }

    suspend fun setHaptics(enabled: Boolean) = edit { it[KEY_HAPTICS] = enabled }

    suspend fun setAnalogSticksEnabled(enabled: Boolean) = edit { it[KEY_ANALOG_STICKS] = enabled }

    suspend fun setControlMode(mode: ControlMode) = edit { it[KEY_CONTROL_MODE] = mode.id }

    suspend fun setLeftStickKeys(map: StickKeyMap) = edit { it[KEY_LEFT_STICK_KEYS] = map.id }

    /** `null` = voltar ao layout padrão do teclado ([defaultKeyboardLayout]). */
    suspend fun setKeyboardLayout(layout: KeyboardLayout?) = edit { prefs ->
        if (layout == null) prefs.remove(KEY_KEYBOARD_LAYOUT)
        else prefs[KEY_KEYBOARD_LAYOUT] = encodeKeyboardLayout(layout)
    }

    /** `null` = voltar ao overlay do gamepad como hoje ([GamepadLayout.isDefault]). */
    suspend fun setGamepadLayout(layout: GamepadLayout?) = edit { prefs ->
        if (layout == null) prefs.remove(KEY_GAMEPAD_LAYOUT)
        else prefs[KEY_GAMEPAD_LAYOUT] = encodeGamepadLayout(layout)
    }

    // ---- Perfis de controles (ver data/ControlProfiles.kt) ----

    /** Guarda a lista de perfis (o padrão embutido não é guardado). */
    suspend fun setControlProfiles(profiles: List<ControlProfile>) = edit { prefs ->
        val stored = profiles.filterNot { it.id == DEFAULT_PROFILE_ID }
        if (stored.isEmpty()) prefs.remove(KEY_CONTROL_PROFILES)
        else prefs[KEY_CONTROL_PROFILES] = encodeControlProfiles(stored)
    }

    /** Perfil ativo global de um modo (`null` = voltar ao padrão do modo). */
    suspend fun setGlobalActiveProfile(mode: ControlMode, profileId: String?) = edit { prefs ->
        val all = decodeStringMap(prefs[KEY_ACTIVE_PROFILE_BY_MODE]).toMutableMap()
        if (profileId.isNullOrBlank()) all.remove(mode.id) else all[mode.id] = profileId
        prefs[KEY_ACTIVE_PROFILE_BY_MODE] = encodeStringMap(all)
    }

    /** Perfil ativo de um jogo (`null` = voltar ao ativo global do modo). */
    suspend fun setGameActiveProfile(gameKey: String, profileId: String?) = edit { prefs ->
        val all = decodeStringMap(prefs[KEY_ACTIVE_PROFILE_BY_GAME]).toMutableMap()
        if (profileId.isNullOrBlank()) all.remove(gameKey) else all[gameKey] = profileId
        prefs[KEY_ACTIVE_PROFILE_BY_GAME] = encodeStringMap(all)
    }

    /**
     * Atualiza lista + ativos dos perfis numa só escrita (usado ao apagar
     * um perfil, quando os ativos que apontavam para ele caem juntos).
     */
    suspend fun updateControlProfileState(
        profiles: List<ControlProfile>,
        activeByMode: Map<String, String>,
        activeByGame: Map<String, String>,
    ) = edit { prefs ->
        val stored = profiles.filterNot { it.id == DEFAULT_PROFILE_ID }
        if (stored.isEmpty()) prefs.remove(KEY_CONTROL_PROFILES)
        else prefs[KEY_CONTROL_PROFILES] = encodeControlProfiles(stored)
        prefs[KEY_ACTIVE_PROFILE_BY_MODE] = encodeStringMap(activeByMode)
        prefs[KEY_ACTIVE_PROFILE_BY_GAME] = encodeStringMap(activeByGame)
    }

    suspend fun setFolder(uri: String) = edit { prefs ->
        prefs[KEY_GAME_FOLDER] = uri
        prefs[KEY_ONBOARDING_DONE] = true
        val recents = decodeList(prefs[KEY_RECENT_FOLDERS]).filterNot { it == uri }
        prefs[KEY_RECENT_FOLDERS] = encodeList((listOf(uri) + recents).take(6))
    }

    suspend fun setLastExe(relativeExe: String) = edit { it[KEY_LAST_EXE] = relativeExe }

    suspend fun setCustomDriver(path: String, name: String) = edit { prefs ->
        prefs[KEY_CUSTOM_DRIVER_PATH] = path
        prefs[KEY_CUSTOM_DRIVER_NAME] = name
    }

    suspend fun clearCustomDriver() = edit { prefs ->
        prefs.remove(KEY_CUSTOM_DRIVER_PATH)
        prefs.remove(KEY_CUSTOM_DRIVER_NAME)
    }

    suspend fun addRecentGame(key: String) = edit { prefs ->
        val current = decodeList(prefs[KEY_RECENT_GAMES])
        val next = (listOf(key) + current.filterNot { it == key }).take(12)
        prefs[KEY_RECENT_GAMES] = encodeList(next)
        prefs[KEY_LAST_EXE] = key
    }

    suspend fun toggleFavorite(key: String) = edit { prefs ->
        val current = prefs[KEY_FAVORITES].orEmpty().toMutableSet()
        if (!current.add(key)) current.remove(key)
        prefs[KEY_FAVORITES] = current
    }

    suspend fun setGameOverride(key: String, values: GameOverrides) = edit { prefs ->
        val all = decodeOverrides(prefs[KEY_OVERRIDES]).toMutableMap()
        if (values.isEmpty) all.remove(key) else all[key] = values
        prefs[KEY_OVERRIDES] = encodeOverrides(all)
    }

    suspend fun clearGameOverride(key: String) = edit { prefs ->
        val all = decodeOverrides(prefs[KEY_OVERRIDES]).toMutableMap()
        all.remove(key)
        prefs[KEY_OVERRIDES] = encodeOverrides(all)
    }

    /**
     * Executável escolhido de um jogo (chave = pasta do jogo). `null` =
     * voltar ao padrão do scanner. A UI só oferece os executáveis do jogo;
     * o ViewModel também recusa valores fora da lista.
     */
    suspend fun setExecutableOverride(groupKey: String, relativeExe: String?) = edit { prefs ->
        val all = decodeStringMap(prefs[KEY_EXE_OVERRIDES]).toMutableMap()
        if (relativeExe.isNullOrBlank()) all.remove(groupKey) else all[groupKey] = relativeExe
        prefs[KEY_EXE_OVERRIDES] = encodeStringMap(all)
    }

    suspend fun clearExecutableOverride(groupKey: String) =
        setExecutableOverride(groupKey, null)

    /**
     * Migração única das chaves por jogo (caminho do `.exe` → pasta do
     * jogo). Sem ela, favoritos/recentes/overrides guardados com o caminho
     * antigo virariam órfãos quando a chave passasse a ser a pasta.
     */
    suspend fun migrateGameKeysIfNeeded() = withContext(Dispatchers.IO) {
        val snapshot = context.settingsDataStore.data.first()
        if (snapshot[KEY_GROUP_KEYS_MIGRATED] == true) return@withContext
        val current = toSettings(snapshot)
        val migrated = AppSettings.migrateToGroupKeys(current)
        context.settingsDataStore.edit { prefs ->
            prefs[KEY_FAVORITES] = migrated.favorites
            prefs[KEY_RECENT_GAMES] = encodeList(migrated.recentGames)
            prefs[KEY_OVERRIDES] = encodeOverrides(migrated.gameOverrides)
            prefs[KEY_EXE_OVERRIDES] = encodeStringMap(migrated.exeOverrides)
            prefs[KEY_ACTIVE_PROFILE_BY_GAME] = encodeStringMap(
                buildMap {
                    decodeStringMap(prefs[KEY_ACTIVE_PROFILE_BY_GAME]).forEach { (key, value) ->
                        putIfAbsent(com.mdgemu.GameGrouping.groupKeyOf(key), value)
                    }
                },
            )
            if (migrated.lastExe == null) prefs.remove(KEY_LAST_EXE)
            else prefs[KEY_LAST_EXE] = migrated.lastExe
            prefs[KEY_GROUP_KEYS_MIGRATED] = true
        }
    }

    /** Restaura só as preferências de comportamento; preserva biblioteca/favoritos. */
    suspend fun resetBehaviorToDefaults() = edit { prefs ->
        prefs.remove(KEY_THEME)
        prefs.remove(KEY_DYNAMIC)
        prefs.remove(KEY_LANGUAGE)
        prefs.remove(KEY_CPU)
        prefs.remove(KEY_FPS)
        prefs.remove(KEY_RESOLUTION)
        prefs.remove(KEY_SHOW_FPS)
        prefs.remove(KEY_TOUCH)
        prefs.remove(KEY_TOUCH_OPACITY)
        prefs.remove(KEY_TOUCH_SCALE)
        prefs.remove(KEY_LEFT_HANDED)
        prefs.remove(KEY_HAPTICS)
        prefs.remove(KEY_ANALOG_STICKS)
        prefs.remove(KEY_GAMEPAD)
        prefs.remove(KEY_CONTROL_MODE)
        prefs.remove(KEY_LEFT_STICK_KEYS)
        prefs.remove(KEY_KEYBOARD_LAYOUT)
        prefs.remove(KEY_GAMEPAD_LAYOUT)
        prefs.remove(KEY_OVERRIDES)
        prefs.remove(KEY_EXE_OVERRIDES)
    }

    private suspend fun edit(block: (MutablePreferences) -> Unit) {
        context.settingsDataStore.edit(block)
    }

    private fun toSettings(prefs: Preferences): AppSettings = AppSettings(
        loaded = true,
        onboardingDone = prefs[KEY_ONBOARDING_DONE] ?: false,
        themeMode = ThemeMode.fromId(prefs[KEY_THEME]),
        dynamicColor = prefs[KEY_DYNAMIC] ?: true,
        languageTag = prefs[KEY_LANGUAGE]?.takeIf { it.isNotBlank() },
        cpuMode = CpuMode.fromId(prefs[KEY_CPU]),
        fpsLimit = prefs[KEY_FPS] ?: AppSettings.DEFAULT_FPS,
        resolution = Resolution.fromId(prefs[KEY_RESOLUTION]),
        showFps = prefs[KEY_SHOW_FPS] ?: true,
        touchControlsEnabled = prefs[KEY_TOUCH] ?: true,
        touchOpacity = prefs[KEY_TOUCH_OPACITY] ?: AppSettings.DEFAULT_TOUCH_OPACITY,
        touchScale = prefs[KEY_TOUCH_SCALE] ?: 1f,
        leftHanded = prefs[KEY_LEFT_HANDED] ?: false,
        haptics = prefs[KEY_HAPTICS] ?: true,
        analogSticksEnabled = prefs[KEY_ANALOG_STICKS] ?: true,
        gamepadEnabled = prefs[KEY_GAMEPAD] ?: true,
        controlMode = ControlMode.fromId(prefs[KEY_CONTROL_MODE]),
        leftStickKeys = StickKeyMap.fromId(prefs[KEY_LEFT_STICK_KEYS]),
        keyboardLayout = prefs[KEY_KEYBOARD_LAYOUT]?.let(::decodeKeyboardLayout)
            ?.takeIf { it.buttons != defaultKeyboardLayout() },
        gamepadLayout = prefs[KEY_GAMEPAD_LAYOUT]?.let(::decodeGamepadLayout)
            ?.takeIf { !it.isDefault },
        gameFolderUri = prefs[KEY_GAME_FOLDER],
        lastExe = prefs[KEY_LAST_EXE],
        customDriverPath = prefs[KEY_CUSTOM_DRIVER_PATH],
        customDriverName = prefs[KEY_CUSTOM_DRIVER_NAME],
        favorites = prefs[KEY_FAVORITES].orEmpty(),
        recentGames = decodeList(prefs[KEY_RECENT_GAMES]),
        recentFolders = decodeList(prefs[KEY_RECENT_FOLDERS]),
        gameOverrides = decodeOverrides(prefs[KEY_OVERRIDES]),
        exeOverrides = decodeStringMap(prefs[KEY_EXE_OVERRIDES]),
        controlProfiles = decodeControlProfiles(prefs[KEY_CONTROL_PROFILES])
            .ifEmpty { listOf(defaultControlProfile(ControlMode.fromId(prefs[KEY_CONTROL_MODE]))) },
        activeProfileByMode = decodeStringMap(prefs[KEY_ACTIVE_PROFILE_BY_MODE]),
        activeProfileByGame = decodeStringMap(prefs[KEY_ACTIVE_PROFILE_BY_GAME]),
    )

    companion object {
        private const val LEGACY_PREFS = "mdg_emu_prefs"
        private const val LEGACY_FOLDER = "game_folder_uri"
        private const val LEGACY_LAST_EXE = "last_exe"
        private const val LEGACY_FPS = "fps_limit"
        private const val LEGACY_RESOLUTION = "resolution"

        private val KEY_MIGRATED = booleanPreferencesKey("legacy_migrated")
        private val KEY_ONBOARDING_DONE = booleanPreferencesKey("onboarding_done")
        private val KEY_THEME = stringPreferencesKey("theme_mode")
        private val KEY_DYNAMIC = booleanPreferencesKey("dynamic_color")
        private val KEY_LANGUAGE = stringPreferencesKey("language_tag")
        private val KEY_CPU = stringPreferencesKey("cpu_mode")
        private val KEY_FPS = intPreferencesKey("fps_limit")
        private val KEY_RESOLUTION = stringPreferencesKey("resolution")
        private val KEY_SHOW_FPS = booleanPreferencesKey("show_fps")
        private val KEY_TOUCH = booleanPreferencesKey("touch_controls")
        private val KEY_TOUCH_OPACITY = floatPreferencesKey("touch_opacity")
        private val KEY_TOUCH_SCALE = floatPreferencesKey("touch_scale")
        private val KEY_LEFT_HANDED = booleanPreferencesKey("left_handed")
        private val KEY_HAPTICS = booleanPreferencesKey("haptics")
        private val KEY_ANALOG_STICKS = booleanPreferencesKey("analog_sticks")
        private val KEY_GAMEPAD = booleanPreferencesKey("gamepad_enabled")
        private val KEY_CONTROL_MODE = stringPreferencesKey("control_mode")
        private val KEY_LEFT_STICK_KEYS = stringPreferencesKey("left_stick_keys")
        private val KEY_KEYBOARD_LAYOUT = stringPreferencesKey("keyboard_layout")
        private val KEY_GAMEPAD_LAYOUT = stringPreferencesKey("gamepad_layout")
        private val KEY_GAME_FOLDER = stringPreferencesKey("game_folder_uri")
        private val KEY_LAST_EXE = stringPreferencesKey("last_exe")
        private val KEY_CUSTOM_DRIVER_PATH = stringPreferencesKey("custom_driver_path")
        private val KEY_CUSTOM_DRIVER_NAME = stringPreferencesKey("custom_driver_name")
        private val KEY_FAVORITES = stringSetPreferencesKey("favorites")
        private val KEY_RECENT_GAMES = stringPreferencesKey("recent_games")
        private val KEY_RECENT_FOLDERS = stringPreferencesKey("recent_folders")
        private val KEY_OVERRIDES = stringPreferencesKey("game_overrides")
        private val KEY_EXE_OVERRIDES = stringPreferencesKey("game_executables")
        private val KEY_GROUP_KEYS_MIGRATED = booleanPreferencesKey("group_keys_migrated")
        private val KEY_CONTROL_PROFILES = stringPreferencesKey("control_profiles")
        private val KEY_ACTIVE_PROFILE_BY_MODE = stringPreferencesKey("active_profile_by_mode")
        private val KEY_ACTIVE_PROFILE_BY_GAME = stringPreferencesKey("active_profile_by_game")

        private fun encodeList(values: List<String>): String =
            JSONArray(values).toString()

        /** Mapa string→string como JSON (usado nos executáveis por jogo). */
        private fun encodeStringMap(values: Map<String, String>): String {
            val root = JSONObject()
            values.forEach { (key, value) -> root.put(key, value) }
            return root.toString()
        }

        private fun decodeStringMap(raw: String?): Map<String, String> {
            if (raw.isNullOrBlank()) return emptyMap()
            return runCatching {
                val root = JSONObject(raw)
                buildMap {
                    val keys = root.keys()
                    while (keys.hasNext()) {
                        val key = keys.next()
                        root.optString(key).takeIf { it.isNotBlank() }
                            ?.let { put(key, it) }
                    }
                }
            }.getOrDefault(emptyMap())
        }

        private fun decodeList(raw: String?): List<String> {
            if (raw.isNullOrBlank()) return emptyList()
            return runCatching {
                val array = JSONArray(raw)
                buildList {
                    for (i in 0 until array.length()) {
                        array.optString(i).takeIf { it.isNotBlank() }?.let(::add)
                    }
                }
            }.getOrDefault(emptyList())
        }

        private fun encodeOverrides(values: Map<String, GameOverrides>): String {
            val root = JSONObject()
            values.forEach { (key, value) ->
                val item = JSONObject()
                value.cpuMode?.let { item.put("cpu", it.id) }
                value.fpsLimit?.let { item.put("fps", it) }
                value.resolution?.let { item.put("res", it.id) }
                value.touchScale?.let { item.put("touch", it.toDouble()) }
                value.cmdlineArgs?.let { item.put("args", it) }
                value.controlMode?.let { item.put("mode", it.id) }
                value.leftStickKeys?.let { item.put("stick", it.id) }
                value.keyboardLayout?.let { item.put("kbd", encodeKeyboardLayout(it)) }
                value.gamepadLayout?.let { item.put("pad", encodeGamepadLayout(it)) }
                root.put(key, item)
            }
            return root.toString()
        }

        private fun decodeOverrides(raw: String?): Map<String, GameOverrides> {
            if (raw.isNullOrBlank()) return emptyMap()
            return runCatching {
                val root = JSONObject(raw)
                buildMap {
                    val keys = root.keys()
                    while (keys.hasNext()) {
                        val key = keys.next()
                        val item = root.optJSONObject(key) ?: continue
                        put(
                            key,
                            GameOverrides(
                                cpuMode = item.optString("cpu").takeIf { it.isNotBlank() }
                                    ?.let(CpuMode::fromId),
                                fpsLimit = if (item.has("fps")) item.optInt("fps") else null,
                                resolution = item.optString("res").takeIf { it.isNotBlank() }
                                    ?.let(Resolution::fromId),
                                touchScale = if (item.has("touch")) {
                                    item.optDouble("touch").toFloat()
                                } else {
                                    null
                                },
                                cmdlineArgs = item.optString("args")
                                    .takeIf { it.isNotBlank() },
                                controlMode = item.optString("mode")
                                    .takeIf { it.isNotBlank() }
                                    ?.let(ControlMode::fromId),
                                leftStickKeys = item.optString("stick")
                                    .takeIf { it.isNotBlank() }
                                    ?.let(StickKeyMap::fromId),
                                keyboardLayout = item.optString("kbd")
                                    .takeIf { it.isNotBlank() }
                                    ?.let(::decodeKeyboardLayout)
                                    ?.takeIf { it.buttons != defaultKeyboardLayout() },
                                gamepadLayout = item.optString("pad")
                                    .takeIf { it.isNotBlank() }
                                    ?.let(::decodeGamepadLayout)
                                    ?.takeIf { !it.isDefault },
                            ),
                        )
                    }
                }
            }.getOrDefault(emptyMap())
        }
    }
}
