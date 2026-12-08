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
import com.mdgemu.install.GameInstaller
import com.mdgemu.install.InstallState
import com.mdgemu.install.InstallableGame
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.Dispatchers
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
    val gameSession = GameSession(application)

    var selectedGame: GameEntry? by mutableStateOf(null)
        private set

    /** Último erro ao instalar um driver Turnip; `null` = sem erro. */
    var driverInstallError: String? by mutableStateOf(null)
        private set

    /** Estado da instalação de um jogo (ver [InstallState]). */
    var installState: InstallState by mutableStateOf(InstallState.Idle)
        private set

    /** Pedido de cancelamento da instalação em andamento. */
    private val installCancelled = AtomicBoolean(false)

    /** Pasta da biblioteca como caminho POSIX, ou `null` se não mapear. */
    private fun libraryRootFile(): File? {
        val uri = settings.value.gameFolderUri?.let(Uri::parse) ?: return null
        return GameFolder.treeUriToPath(uri)?.let(::File)
    }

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
            runCatching { settingsRepo.migrateGameKeysIfNeeded() }
                .onFailure { LogStore.log("settings", "migração de chaves falhou: ${it.message}") }
            val current = settings.first()
            if (current.gameFolderUri != null &&
                !GameFolder.hasAllFilesAccess(getApplication())
            ) {
                // Pasta já configurada sem o acesso: o núcleo não abre o jogo
                // por caminho POSIX sem ele — pede ao abrir (o usuário atual
                // nunca mais passaria pelo onFolderChosen).
                GameFolder.ensureAllFilesAccess(getApplication())
            }
            current.gameFolderUri?.let { uri ->
                LogStore.log("library", "varrendo pasta inicial")
                libraryRepo.refresh(Uri.parse(uri), current.exeOverrides)
            }
        }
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
            libraryRepo.refresh(uri, current.exeOverrides)
        }
    }

    /**
     * Troca o executável que roda para um jogo (a pasta tem mais de um
     * `.exe`): persiste a escolha por jogo e re-varre a biblioteca para a
     * entrada passar a usar o `.exe` escolhido. O resto do jogo (nome,
     * capa, favoritos, overrides) não muda — a chave é a pasta do jogo.
     */
    fun setGameExecutable(game: GameEntry, relativeExe: String) {
        if (game.allExecutables.isNotEmpty() && relativeExe !in game.allExecutables) return
        viewModelScope.launch {
            settingsRepo.setExecutableOverride(game.groupKey, relativeExe)
            selectedGame = game.withExecutable(relativeExe)
            LogStore.log("library", "executável ${game.groupKey} -> $relativeExe")
            refreshLibrary()
        }
    }

    fun onFolderChosen(uri: Uri) {
        // O núcleo Rust abre o jogo por caminho POSIX: precisa de "todos os
        // arquivos". Se ainda não há, pede ao usuário (não bloqueia a escolha).
        GameFolder.ensureAllFilesAccess(getApplication())
        viewModelScope.launch {
            settingsRepo.setFolder(uri.toString())
            LogStore.log("library", "pasta escolhida: ${uri.lastPathSegment}")
            libraryRepo.refresh(uri, settings.value.exeOverrides)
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
            // Com override por jogo, o laço em execução continua no valor do
            // jogo; o novo global vale para os próximos inícios.
            val effective = settings.value.copy(fpsLimit = fps)
                .effectiveFor(selectedGame?.key)
            gameSession.updateFpsLimit(effective.fpsLimit)
            LogStore.log("settings", "fps_limit=$fps (efetivo=${effective.fpsLimit})")
        }
    }

    fun setResolution(resolution: Resolution) {
        viewModelScope.launch {
            settingsRepo.setResolution(resolution)
            LogStore.log("settings", "resolution=${resolution.id}")
        }
    }

    /**
     * Começa a instalação de [item]: calcula a estimativa (tamanho do jogo,
     * espaço necessário) e mostra o diálogo de confirmação. Em falha,
     * [installState] vira [InstallState.Failed] com a mensagem.
     */
    fun requestInstall(item: InstallableGame) {
        installCancelled.set(false)
        installState = InstallState.Estimating(item)
        viewModelScope.launch(Dispatchers.IO) {
            val root = libraryRootFile()
            if (root == null) {
                installState = InstallState.Failed(
                    item,
                    "não consegui mapear a pasta da biblioteca para um caminho " +
                        "de arquivo (é preciso conceder o acesso a todos os arquivos).",
                )
                return@launch
            }
            runCatching { GameInstaller(root).estimate(item) }
                .onSuccess { estimate ->
                    installState = InstallState.Confirming(item, estimate, keepSource = true)
                    LogStore.log(
                        "install",
                        "estimativa ${item.name}: jogo=${estimate.gameBytes} " +
                            "precisa=${estimate.needsBytes}",
                    )
                }
                .onFailure { error ->
                    installState = InstallState.Failed(item, error.message ?: "falha desconhecida")
                    LogStore.log("install", "estimativa falhou: ${error.message}")
                }
        }
    }

    /** Liga/desliga "manter o arquivo original" no diálogo de confirmação. */
    fun setInstallKeepSource(keep: Boolean) {
        val current = installState as? InstallState.Confirming ?: return
        installState = current.copy(keepSource = keep)
    }

    /**
     * Confirma a instalação (a partir de [InstallState.Confirming]): extrai
     * com progresso e, no fim, re-varre a biblioteca para o jogo aparecer
     * como jogável. O cancelamento ([cancelInstall]) apaga a pasta parcial.
     */
    fun confirmInstall() {
        val confirming = installState as? InstallState.Confirming ?: return
        val item = confirming.item
        val keepSource = confirming.keepSource
        installCancelled.set(false)
        viewModelScope.launch(Dispatchers.IO) {
            val root = libraryRootFile()
            if (root == null) {
                installState = InstallState.Failed(item, "a pasta da biblioteca não mapeia para um caminho de arquivo.")
                return@launch
            }
            val installer = GameInstaller(root)
            runCatching {
                installer.install(
                    item,
                    keepSource,
                    onProgress = { progress ->
                        installState = InstallState.Running(item, progress)
                    },
                    isCancelled = { installCancelled.get() },
                )
            }.onSuccess { dirName ->
                installState = InstallState.Done(item, dirName)
                LogStore.log("install", "instalado ${item.name} em $dirName")
                refreshLibrary()
            }.onFailure { error ->
                if (installCancelled.get()) {
                    installState = InstallState.Idle
                    LogStore.log("install", "instalação cancelada pelo usuário")
                } else {
                    installState = InstallState.Failed(item, error.message ?: "falha desconhecida")
                    LogStore.log("install", "instalação falhou: ${error.message}")
                }
            }
        }
    }

    /** Pede o cancelamento da instalação em andamento (apaga a pasta parcial). */
    fun cancelInstall() {
        installCancelled.set(true)
    }

    /** Fecha o diálogo/estado de instalação (após concluir, falhar ou cancelar). */
    fun dismissInstallState() {
        installState = InstallState.Idle
    }

    /**
     * Instala um driver Vulkan Turnip a partir do zip AdrenoTools em [uri]:
     * valida, extrai o `.so` para o armazenamento interno e persiste a
     * escolha. Vale no próximo início do jogo. Em falha, [driverInstallError]
     * recebe a mensagem (a UI mostra) e nada muda.
     */
    fun installTurnipDriver(uri: Uri) {
        driverInstallError = null
        viewModelScope.launch(Dispatchers.IO) {
            val result = TurnipDriver.install(getApplication(), uri)
            result.onSuccess { installed ->
                settingsRepo.setCustomDriver(installed.soPath, installed.displayName)
                LogStore.log("driver", "Turnip instalado: ${installed.displayName}")
            }.onFailure { error ->
                driverInstallError = error.message ?: "falha desconhecida"
                LogStore.log("driver", "instalação falhou: ${error.message}")
            }
        }
    }

    /** Remove o driver personalizado (volta ao driver Vulkan do sistema). */
    fun clearCustomDriver() {
        viewModelScope.launch {
            TurnipDriver.clear(getApplication())
            settingsRepo.clearCustomDriver()
            driverInstallError = null
            LogStore.log("driver", "driver personalizado removido; driver do sistema")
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

    fun setAnalogSticksEnabled(enabled: Boolean) {
        viewModelScope.launch { settingsRepo.setAnalogSticksEnabled(enabled) }
    }

    fun toggleFavorite(game: GameEntry) {
        viewModelScope.launch {
            settingsRepo.toggleFavorite(game.key)
            LogStore.log("library", "favorito ${game.key}")
        }
    }

    fun setGameOverride(game: GameEntry, values: GameOverrides) {
        viewModelScope.launch {
            settingsRepo.setGameOverride(game.key, values)
            LogStore.log("settings", "override ${game.key}: $values")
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

    fun sendTouchAxis(stick: Int, x: Float, y: Float) {
        if (!settings.value.touchControlsEnabled) return
        runCatching { NativeBridge.nativeAxis(stick, x, y) }
    }

    fun sendGamepadInput(control: Int, pressed: Boolean) {
        if (!settings.value.gamepadEnabled) return
        runCatching { NativeBridge.nativeInput(control, pressed) }
    }

    fun sendGamepadAxis(stick: Int, x: Float, y: Float) {
        if (!settings.value.gamepadEnabled) return
        runCatching { NativeBridge.nativeAxis(stick, x, y) }
    }

    override fun onCleared() {
        gameSession.stop()
    }
}
