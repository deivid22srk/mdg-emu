package com.mdgemu.rnbridge

import android.app.Activity
import android.graphics.Color
import android.os.Build
import android.util.TypedValue
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import com.mdgemu.AppViewModel
import com.mdgemu.GameEntry
import com.mdgemu.GameRuntimeState
import com.mdgemu.NativeBridge
import com.mdgemu.data.AppSettings
import com.mdgemu.data.GameOverrides
import com.mdgemu.data.LibraryState
import com.mdgemu.data.LogStore
import com.mdgemu.install.ConvertState
import com.mdgemu.install.InstallKind
import com.mdgemu.install.InstallPhase
import com.mdgemu.install.InstallState
import com.mdgemu.install.InstallableGame
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicLong

/**
 * Serializa o estado do [AppViewModel] para o snapshot JSON consumido pela
 * UI React Native (`src/types/mdg.ts` espelha este formato — mudar um lado
 * exige mudar o outro).
 *
 * A fonte da verdade continua sendo o Kotlin: nada aqui altera comportamento,
 * só expõe o que já existia para a nova UI.
 */
object MdgStateSerializer {

    private val seq = AtomicLong(0)

    /** Snapshot completo do estado observável pelo shell RN. */
    fun buildSnapshot(activity: Activity, viewModel: AppViewModel, gameHostVisible: Boolean): JSONObject {
        val settings = viewModel.settings.value
        val root = JSONObject()
        root.put("seq", nextSeq())
        root.put("settings", settingsJson(settings))
        root.put("library", libraryJson(viewModel.library.value))
        root.put("selectedGame", viewModel.selectedGame?.let { gameJson(it) } ?: JSONObject.NULL)
        root.put("session", sessionJson(viewModel.gameSession.state))
        root.put("install", installJson(viewModel.installState))
        root.put("convert", convertJson(viewModel.convertState))
        root.put("driverInstallError", viewModel.driverInstallError ?: JSONObject.NULL)
        root.put("insets", insetsJson(activity))
        root.put("device", deviceJson(activity, settings, gameHostVisible))
        root.put("logs", logsJson())
        return root
    }

    private fun nextSeq(): Long = seq.incrementAndGet()

    // --- Settings ------------------------------------------------------------

    fun settingsJson(settings: AppSettings): JSONObject {
        val json = JSONObject()
        json.put("loaded", settings.loaded)
        json.put("onboardingDone", settings.onboardingDone)
        json.put("themeMode", settings.themeMode.id)
        json.put("dynamicColor", settings.dynamicColor)
        json.put("languageTag", settings.languageTag ?: JSONObject.NULL)
        json.put("cpuMode", settings.cpuMode.id)
        json.put("fpsLimit", settings.fpsLimit)
        json.put("resolution", settings.resolution.id)
        json.put("showFps", settings.showFps)
        json.put("touchControlsEnabled", settings.touchControlsEnabled)
        json.put("touchOpacity", settings.touchOpacity.toDouble())
        json.put("touchScale", settings.touchScale.toDouble())
        json.put("leftHanded", settings.leftHanded)
        json.put("haptics", settings.haptics)
        json.put("analogSticksEnabled", settings.analogSticksEnabled)
        json.put("gamepadEnabled", settings.gamepadEnabled)
        json.put("gameFolderUri", settings.gameFolderUri ?: JSONObject.NULL)
        json.put("lastExe", settings.lastExe ?: JSONObject.NULL)
        json.put("customDriverPath", settings.customDriverPath ?: JSONObject.NULL)
        json.put("customDriverName", settings.customDriverName ?: JSONObject.NULL)
        json.put("favorites", JSONArray(settings.favorites))
        json.put("recentGames", JSONArray(settings.recentGames))
        json.put("recentFolders", JSONArray(settings.recentFolders))
        json.put("controlMode", settings.controlMode.id)
        json.put("leftStickKeys", settings.leftStickKeys.id)
        json.put(
            "keyboardLayout",
            settings.keyboardLayout?.let { keyboardLayoutJson(it) } ?: JSONObject.NULL,
        )
        json.put(
            "gamepadLayout",
            settings.gamepadLayout?.let { gamepadLayoutJson(it) } ?: JSONObject.NULL,
        )
        val overrides = JSONObject()
        for ((key, value) in settings.gameOverrides) {
            overrides.put(key, overridesJson(value))
        }
        json.put("gameOverrides", overrides)
        val exeOverrides = JSONObject()
        for ((key, value) in settings.exeOverrides) {
            exeOverrides.put(key, value)
        }
        json.put("exeOverrides", exeOverrides)
        return json
    }

