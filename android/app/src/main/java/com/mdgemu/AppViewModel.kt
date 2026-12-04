package com.mdgemu

import android.app.Application
import android.net.Uri
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.mdgemu.data.AppSettings
import com.mdgemu.data.CpuMode
import com.mdgemu.data.EffectiveSettings
import com.mdgemu.data.GameOverrides
import com.mdgemu.data.GameLibraryRepository
import com.mdgemu.data.LibraryState
import com.mdgemu.data.LogStore
import com.mdgemu.data.Resolution
import com.mdgemu.data.SettingsRepository
import com.mdgemu.data.ThemeMode
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch

/**
 * Estado elevado (UDF): a UI observa estes fluxos e emite intenções de volta.
 * Nenhuma tela guarda estado de emulação; o `GameSession` e o `Machine` nativo
 * vivem fora da composição.
 */
class AppViewModel(application: Application) : AndroidViewModel(application) {

    private val settingsRepo = SettingsRepository(application)
    private val libraryRepo = GameLibraryRepository(application)

    val settings: StateFlow<AppSettings> = settingsRepo.settings.stateIn(
        scope = viewModelScope,
        started = SharingStarted.Eagerly,
        initialValue = AppSettings(),
    )

    val library: StateFlow<LibraryState> = libraryRepo.state
    val gameSession = GameSession()

    var selectedGame: GameEntry? by mutableStateOf(null)
        private set

    /** Último motivo de erro exibido por uma tela (consumido por snackbar). */
    var transientError: String? by mutableStateOf(null)
        private set

    init {
        LogStore.log(
            "app",
            "iniciado; nativo=${if (NativeBridge.isAvailable) "ok" else "ausente"}",
        )
        if (NativeBridge.isAvailable) {
            runCatching { NativeBridge.nativeVersion() }
                .onSuccess { LogStore.log("native", it) }
                .onFailure { LogStore.log("native", "nativeVersion falhou: ${it.message}") }
        }
        viewModelScope.launch {
            runCatching { settingsRepo.migrateLegacyIfNeeded() }
                .onFailure { LogStore.log("settings", "migração falhou: ${it.message}") }
            val current = settings.first()
            current.gameFolderUri?.let { uri ->
                LogStore.log("library", "varrendo pasta inicial")
                libraryRepo.refresh(Uri.parse(uri))
            }
        }
    }

    fun clearTransientError() {
        transientError = null
    }

    fun selectGame(game: GameEntry) {
        selectedGame = game
        viewModelScope.launch { settingsRepo.addRecentGame(game.key) }
    }

    fun refreshLibrary() {
        val current = settings.value
        viewModelScope.launch {
            val uri = current.gameFolderUri?.let(Uri::parse)
            LogStore.log("library", "refresh folder=${uri != null}")
            libraryRepo.refresh(uri)
        }
    }

    fun onFolderChosen(uri: Uri) {
        viewModelScope.launch {
            settingsRepo.setFolder(uri.toString())
            LogStore.log("library", "pasta escolhida: ${uri.lastPathSegment}")
            libraryRepo.refresh(uri)
        }
    }

    fun setOnboardingDone(done: Boolean) {
        viewModelScope.launch { settingsRepo.setOnboardingDone(done) }
    }

    fun setThemeMode(mode: ThemeMode) {
        viewModelScope.launch { settingsRepo.setThemeMode(mode) }
    }

    fun setDynamicColor(enabled: Boolean) {
        viewModelScope.launch { settingsRepo.setDynamicColor(enabled) }
    }

    fun setLanguageTag(tag: String?) {
        viewModelScope.launch { settingsRepo.setLanguageTag(tag) }
    }

    fun setCpuMode(mode: CpuMode) {
        viewModelScope.launch {
            settingsRepo.setCpuMode(mode)
            gameSession.prepareNextLaunch(settings.value.copy(cpuMode = mode).effectiveFor(selectedGame?.key))
            LogStore.log("settings", "cpu=${mode.id}")
        }
    }

