package com.mdgemu.rnbridge

import android.net.Uri
import com.facebook.react.bridge.Promise
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.bridge.ReactContextBaseJavaModule
import com.facebook.react.bridge.ReactMethod
import com.mdgemu.MainActivity
import com.mdgemu.data.ButtonKind
import com.mdgemu.data.ControlButton
import com.mdgemu.data.ControlMode
import com.mdgemu.data.CpuMode
import com.mdgemu.data.GamepadCluster
import com.mdgemu.data.LibraryState
import com.mdgemu.data.Resolution
import com.mdgemu.data.StickKeyMap
import com.mdgemu.data.ThemeMode
import org.json.JSONObject

/** Cast seguro para o estado Ready da biblioteca (só Ready tem games/installables). */
private fun com.mdgemu.data.LibraryState.asReady(): com.mdgemu.data.LibraryState.Ready? =
    this as? com.mdgemu.data.LibraryState.Ready

/**
 * Módulo nativo do shell React Native: expõe os comandos do [com.mdgemu.AppViewModel]
 * e envia snapshots de estado (evento `mdgState`) e eventos pontuais (`mdgEvent`).
 *
 * É uma fachada tipada sobre a lógica existente — nenhum comportamento foi
 * reimplementado: cada método chama o mesmo código que a UI Compose chamava.
 */