    fun overridesJson(value: GameOverrides): JSONObject {
        val json = JSONObject()
        json.put("cpuMode", value.cpuMode?.id ?: JSONObject.NULL)
        json.put("fpsLimit", value.fpsLimit ?: JSONObject.NULL)
        json.put("resolution", value.resolution?.id ?: JSONObject.NULL)
        json.put("touchScale", value.touchScale?.toDouble() ?: JSONObject.NULL)
        json.put("cmdlineArgs", value.cmdlineArgs ?: JSONObject.NULL)
        json.put("controlMode", value.controlMode?.id ?: JSONObject.NULL)
        json.put("leftStickKeys", value.leftStickKeys?.id ?: JSONObject.NULL)
        json.put(
            "keyboardLayout",
            value.keyboardLayout?.let { keyboardLayoutJson(it) } ?: JSONObject.NULL,
        )
        json.put(
            "gamepadLayout",
            value.gamepadLayout?.let { gamepadLayoutJson(it) } ?: JSONObject.NULL,
        )
        return json
    }

    private fun buttonJson(button: com.mdgemu.data.ControlButton): JSONObject {
        val item = JSONObject()
        item.put("id", button.id)
        item.put(
            "kind",
            if (button.kind == com.mdgemu.data.ButtonKind.GAMEPAD) "gamepad" else "key",
        )
        item.put("code", button.code)
        item.put("label", button.label)
        item.put("x", button.x.toDouble())
        item.put("y", button.y.toDouble())
        item.put("size", button.size.toDouble())
        return item
    }

    private fun keyboardLayoutJson(layout: com.mdgemu.data.KeyboardLayout): JSONObject {
        val json = JSONObject()
        val buttons = JSONArray()
        for (button in layout.buttons) {
            buttons.put(buttonJson(button))
        }
        json.put("buttons", buttons)
        return json
    }

    /** Forma real de GamepadLayout: extras, hiddenClusters e offsets. */
    private fun gamepadLayoutJson(layout: com.mdgemu.data.GamepadLayout): JSONObject {
        val json = JSONObject()
        val extras = JSONArray()
        for (button in layout.extras) {
            extras.put(buttonJson(button))
        }
        json.put("extras", extras)
        json.put("hiddenClusters", JSONArray(layout.hiddenClusters.map { it.id }))
        val offsets = JSONObject()
        for ((cluster, offset) in layout.offsets) {
            val pair = JSONObject()
            pair.put("x", offset.x.toDouble())
            pair.put("y", offset.y.toDouble())
            offsets.put(cluster.id, pair)
        }
        json.put("offsets", offsets)
        return json
    }

    // --- Biblioteca ----------------------------------------------------------

    fun libraryJson(state: LibraryState): JSONObject {
        val json = JSONObject()
        when (state) {
            is LibraryState.Idle -> json.put("kind", "idle")
            is LibraryState.Loading -> json.put("kind", "loading")
            is LibraryState.Empty -> {
                json.put("kind", "empty")
                json.put("folderLabel", state.folderLabel ?: JSONObject.NULL)
            }
            is LibraryState.Error -> {
                json.put("kind", "error")
                json.put("reason", state.reason.name)
                json.put("detail", state.detail ?: JSONObject.NULL)
            }
            is LibraryState.Ready -> {
                json.put("kind", "ready")
                json.put("games", JSONArray(state.games.map { gameJson(it) }))
                json.put(
                    "installables",
                    JSONArray(state.installables.map { installableJson(it) }),
                )
            }
        }
        return json
    }

    fun gameJson(game: GameEntry): JSONObject {
        val json = JSONObject()
        json.put("name", game.name)
        json.put("relativeExe", game.relativeExe)
        json.put("groupKey", game.groupKey)
        json.put("key", game.key)
        json.put("coverImage", game.coverUri?.toString() ?: JSONObject.NULL)
        json.put("iconImage", game.iconUri?.toString() ?: JSONObject.NULL)
        json.put("folderLabel", game.folderLabel)
        json.put("executables", JSONArray(game.executables))
        json.put("allExecutables", JSONArray(game.allExecutables))
        json.put("initials", game.initials)
        return json
    }