    fun setFpsLimit(fps: Int) {
        viewModelScope.launch {
            settingsRepo.setFpsLimit(fps)
            gameSession.updateFpsLimit(fps)
            LogStore.log("settings", "fps_limit=$fps")
        }
    }

    fun setResolution(resolution: Resolution) {
        viewModelScope.launch {
            settingsRepo.setResolution(resolution)
            LogStore.log("settings", "resolution=${resolution.id}")
        }
    }

    fun setShowFps(enabled: Boolean) {
        viewModelScope.launch { settingsRepo.setShowFps(enabled) }
    }

    fun setTouchControlsEnabled(enabled: Boolean) {
        viewModelScope.launch { settingsRepo.setTouchControlsEnabled(enabled) }
    }

    fun setTouchOpacity(value: Float) {
        viewModelScope.launch { settingsRepo.setTouchOpacity(value) }
    }

    fun setTouchScale(value: Float) {
        viewModelScope.launch { settingsRepo.setTouchScale(value) }
    }

    fun setLeftHanded(enabled: Boolean) {
        viewModelScope.launch { settingsRepo.setLeftHanded(enabled) }
    }

    fun setHaptics(enabled: Boolean) {
        viewModelScope.launch { settingsRepo.setHaptics(enabled) }
    }

    fun setGamepadEnabled(enabled: Boolean) {
        viewModelScope.launch { settingsRepo.setGamepadEnabled(enabled) }
    }

    fun toggleFavorite(game: GameEntry) {
        viewModelScope.launch {
            settingsRepo.toggleFavorite(game.key)
            LogStore.log("library", "favorito ${game.key}")
        }
    }

    fun updateGameOverride(
        game: GameEntry,
        cpuMode: CpuMode? = null,
        fpsLimit: Int? = null,
        resolution: Resolution? = null,
        touchScale: Float? = null,
    ) {
        viewModelScope.launch {
            val current = settings.value.gameOverrides[game.key] ?: GameOverrides()
            val updated = current.copy(
                cpuMode = cpuMode ?: current.cpuMode,
                fpsLimit = fpsLimit ?: current.fpsLimit,
                resolution = resolution ?: current.resolution,
                touchScale = touchScale ?: current.touchScale,
            )
            settingsRepo.setGameOverride(game.key, updated)
            LogStore.log("settings", "override ${game.key}: $updated")
        }
    }

    fun setGameOverride(game: GameEntry, override: GameOverrides) {
        viewModelScope.launch {
            settingsRepo.setGameOverride(game.key, override)
            LogStore.log("settings", "override ${game.key}: $override")
        }
    }

    fun clearGameOverride(game: GameEntry) {
        viewModelScope.launch {
            settingsRepo.clearGameOverride(game.key)
            LogStore.log("settings", "override removido: ${game.key}")
        }
    }

    fun resetBehaviorToDefaults() {
        viewModelScope.launch {
            settingsRepo.resetBehaviorToDefaults()
            LogStore.log("settings", "padrões restaurados")
        }
    }

    fun effectiveSettings(): EffectiveSettings =
        settings.value.effectiveFor(selectedGame?.key)

    fun prepareGame(game: GameEntry) {
        selectGame(game)
        gameSession.prepare(game, settings.value.effectiveFor(game.key))
    }

    fun exitGame() {
        gameSession.stop()
    }

    fun pauseGame() = gameSession.pause()

    fun resumeGame() = gameSession.resume()

    fun sendTouchInput(control: Int, pressed: Boolean) {
        if (!settings.value.touchControlsEnabled) return
        runCatching { NativeBridge.nativeInput(control, pressed) }
    }

    fun sendGamepadInput(control: Int, pressed: Boolean) {
        if (!settings.value.gamepadEnabled) return
        runCatching { NativeBridge.nativeInput(control, pressed) }
    }
}