class MdgBridgeModule(private val reactContext: ReactApplicationContext) :
    ReactContextBaseJavaModule(reactContext) {

    override fun getName(): String = "MdgBridge"

    override fun initialize() {
        super.initialize()
        // Registra o emissor de eventos Kotlin → JS (snapshots e pontuais).
        MdgEventSink.register { name, payload ->
            reactContext.emitDeviceEvent(name, payload)
        }
    }

    override fun invalidate() {
        MdgEventSink.unregister { name, payload ->
            reactContext.emitDeviceEvent(name, payload)
        }
        super.invalidate()
    }

    // --- Helpers -------------------------------------------------------------

    private fun activity(): MainActivity? =
        reactApplicationContext.currentActivity as? MainActivity

    private fun viewModel(): com.mdgemu.AppViewModel? = activity()?.viewModelOrNull()

    private fun runOnUiThread(block: () -> Unit) {
        val mainHandler = android.os.Handler(android.os.Looper.getMainLooper())
        mainHandler.post { block() }
    }

    // Métodos exigidos pela interop do NativeEventEmitter (sem-op no nativo).
    @ReactMethod
    fun addListener(eventName: String) {
        // Sem-op: o JS usa NativeEventEmitter; os eventos são emitidos unicast.
    }

    @ReactMethod
    fun removeListeners(count: Int) {
        // Sem-op (ver addListener).
    }

    // --- Estado inicial ------------------------------------------------------

    @ReactMethod
    fun getState(promise: Promise) {
        runOnUiThread {
            val activity = activity()
            val model = viewModel()
            if (activity == null || model == null) {
                promise.reject("NO_ACTIVITY", "MainActivity indisponível")
                return@runOnUiThread
            }
            promise.resolve(
                MdgStateSerializer
                    .buildSnapshot(activity, model, MdgStateHolder.gameHostVisible)
                    .toString(),
            )
        }
    }

    @ReactMethod
    fun getDiagnostics(promise: Promise) {
        runOnUiThread {
            promise.resolve(MdgStateSerializer.diagnosticsJson().toString())
        }
    }

    @ReactMethod
    fun getSaveEntries(promise: Promise) {
        // O app atual ainda não grava save states (SavesScreen é preview).
        promise.resolve(com.facebook.react.bridge.Arguments.createArray())
    }

    // --- Seletores de arquivos (SAF / galeria) -------------------------------

    @ReactMethod
    fun pickFolder(initialUri: String?, promise: Promise) {
        val current = activity()
        if (current == null) {
            promise.reject("NO_ACTIVITY", "MainActivity indisponível")
            return
        }
        val initial = initialUri?.takeIf { it.isNotBlank() }?.let {
            runCatching { Uri.parse(it) }.getOrNull()
        }
        current.launchFolderPicker(initial) { uri ->
            promise.resolve(uri?.toString())
        }
    }

    @ReactMethod
    fun pickCoverImage(promise: Promise) {
        val current = activity()
        if (current == null) {
            promise.reject("NO_ACTIVITY", "MainActivity indisponível")
            return
        }
        current.launchCoverPicker { uri ->
            // Mesma sequência do app atual: a capa vai para o estado de
            // conversão (redimensionamento assíncrono) e o snapshot atualiza.
            if (uri != null) {
                viewModel()?.setConvertCover(uri)
            } else {
                viewModel()?.setConvertCover(null)
            }
            promise.resolve(uri?.toString())
        }
    }

    @ReactMethod
    fun pickDriverZip(promise: Promise) {
        val current = activity()
        if (current == null) {
            promise.reject("NO_ACTIVITY", "MainActivity indisponível")
            return
        }
        current.launchDriverPicker { uri ->
            if (uri != null) {
                viewModel()?.installTurnipDriver(uri)
            }
            promise.resolve(uri?.toString())
        }
    }

    // --- Biblioteca ----------------------------------------------------------

    @ReactMethod
    fun selectGame(gameKey: String, promise: Promise) {
        runOnUiThread {
            val model = viewModel()
            val game = model?.library?.value?.asReady()?.games?.find { it.key == gameKey }
                ?: model?.selectedGame
            if (model != null && game != null) {
                model.selectGame(game)
                promise.resolve(null)
            } else {
                promise.reject("GAME_NOT_FOUND", "Jogo não encontrado: $gameKey")
            }
        }
    }

    @ReactMethod
    fun setGameExecutable(gameKey: String, relativeExe: String, promise: Promise) {
        runOnUiThread {
            val model = viewModel()
            val game = model?.library?.value?.asReady()?.games?.find { it.key == gameKey }
            if (model != null && game != null) {
                model.setGameExecutable(game, relativeExe)
                promise.resolve(null)
            } else {
                promise.reject("GAME_NOT_FOUND", "Jogo não encontrado: $gameKey")
            }
        }
    }

    @ReactMethod
    fun refreshLibrary(promise: Promise) {
        runOnUiThread {
            viewModel()?.refreshLibrary()
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun onFolderChosen(uri: String, promise: Promise) {
        runOnUiThread {
            val model = viewModel()
            if (model != null) {
                model.onFolderChosen(Uri.parse(uri))
                promise.resolve(null)
            } else {
                promise.reject("NO_ACTIVITY", "MainActivity indisponível")
            }
        }
    }

    @ReactMethod
    fun grantAllFilesAccess(promise: Promise) {
        val current = activity()
        if (current != null) {
            com.mdgemu.GameFolder.ensureAllFilesAccess(current)
            promise.resolve(null)
        } else {
            promise.reject("NO_ACTIVITY", "MainActivity indisponível")
        }
    }

    @ReactMethod
    fun hasAllFilesAccess(promise: Promise) {
        val current = activity()
        promise.resolve(current != null && com.mdgemu.GameFolder.hasAllFilesAccess(current))
    }

    /** Nome de exibição nativo de uma pasta (árvore SAF) para a UI. */
    @ReactMethod
    fun folderDisplayName(uri: String, promise: Promise) {
        val current = activity()
        if (current == null) {
            promise.reject("NO_ACTIVITY", "MainActivity indisponível")
            return
        }
        promise.resolve(com.mdgemu.GameFolder.displayName(Uri.parse(uri)))
    }

    // --- Settings ------------------------------------------------------------

    @ReactMethod
    fun setOnboardingDone(done: Boolean, promise: Promise) {
        runOnUiThread {
            viewModel()?.setOnboardingDone(done)
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setThemeMode(mode: String, promise: Promise) {
        runOnUiThread {
            viewModel()?.setThemeMode(ThemeMode.fromId(mode))
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setDynamicColor(enabled: Boolean, promise: Promise) {
        runOnUiThread {
            viewModel()?.setDynamicColor(enabled)
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setLanguageTag(tag: String?, promise: Promise) {
        runOnUiThread {
            viewModel()?.setLanguageTag(tag?.takeIf { it.isNotBlank() })
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setCpuMode(mode: String, promise: Promise) {
        runOnUiThread {
            viewModel()?.setCpuMode(CpuMode.fromId(mode))
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setFpsLimit(fps: Int, promise: Promise) {
        runOnUiThread {
            viewModel()?.setFpsLimit(fps)
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setResolution(resolution: String, promise: Promise) {
        runOnUiThread {
            viewModel()?.setResolution(Resolution.fromId(resolution))
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setShowFps(enabled: Boolean, promise: Promise) {
        runOnUiThread {
            viewModel()?.setShowFps(enabled)
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setTouchControlsEnabled(enabled: Boolean, promise: Promise) {
        runOnUiThread {
            viewModel()?.setTouchControlsEnabled(enabled)
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setTouchOpacity(value: Double, promise: Promise) {
        runOnUiThread {
            viewModel()?.setTouchOpacity(value.toFloat())
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setTouchScale(value: Double, promise: Promise) {
        runOnUiThread {
            viewModel()?.setTouchScale(value.toFloat())
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setLeftHanded(enabled: Boolean, promise: Promise) {
        runOnUiThread {
            viewModel()?.setLeftHanded(enabled)
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setHaptics(enabled: Boolean, promise: Promise) {
        runOnUiThread {
            viewModel()?.setHaptics(enabled)
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setAnalogSticksEnabled(enabled: Boolean, promise: Promise) {
        runOnUiThread {
            viewModel()?.setAnalogSticksEnabled(enabled)
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setControlMode(mode: String, promise: Promise) {
        runOnUiThread {
            viewModel()?.setControlMode(ControlMode.fromId(mode))
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setLeftStickKeys(map: String, promise: Promise) {
        runOnUiThread {
            viewModel()?.setLeftStickKeys(StickKeyMap.fromId(map))
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setKeyboardLayout(json: String?, promise: Promise) {
        runOnUiThread {
            val model = viewModel() ?: return@runOnUiThread
            val layout = json?.takeIf { it.isNotBlank() }?.let { parseKeyboardLayout(it) }
            model.setKeyboardLayout(layout)
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setGamepadLayout(json: String?, promise: Promise) {
        runOnUiThread {
            val model = viewModel() ?: return@runOnUiThread
            val layout = json?.takeIf { it.isNotBlank() }?.let { parseGamepadLayout(it) }
            model.setGamepadLayout(layout)
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun resetBehaviorToDefaults(promise: Promise) {
        runOnUiThread {
            viewModel()?.resetBehaviorToDefaults()
            promise.resolve(null)
        }
    }

    // --- Overrides por jogo --------------------------------------------------

    @ReactMethod
    fun setGameControlMode(gameKey: String, mode: String?, promise: Promise) {
        withGame(gameKey, promise) { model, game ->
            model.setGameControlMode(game, mode?.let { ControlMode.fromId(it) })
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setGameLeftStickKeys(gameKey: String, map: String?, promise: Promise) {
        withGame(gameKey, promise) { model, game ->
            model.setGameLeftStickKeys(game, map?.let { StickKeyMap.fromId(it) })
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setGameKeyboardLayout(gameKey: String, json: String?, promise: Promise) {
        withGame(gameKey, promise) { model, game ->
            val layout = json?.takeIf { it.isNotBlank() }?.let { parseKeyboardLayout(it) }
            model.setGameKeyboardLayout(game, layout)
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setGameGamepadLayout(gameKey: String, json: String?, promise: Promise) {
        withGame(gameKey, promise) { model, game ->
            val layout = json?.takeIf { it.isNotBlank() }?.let { parseGamepadLayout(it) }
            model.setGameGamepadLayout(game, layout)
            promise.resolve(null)
        }
    }

    /**
     * Override completo por jogo (JSON com os campos de GameOverrides).
     * Campos ausentes ficam null (herdam o global).
     */
    @ReactMethod
    fun setGameOverride(gameKey: String, jsonValues: String, promise: Promise) {
        withGame(gameKey, promise) { model, game ->
            runCatching {
                val json = JSONObject(jsonValues)
                val overrides = com.mdgemu.data.GameOverrides(
                    cpuMode = json.optString("cpuMode", "").takeIf { it.isNotEmpty() }
                        ?.let { CpuMode.fromId(it) },
                    fpsLimit = json.optInt("fpsLimit", -1).takeIf { it >= 0 },
                    resolution = json.optString("resolution", "").takeIf { it.isNotEmpty() }
                        ?.let { Resolution.fromId(it) },
                    touchScale = json.optDouble("touchScale", Double.NaN)
                        .takeIf { !it.isNaN() }?.toFloat(),
                    cmdlineArgs = json.optString("cmdlineArgs", "").takeIf { it.isNotEmpty() },
                    controlMode = json.optString("controlMode", "").takeIf { it.isNotEmpty() }
                        ?.let { ControlMode.fromId(it) },
                    leftStickKeys = json.optString("leftStickKeys", "").takeIf { it.isNotEmpty() }
                        ?.let { StickKeyMap.fromId(it) },
                )
                model.setGameOverride(game, overrides)
                promise.resolve(null)
            }.onFailure {
                promise.reject("BAD_JSON", it.message ?: "JSON inválido")
            }
        }
    }

    @ReactMethod
    fun clearGameOverride(gameKey: String, promise: Promise) {
        withGame(gameKey, promise) { model, game ->
            model.clearGameOverride(game)
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun toggleFavorite(gameKey: String, promise: Promise) {
        withGame(gameKey, promise) { model, game ->
            model.toggleFavorite(game)
            promise.resolve(null)
        }
    }

    private fun withGame(
        gameKey: String,
        promise: Promise,
        block: (com.mdgemu.AppViewModel, com.mdgemu.GameEntry) -> Unit,
    ) {
        runOnUiThread {
            val model = viewModel()
            val game = model?.library?.value?.asReady()?.games?.find { it.key == gameKey }
                ?: model?.selectedGame
            if (model != null && game != null) {
                block(model, game)
            } else {
                promise.reject("GAME_NOT_FOUND", "Jogo não encontrado: $gameKey")
            }
        }
    }

    // --- Instalação ----------------------------------------------------------

    @ReactMethod
    fun requestInstall(itemKey: String, promise: Promise) {
        runOnUiThread {
            val model = viewModel()
            val item = model?.library?.value?.asReady()?.installables?.find { it.key == itemKey }
            if (model != null && item != null) {
                model.requestInstall(item)
                promise.resolve(null)
            } else {
                promise.reject("ITEM_NOT_FOUND", "Item não encontrado: $itemKey")
            }
        }
    }

    @ReactMethod
    fun setInstallKeepSource(keep: Boolean, promise: Promise) {
        runOnUiThread {
            viewModel()?.setInstallKeepSource(keep)
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun confirmInstall(promise: Promise) {
        runOnUiThread {
            viewModel()?.confirmInstall()
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun cancelInstall(promise: Promise) {
        runOnUiThread {
            viewModel()?.cancelInstall()
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun dismissInstallState(promise: Promise) {
        runOnUiThread {
            viewModel()?.dismissInstallState()
            promise.resolve(null)
        }
    }

    // --- Conversão -----------------------------------------------------------

    @ReactMethod
    fun requestConvert(itemKey: String, promise: Promise) {
        runOnUiThread {
            val model = viewModel()
            val item = model?.library?.value?.asReady()?.installables?.find { it.key == itemKey }
            if (model != null && item != null) {
                model.requestConvert(item)
                promise.resolve(null)
            } else {
                promise.reject("ITEM_NOT_FOUND", "Item não encontrado: $itemKey")
            }
        }
    }

    @ReactMethod
    fun setConvertName(name: String, promise: Promise) {
        runOnUiThread {
            viewModel()?.setConvertName(name)
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun setConvertCover(uri: String?, promise: Promise) {
        runOnUiThread {
            val model = viewModel()
            if (model != null) {
                model.setConvertCover(uri?.takeIf { it.isNotBlank() }?.let { Uri.parse(it) })
                promise.resolve(null)
            } else {
                promise.reject("NO_ACTIVITY", "MainActivity indisponível")
            }
        }
    }

    @ReactMethod
    fun confirmConvert(promise: Promise) {
        runOnUiThread {
            viewModel()?.confirmConvert()
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun cancelConvert(promise: Promise) {
        runOnUiThread {
            viewModel()?.cancelConvert()
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun dismissConvertState(promise: Promise) {
        runOnUiThread {
            viewModel()?.dismissConvertState()
            promise.resolve(null)
        }
    }

    // --- Driver ---------------------------------------------------------------

    @ReactMethod
    fun installTurnipDriver(uri: String, promise: Promise) {
        runOnUiThread {
            val model = viewModel()
            if (model != null) {
                model.installTurnipDriver(Uri.parse(uri))
                promise.resolve(null)
            } else {
                promise.reject("NO_ACTIVITY", "MainActivity indisponível")
            }
        }
    }

    @ReactMethod
    fun clearCustomDriver(promise: Promise) {
        runOnUiThread {
            viewModel()?.clearCustomDriver()
            promise.resolve(null)
        }
    }

    // --- Sessão do jogo -------------------------------------------------------

    @ReactMethod
    fun startGame(gameKey: String, promise: Promise) {
        runOnUiThread {
            val activity = activity()
            val model = viewModel()
            val game = model?.library?.value?.asReady()?.games?.find { it.key == gameKey }
                ?: model?.selectedGame
            if (activity != null && model != null && game != null) {
                activity.startGameFromRn(game)
                promise.resolve(true)
            } else {
                promise.reject("GAME_NOT_FOUND", "Jogo não encontrado: $gameKey")
            }
        }
    }

    @ReactMethod
    fun exitGame(promise: Promise) {
        runOnUiThread {
            activity()?.exitGameFromRn()
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun pauseGame(promise: Promise) {
        runOnUiThread {
            viewModel()?.pauseGame()
            promise.resolve(null)
        }
    }

    @ReactMethod
    fun resumeGame(promise: Promise) {
        runOnUiThread {
            viewModel()?.resumeGame()
            promise.resolve(null)
        }
    }

    // --- Serialização de layouts ---------------------------------------------

    private fun parseKeyboardLayout(json: String): com.mdgemu.data.KeyboardLayout? {
        val root = runCatching { JSONObject(json) }.getOrNull() ?: return null
        val buttons = root.optJSONArray("buttons") ?: return null
        val parsed = ArrayList<ControlButton>()
        for (index in 0 until buttons.length()) {
            val item = buttons.optJSONObject(index) ?: continue
            val kind = if (item.optString("kind") == "gamepad") {
                ButtonKind.GAMEPAD
            } else {
                ButtonKind.KEY
            }
            parsed.add(
                ControlButton(
                    id = item.optString("id"),
                    kind = kind,
                    code = item.optInt("code"),
                    label = item.optString("label"),
                    x = item.optDouble("x").toFloat(),
                    y = item.optDouble("y").toFloat(),
                    size = item.optDouble("size").toFloat(),
                ),
            )
        }
        return com.mdgemu.data.KeyboardLayout(parsed)
    }

    /**
     * Layout do gamepad (forma real de GamepadLayout): botões extras
     * posicionáveis, clusters escondidos e deslocamentos de cluster.
     */
    private fun parseGamepadLayout(json: String): com.mdgemu.data.GamepadLayout? {
        val root = runCatching { JSONObject(json) }.getOrNull() ?: return null
        val extrasJson = root.optJSONArray("extras")
        val extras = ArrayList<ControlButton>()
        if (extrasJson != null) {
            for (index in 0 until extrasJson.length()) {
                val item = extrasJson.optJSONObject(index) ?: continue
                extras.add(
                    ControlButton(
                        id = item.optString("id"),
                        kind = if (item.optString("kind") == "gamepad") ButtonKind.GAMEPAD else ButtonKind.KEY,
                        code = item.optInt("code"),
                        label = item.optString("label"),
                        x = item.optDouble("x").toFloat(),
                        y = item.optDouble("y").toFloat(),
                        size = item.optDouble("size").toFloat(),
                    ),
                )
            }
        }
        val hiddenJson = root.optJSONArray("hiddenClusters")
        val hidden = HashSet<GamepadCluster>()
        if (hiddenJson != null) {
            for (index in 0 until hiddenJson.length()) {
                val id = hiddenJson.optString(index)
                GamepadCluster.fromId(id)?.let(hidden::add)
            }
        }
        val offsetsJson = root.optJSONObject("offsets")
        val offsets = HashMap<GamepadCluster, com.mdgemu.data.ClusterOffset>()
        if (offsetsJson != null) {
            for (key in offsetsJson.keys()) {
                val pair = offsetsJson.optJSONObject(key) ?: continue
                val cluster = GamepadCluster.fromId(key)
                if (cluster != null) {
                    offsets[cluster] = com.mdgemu.data.ClusterOffset(
                        pair.optDouble("x").toFloat(),
                        pair.optDouble("y").toFloat(),
                    )
                }
            }
        }
        return com.mdgemu.data.GamepadLayout(
            extras = extras,
            hiddenClusters = hidden,
            offsets = offsets,
        )
    }
}