    fun installableJson(item: InstallableGame): JSONObject {
        val json = JSONObject()
        json.put("name", item.name)
        json.put("relativePath", item.relativePath)
        json.put(
            "kind",
            when (item.kind) {
                InstallKind.ZIP -> "zip"
                InstallKind.BIN_CUE -> "bin_cue"
                InstallKind.ISO -> "iso"
            },
        )
        json.put("sizeBytes", item.sizeBytes)
        return json
    }

    // --- Sessão --------------------------------------------------------------

    fun sessionJson(state: GameRuntimeState): JSONObject {
        val json = JSONObject()
        when (state) {
            is GameRuntimeState.Idle -> json.put("state", "idle")
            is GameRuntimeState.Preparing -> json.put("state", "preparing")
            is GameRuntimeState.Running -> json.put("state", "running")
            is GameRuntimeState.Paused -> json.put("state", "paused")
            is GameRuntimeState.Finished -> json.put("state", "finished")
            is GameRuntimeState.Error -> {
                json.put("state", "error")
                json.put("errorKind", state.kind.name)
                json.put("detail", state.detail ?: JSONObject.NULL)
            }
        }
        return json
    }

    // --- Instalação ----------------------------------------------------------

    private fun phaseJson(phase: InstallPhase): String = when (phase) {
        InstallPhase.ZIP -> "zip"
        InstallPhase.CD -> "cd"
        InstallPhase.CAB -> "cab"
        InstallPhase.FINISHING -> "finishing"
    }

    fun installJson(state: InstallState): JSONObject {
        val json = JSONObject()
        when (state) {
            is InstallState.Idle -> json.put("kind", "idle")
            is InstallState.Estimating -> {
                json.put("kind", "estimating")
                json.put("item", installableJson(state.item))
            }
            is InstallState.Confirming -> {
                json.put("kind", "confirming")
                json.put("item", installableJson(state.item))
                val estimate = JSONObject()
                estimate.put("gameBytes", state.estimate.gameBytes)
                estimate.put("needsBytes", state.estimate.needsBytes)
                estimate.put("freeBytes", state.estimate.freeBytes)
                json.put("estimate", estimate)
                json.put("keepSource", state.keepSource)
            }
            is InstallState.Running -> {
                json.put("kind", "running")
                json.put("item", installableJson(state.item))
                val progress = JSONObject()
                progress.put("phase", phaseJson(state.progress.phase))
                progress.put("writtenBytes", state.progress.writtenBytes)
                progress.put("totalBytes", state.progress.totalBytes)
                progress.put("currentFile", state.progress.currentFile ?: JSONObject.NULL)
                progress.put("filesDone", state.progress.filesDone)
                progress.put("filesTotal", state.progress.filesTotal)
                json.put("progress", progress)
            }
            is InstallState.Done -> {
                json.put("kind", "done")
                json.put("item", installableJson(state.item))
                json.put("dirName", state.gameDirName)
            }
            is InstallState.Failed -> {
                json.put("kind", "failed")
                json.put("item", state.item?.let { installableJson(it) } ?: JSONObject.NULL)
                json.put("message", state.message)
            }
        }
        return json
    }

    // --- Conversão -----------------------------------------------------------

    fun convertJson(state: ConvertState): JSONObject {
        val json = JSONObject()
        when (state) {
            is ConvertState.Idle -> json.put("kind", "idle")
            is ConvertState.Editing -> {
                json.put("kind", "editing")
                json.put("item", installableJson(state.item))
                json.put("gameName", state.gameName)
                json.put("coverUri", state.coverUri?.toString() ?: JSONObject.NULL)
                json.put("resizing", MdgStateHolder.convertCoverResizing)
                json.put("error", state.error ?: JSONObject.NULL)
                json.put("outputName", state.outputIso.name)
            }
            is ConvertState.Running -> {
                json.put("kind", "running")
                json.put("item", installableJson(state.item))
                val progress = JSONObject()
                progress.put("writtenBytes", state.progress.writtenBytes)
                progress.put("totalBytes", state.progress.totalBytes)
                json.put("progress", progress)
            }
            is ConvertState.Done -> {
                json.put("kind", "done")
                json.put("item", installableJson(state.item))
                json.put("outputName", state.outputIso.name)
            }
            is ConvertState.Failed -> {
                json.put("kind", "failed")
                json.put("item", state.item?.let { installableJson(it) } ?: JSONObject.NULL)
                json.put("message", state.message)
            }
        }
        return json
    }

    // --- Ambiente ------------------------------------------------------------

    /** Insets da janela em dp (a RN usa dp para padding). */
    private fun insetsJson(activity: Activity): JSONObject {
        val insets = JSONObject()
        val metrics = activity.resources.displayMetrics
        val root = activity.window?.decorView
        val windowInsets = root?.let { ViewCompat.getRootWindowInsets(it) }
        if (windowInsets != null) {
            fun dp(px: Int): Int =
                Math.round(TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_PX, px.toFloat(), metrics) / metrics.density)
            val bars = windowInsets.getInsets(WindowInsetsCompat.Type.systemBars())
            val cutout = windowInsets.getInsets(WindowInsetsCompat.Type.displayCutout())
            insets.put("top", maxOf(dp(bars.top), dp(cutout.top)))
            insets.put("bottom", maxOf(dp(bars.bottom), dp(cutout.bottom)))
            insets.put("left", maxOf(dp(bars.left), dp(cutout.left)))
            insets.put("right", maxOf(dp(bars.right), dp(cutout.right)))
        } else {
            insets.put("top", 0)
            insets.put("bottom", 0)
            insets.put("left", 0)
            insets.put("right", 0)
        }
        return insets
    }

    private fun deviceJson(activity: Activity, settings: AppSettings, gameHostVisible: Boolean): JSONObject {
        val json = JSONObject()
        json.put("locale", localeOf(activity))
        json.put("nativeAvailable", NativeBridge.isAvailable)
        json.put("appVersion", versionName(activity))
        json.put("accentHex", accentHex(activity, settings))
        json.put("gameHostVisible", gameHostVisible)
        return json
    }

    private fun localeOf(activity: Activity): String {
        // O idioma do app segue a escolha do usuário (AppCompat) ou o sistema.
        val locales = androidx.appcompat.app.AppCompatDelegate.getApplicationLocales()
        if (!locales.isEmpty) {
            return locales.toLanguageTags()
        }
        val configuration = activity.resources.configuration
        val list = configuration.locales
        return list[0]?.toLanguageTag() ?: "pt-BR"
    }

    private fun versionName(activity: Activity): String = try {
        val packageInfo = activity.packageManager.getPackageInfo(activity.packageName, 0)
        packageInfo.versionName ?: ""
    } catch (_: Exception) {
        ""
    }

    /** Cor dinâmica Material You (accent) como #RRGGBB; null quando indisponível. */
    private fun accentHex(activity: Activity, settings: AppSettings): String? {
        if (!settings.dynamicColor) return null
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return null
        return try {
            val resources = activity.resources
            val id = resources.getIdentifier("system_accent1_300", "color", "android")
            if (id == 0) return null
            val color = resources.getColor(id, activity.theme)
            String.format(
                "#%02X%02X%02X",
                Color.red(color),
                Color.green(color),
                Color.blue(color),
            )
        } catch (_: Exception) {
            null
        }
    }

    private fun logsJson(): JSONArray {
        val array = JSONArray()
        for (line in LogStore.lines.value.takeLast(40)) {
            array.put(line)
        }
        return array
    }

    /** Diagnóstico do núcleo para a tela Sobre. */
    fun diagnosticsJson(): JSONObject {
        val json = JSONObject()
        json.put("version", runCatching { NativeBridge.nativeVersion() }.getOrDefault(""))
        json.put("gpuStatus", runCatching { NativeBridge.nativeGpuStatus() }.getOrDefault(""))
        json.put("jitStatus", runCatching { NativeBridge.nativeJitStatus() }.getOrDefault(""))
        json.put("presentStatus", runCatching { NativeBridge.nativePresentStatus() }.getOrDefault(""))
        json.put("lastError", runCatching { NativeBridge.nativeLastError() }.getOrDefault(""))
        return json
    }
}

/** Estado compartilhado atualizado pelo dono do AppViewModel (MainActivity). */
object MdgStateHolder {
    @Volatile
    var convertCoverResizing: Boolean = false

    @Volatile
    var gameHostVisible: Boolean = false
}
