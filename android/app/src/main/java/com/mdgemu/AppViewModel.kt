package com.mdgemu

import android.app.Application
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import androidx.core.net.toUri
import com.mdgemu.data.AppSettings
import com.mdgemu.data.ControlMode
import com.mdgemu.data.PadOutputMode
import com.mdgemu.data.ControlProfile
import com.mdgemu.data.CpuMode
import com.mdgemu.data.isDefaultControlProfileId
import com.mdgemu.data.sanitizeImportedProfile
import com.mdgemu.data.exportProfileJson
import com.mdgemu.data.EffectiveSettings
import com.mdgemu.data.GameOverrides
import com.mdgemu.data.GameLibraryRepository
import com.mdgemu.data.GamepadLayout
import com.mdgemu.data.KeyboardLayout
import com.mdgemu.data.LibraryState
import com.mdgemu.data.LogStore
import com.mdgemu.data.TouchMouseMode
import com.mdgemu.data.PhysicalGamepadMapping
import com.mdgemu.data.AspectRatioMode
import com.mdgemu.data.Resolution
import com.mdgemu.data.SettingsRepository
import com.mdgemu.data.StickKeyMap
import com.mdgemu.data.ThemeMode
import com.mdgemu.data.decodeControlProfile
import com.mdgemu.data.defaultProfileFor
import com.mdgemu.data.deleteProfileIn
import com.mdgemu.data.duplicateProfileIn
import com.mdgemu.data.encodeControlProfile
import com.mdgemu.data.importProfileInto
import com.mdgemu.data.newProfileId
import com.mdgemu.data.renameProfileIn
import com.mdgemu.data.resolveActiveProfile
import com.mdgemu.data.uniqueProfileName
import com.mdgemu.install.ConvertState
import com.mdgemu.install.GameInstaller
import com.mdgemu.install.InstallKind
import com.mdgemu.install.InstallState
import com.mdgemu.install.InstallableGame
import com.mdgemu.install.IsoConverter
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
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

    /**
     * Perfil de controles selecionado para o editor (frente 3): a tela de
     * perfis (frente 2) seleciona antes de navegar para
     * `controlEditor/{id}` — o mesmo padrão de [selectedGame] + [selectGame].
     * A persistência do perfil é do repositório da frente 1; aqui vive só
     * a seleção para a navegação.
     */
    var selectedControlProfile: ControlProfile? by mutableStateOf(null)
        private set

    /** Último erro ao instalar um driver Turnip; `null` = sem erro. */
    var driverInstallError: String? by mutableStateOf(null)
        private set

    /** Drivers Turnip instalados na biblioteca (filesDir/turnip-drivers/). */
    var installedDrivers: List<InstalledDriver> by mutableStateOf(emptyList())
        private set

    /** `true` enquanto um pacote de driver está sendo validado/extraído. */
    var driverInstallInProgress: Boolean by mutableStateOf(false)
        private set

    /** Estado da instalação de um jogo (ver [InstallState]). */
    var installState: InstallState by mutableStateOf(InstallState.Idle)
        private set

    /**
     * Fonte da lista de gamepads (ponto de injeção p/ testes: por padrão
     * escaneia os [InputDevice] reais; testes trocam por um fake e chamam
     * [refreshGamepads]). Declarado antes de [_connectedGamepads],
     * que o usa no valor inicial. A lista carrega o id do dispositivo
     * (dois controles iguais têm o mesmo nome — dedupar por nome escondia
     * o segundo).
     */
    @androidx.annotation.VisibleForTesting
    var gamepadScanner: () -> List<PhysicalGamepad.Info> = PhysicalGamepad::scanDevices

    /**
     * Gamepads físicos conectados no momento (id + nome), para a UI
     * mostrar quem está conectado, escolher o ativo e para o [GameScreen]
     * esconder o overlay virtual. Atualizado por [refreshGamepads], que o
     * [MainActivity] chama quando um dispositivo de entrada entra/sai/muda
     * — sem polling. O fluxo só reemite quando a lista muda de verdade,
     * então o overlay não pisca.
     */
    private val _connectedGamepads =
        MutableStateFlow(gamepadScanner())
    val connectedGamepads: StateFlow<List<PhysicalGamepad.Info>> =
        _connectedGamepads.asStateFlow()

    /** Nomes dos gamepads conectados (para as telas que só mostram nomes). */
    val connectedGamepadNames: StateFlow<List<String>> = _connectedGamepads
        .map { devices -> devices.map { it.name } }
        .stateIn(
            scope = viewModelScope,
            started = SharingStarted.Eagerly,
            initialValue = _connectedGamepads.value.map { it.name },
        )

    /** `true` quando há pelo menos um gamepad físico conectado. */
    val physicalGamepadConnected: StateFlow<Boolean> = _connectedGamepads
        .map { it.isNotEmpty() }
        .stateIn(
            scope = viewModelScope,
            started = SharingStarted.Eagerly,
            initialValue = _connectedGamepads.value.isNotEmpty(),
        )

    /**
     * A UI do jogo está capturando o gamepad físico (drawer aberto ou
     * diálogo de entrada de nome aberto): os eventos vão para a UI
     * (navegação/voltar) em vez do guest. O [GameScreen] mantém este
     * valor; o [MainActivity] lê em [GamepadInput.routeToGuest].
     */
    private val _gamepadUiCapture = MutableStateFlow(false)
    val gamepadUiCapture: StateFlow<Boolean> = _gamepadUiCapture.asStateFlow()

    fun setGamepadUiCapture(active: Boolean) {
        _gamepadUiCapture.value = active
    }

    /** Re-escaneia os gamepads físicos (chamado ao conectar/desconectar). */
    fun refreshGamepads() {
        val previous = _connectedGamepads.value
        val next = gamepadScanner()
        _connectedGamepads.value = next
        // Um botão segurado na hora da desconexão nunca recebe o key-up:
        // sem isto o guest ficava com o botão preso até o próximo toque.
        val lost = previous.map { it.id }.toSet() - next.map { it.id }.toSet()
        if (lost.isNotEmpty() && gameSession.state is GameRuntimeState.Running) {
            releaseGamepadInputs()
        }
        // O controle ativo sumiu: volta ao automático em vez de ficar
        // apontando para um id que não existe mais.
        val active = settings.value.physicalGamepadActiveId
        if (active != -1 && next.none { it.id == active }) {
            viewModelScope.launch { settingsRepo.setActiveGamepadId(-1) }
        }
    }

    /**
     * Solta todos os botões e zera os analógicos do gamepad no guest
     * (desconexão com botão segurado, ou troca de controle ativo).
     */
    fun releaseGamepadInputs() {
        for (control in GamepadInput.ALL_CONTROLS) {
            sendGamepadInput(control, false)
        }
        sendGamepadAxis(EmuInput.STICK_LEFT, 0f, 0f)
        sendGamepadAxis(EmuInput.STICK_RIGHT, 0f, 0f)
    }

    /**
     * Controle físico ativo quando há mais de um (-1 = automático).
     * Trocar solta os botões do anterior para não deixar nada preso.
     */
    fun setActiveGamepad(deviceId: Int) {
        if (deviceId == settings.value.physicalGamepadActiveId) return
        if (deviceId != -1 && _connectedGamepads.value.none { it.id == deviceId }) return
        if (gameSession.state is GameRuntimeState.Running) releaseGamepadInputs()
        viewModelScope.launch { settingsRepo.setActiveGamepadId(deviceId) }
    }

    /**
     * Mapeamento do controle físico (botões/eixos → ações do guest).
     * Vincular um botão a uma ação tira o mesmo botão físico de outra
     * ação; o padrão é o mapeamento de hoje.
     */
    fun setPhysicalGamepadButton(control: Int, keyCode: Int) {
        viewModelScope.launch {
            settingsRepo.setPhysicalGamepadMapping(
                settings.value.physicalGamepadMapping.withButton(control, keyCode),
            )
        }
    }

    /** Volta o mapeamento do controle físico ao padrão de hoje. */
    fun resetPhysicalGamepadMapping() {
        viewModelScope.launch {
            settingsRepo.setPhysicalGamepadMapping(PhysicalGamepadMapping.default())
        }
    }

    // --- Teste de entrada e captura (tela de controle físico) -------------
    //
    // A tela liga a sonda ao entrar e desliga ao sair: o [MainActivity]
    // relata cada tecla/eixo do controle físico em [lastProbeEvent], e a
    // captura de eixo completa o vínculo quando o usuário move um eixo.
    // Fora da tela nada disso acontece — o caminho do jogo não muda.

    /** A sonda de entrada está ligada (tela de controle físico aberta). */
    private val _gamepadProbeActive = MutableStateFlow(false)
    val gamepadProbeActive: StateFlow<Boolean> = _gamepadProbeActive.asStateFlow()

    /** Última entrada física observada com a sonda ligada, ou `null`. */
    private val _lastProbeEvent = MutableStateFlow<GamepadProbeEvent?>(null)
    val lastProbeEvent: StateFlow<GamepadProbeEvent?> = _lastProbeEvent.asStateFlow()

    /**
     * Captura de eixo em andamento: (analógico, índice) — 0 = X, 1 = Y —
     * ou `null` quando não há captura. A captura de botão é local da tela
     * (onPreviewKeyEvent); a de eixo passa pelo [MainActivity], que vê o
     * MotionEvent antes da View.
     */
    private val _axisCaptureTarget = MutableStateFlow<Pair<Int, Int>?>(null)
    val axisCaptureTarget: StateFlow<Pair<Int, Int>?> = _axisCaptureTarget.asStateFlow()

    fun setGamepadProbeActive(active: Boolean) {
        _gamepadProbeActive.value = active
        if (!active) _axisCaptureTarget.value = null
    }

    fun reportGamepadProbeEvent(event: GamepadProbeEvent) {
        if (_gamepadProbeActive.value) _lastProbeEvent.value = event
    }

    fun startAxisCapture(stick: Int, axisIndex: Int) {
        _axisCaptureTarget.value = stick to axisIndex
    }

    fun cancelAxisCapture() {
        _axisCaptureTarget.value = null
    }

    /** Completa a captura de eixo com o eixo que o usuário moveu. */
    fun completeAxisCapture(axis: Int) {
        val target = _axisCaptureTarget.value ?: return
        _axisCaptureTarget.value = null
        viewModelScope.launch {
            settingsRepo.setPhysicalGamepadMapping(
                settings.value.physicalGamepadMapping
                    .withStickAxis(target.first, target.second, axis),
            )
        }
    }

    /** Pedido de cancelamento da instalação em andamento. */
    private val installCancelled = AtomicBoolean(false)

    /** Pasta da biblioteca como caminho POSIX, ou `null` se não mapear. */
    private fun libraryRootFile(): File? {
        val uri = settings.value.gameFolderUri?.toUri() ?: return null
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
            runCatching { settingsRepo.migrateControlProfilesIfNeeded() }
                .onFailure { LogStore.log("settings", "migração de perfis falhou: ${it.message}") }
            val current = settings.first()
            // Biblioteca de drivers Turnip: migra o driver único antigo
            // (filesDir/turnip-driver) para filesDir/turnip-drivers/<id>/ e
            // carrega a lista para a tela Vídeo.
            val app = getApplication<Application>()
            val migratedDriver = withContext(Dispatchers.IO) {
                TurnipDriver.migrateLegacy(app, current.customDriverPath, current.customDriverName)
            }
            if (migratedDriver != null) {
                settingsRepo.setCustomDriver(
                    migratedDriver.soPath,
                    migratedDriver.displayName,
                    migratedDriver.id,
                )
            }
            val driversNow = withContext(Dispatchers.IO) { TurnipDriver.list(app) }
            if (migratedDriver == null && current.customDriverPath != null && current.customDriverId == null) {
                val match = driversNow.firstOrNull { it.soPath == current.customDriverPath }
                if (match != null) {
                    settingsRepo.setCustomDriver(match.soPath, match.displayName, match.id)
                }
            }
            installedDrivers = withContext(Dispatchers.IO) { TurnipDriver.list(app) }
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
                libraryRepo.refresh(uri.toUri(), current.exeOverrides)
            }
        }
    }

    fun selectGame(game: GameEntry) {
        selectedGame = game
        viewModelScope.launch { settingsRepo.addRecentGame(game.key) }
    }

    /** Seleciona o perfil de controles que o editor vai mostrar. */
    fun selectControlProfile(profile: ControlProfile?) {
        selectedControlProfile = profile
    }

    fun refreshLibrary() {
        val current = settings.value
        viewModelScope.launch {
            val uri = current.gameFolderUri?.toUri()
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

    fun setAspectRatio(mode: AspectRatioMode) {
        viewModelScope.launch {
            settingsRepo.setAspectRatio(mode)
            LogStore.log("settings", "aspect_ratio=${mode.id}")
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

    // ---- Conversão CUE/BIN → ISO ----

    /** Estado da conversão CUE/BIN → ISO (ver [ConvertState]). */
    var convertState: ConvertState by mutableStateOf(ConvertState.Idle)
        private set

    /** A capa escolhida ainda está sendo redimensionada (o botão Converter espera). */
    var convertCoverResizing: Boolean by mutableStateOf(false)
        private set

    /** Pedido de cancelamento da conversão em andamento. */
    private val convertCancelled = AtomicBoolean(false)

    /**
     * Última edição confirmada para conversão (nome/capa/saída). O
     * "Tentar de novo" da tela de falha restaura esta edição em vez de
     * recomeçar do zero — sem ela, o nome e a capa escolhidos se perdiam.
     */
    private var lastConvertEditing: ConvertState.Editing? = null

    /**
     * JPEG da capa escolhida (já redimensionado para ≤512px). Fica fora do
     * estado porque ByteArray não tem equals estrutural (o data class do
     * estado compararia por identidade).
     */
    private var convertCoverJpeg: ByteArray? = null

    /**
     * Começa a conversão de [item] (BIN/CUE ou ISO solto) para `.iso`:
     * resolve a origem e abre a tela de edição (nome/capa). Em falha
     * (ex.: pasta sem caminho POSIX, `.cue` sumiu), [convertState] vira
     * [ConvertState.Failed] com a mensagem.
     */
    fun requestConvert(item: InstallableGame) {
        if (item.kind != InstallKind.BIN_CUE && item.kind != InstallKind.ISO) return
        convertCancelled.set(false)
        convertCoverJpeg = null
        convertCoverResizing = false
        lastConvertEditing = null
        val root = libraryRootFile()
        if (root == null) {
            convertState = ConvertState.Failed(
                item,
                "não consegui mapear a pasta da biblioteca para um caminho " +
                    "de arquivo (é preciso conceder o acesso a todos os arquivos).",
            )
            return
        }
        val source = File(root, item.relativePath.replace('/', File.separatorChar))
        if (!source.isFile) {
            convertState = ConvertState.Failed(item, "o arquivo ${item.relativePath} não foi encontrado.")
            return
        }
        val cueFile = if (item.kind == InstallKind.BIN_CUE) {
            runCatching { IsoConverter.cueFileFor(source) }.getOrElse { error ->
                convertState = ConvertState.Failed(item, error.message ?: "falha desconhecida")
                return
            }
        } else {
            null
        }
        val outputIso = IsoConverter.uniqueOutputFile(source.parentFile ?: root, item.name)
        convertState = ConvertState.Editing(
            item = item,
            sourceFile = source,
            cueFile = cueFile,
            detectedName = item.name,
            gameName = item.name,
            coverUri = null,
            outputIso = outputIso,
            error = null,
        )
        LogStore.log("convert", "preparando ${item.name} de ${source.name}")
    }

    /** Troca o nome do jogo na conversão (o arquivo de saída acompanha). */
    fun setConvertName(name: String) {
        val editing = convertState as? ConvertState.Editing ?: return
        val dir = editing.outputIso.parentFile
        val output = if (dir != null && name.isNotBlank()) {
            IsoConverter.uniqueOutputFile(dir, name)
        } else {
            editing.outputIso
        }
        convertState = editing.copy(gameName = name, outputIso = output)
    }

    /**
     * Escolhe a capa da conversão (URI da galeria). Redimensiona para JPEG
     * ≤512px fora da main thread; em falha, [ConvertState.Editing.error]
     * recebe a mensagem e a capa é descartada. `null` remove a capa.
     */
    fun setConvertCover(uri: Uri?) {
        val editing = convertState as? ConvertState.Editing ?: return
        if (uri == null) {
            convertCoverJpeg = null
            convertCoverResizing = false
            convertState = editing.copy(coverUri = null, error = null)
            return
        }
        convertCoverResizing = true
        viewModelScope.launch(Dispatchers.IO) {
            val jpeg = resizeCoverToJpeg(uri)
            val current = convertState as? ConvertState.Editing
            if (current == null || current.item != editing.item) {
                convertCoverResizing = false
                return@launch
            }
            if (jpeg == null) {
                convertCoverJpeg = null
                convertCoverResizing = false
                convertState = current.copy(coverUri = null, error = "não consegui ler essa imagem como capa.")
                LogStore.log("convert", "capa inválida: $uri")
            } else {
                convertCoverJpeg = jpeg
                convertCoverResizing = false
                convertState = current.copy(coverUri = uri, error = null)
                LogStore.log("convert", "capa pronta: ${jpeg.size} bytes")
            }
        }
    }

    /**
     * Confirma a conversão (a partir de [ConvertState.Editing]): converte
     * com progresso e, no fim, re-varre a biblioteca para o jogo aparecer
     * com capa e nome. O cancelamento ([cancelConvert]) apaga o ISO parcial.
     */
    fun confirmConvert() {
        val editing = convertState as? ConvertState.Editing ?: return
        if (editing.gameName.isBlank()) {
            convertState = editing.copy(error = "o nome do jogo não pode ficar vazio.")
            return
        }
        val item = editing.item
        val request = IsoConverter.ConvertRequest(
            sourceFile = editing.sourceFile,
            cueFile = editing.cueFile,
            gameName = editing.gameName.trim(),
            coverJpeg = convertCoverJpeg,
            outputIso = editing.outputIso,
        )
        convertCancelled.set(false)
        lastConvertEditing = editing
        viewModelScope.launch(Dispatchers.IO) {
            // Temporários (CAB extraído) na mesma pasta do destino — mesmo
            // filesystem e espaço garantido (o armazenamento interno pode
            // ser pequeno para um CAB de 300 MB).
            val converter = IsoConverter(
                editing.outputIso.parentFile ?: getApplication<Application>().cacheDir,
            )
            runCatching {
                converter.convert(
                    request,
                    onProgress = { progress ->
                        convertState = ConvertState.Running(item, progress)
                    },
                    isCancelled = { convertCancelled.get() },
                )
            }.onSuccess { result ->
                lastConvertEditing = null
                convertState = ConvertState.Done(item, result.outputIso)
                LogStore.log(
                    "convert",
                    "convertido ${item.name} -> ${result.outputIso.name} (${result.gameFiles} arquivos)",
                )
                refreshLibrary()
            }.onFailure { error ->
                if (convertCancelled.get()) {
                    lastConvertEditing = null
                    convertState = ConvertState.Idle
                    LogStore.log("convert", "conversão cancelada pelo usuário")
                } else {
                    convertState = ConvertState.Failed(item, error.message ?: "falha desconhecida")
                    LogStore.log("convert", "conversão falhou: ${error.message}")
                }
            }
        }
    }

    /** Pede o cancelamento da conversão em andamento (apaga o ISO parcial). */
    fun cancelConvert() {
        convertCancelled.set(true)
    }

    /**
     * Tenta a conversão de novo após uma falha, com a mesma edição (nome,
     * capa e arquivo de saída) — o ISO parcial já foi apagado pelo
     * conversor. Sem edição guardada, recomeça do pedido original.
     */
    fun retryConvert() {
        val failed = convertState as? ConvertState.Failed ?: return
        val snapshot = lastConvertEditing?.takeIf { it.item == failed.item }
        if (snapshot != null) {
            convertState = snapshot.copy(error = null)
            confirmConvert()
        } else if (failed.item != null) {
            requestConvert(failed.item)
        }
    }

    /** Fecha o diálogo/estado de conversão (após concluir, falhar ou cancelar). */
    fun dismissConvertState() {
        convertState = ConvertState.Idle
        convertCoverJpeg = null
        convertCoverResizing = false
        lastConvertEditing = null
    }

    /**
     * Redimensiona a imagem da [uri] para JPEG ≤512px (lado maior),
     * qualidade 85 — o formato da capa embutida no ISO. Decodifica com
     * inSampleSize para não estourar a memória com foto grande da galeria.
     * `null` se a imagem não decodificar.
     */
    private fun resizeCoverToJpeg(uri: Uri): ByteArray? {
        val resolver = getApplication<Application>().contentResolver
        return try {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            resolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, bounds) }
            val (w, h) = bounds.outWidth to bounds.outHeight
            if (w <= 0 || h <= 0) return null
            var sample = 1
            while (maxOf(w, h) / sample > MAX_COVER_SIDE * 2) sample *= 2
            val opts = BitmapFactory.Options().apply { inSampleSize = sample }
            val decoded = resolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, opts) }
                ?: return null
            val scale = (MAX_COVER_SIDE.toFloat() / maxOf(decoded.width, decoded.height)).coerceAtMost(1f)
            val scaled = if (scale < 1f) {
                Bitmap.createScaledBitmap(
                    decoded,
                    (decoded.width * scale).toInt().coerceAtLeast(1),
                    (decoded.height * scale).toInt().coerceAtLeast(1),
                    true,
                )
            } else {
                decoded
            }
            val out = ByteArrayOutputStream()
            val ok = scaled.compress(Bitmap.CompressFormat.JPEG, 85, out)
            if (decoded !== scaled) decoded.recycle()
            scaled.recycle()
            if (!ok) null else out.toByteArray()
        } catch (_: Exception) {
            null
        }
    }

    /**
     * Importa um driver Vulkan Turnip a partir de um zip AdrenoTools (ou
     * `.so` avulso) em [uri], adicionando-o à biblioteca sem apagar os já
     * instalados. O novo driver é selecionado automaticamente; a escolha
     * vale no próximo início do jogo. Em falha, [driverInstallError] recebe
     * a mensagem (a UI mostra) e nada muda.
     */
    fun installTurnipDriver(uri: Uri) {
        if (driverInstallInProgress) return
        driverInstallError = null
        driverInstallInProgress = true
        viewModelScope.launch {
            val app = getApplication<Application>()
            val result = withContext(Dispatchers.IO) { TurnipDriver.install(app, uri) }
            driverInstallInProgress = false
            result.onSuccess { installed ->
                installedDrivers = withContext(Dispatchers.IO) { TurnipDriver.list(app) }
                settingsRepo.setCustomDriver(installed.soPath, installed.displayName, installed.id)
                LogStore.log("driver", "Turnip instalado e selecionado: ${installed.displayName}")
            }.onFailure { error ->
                driverInstallError = error.message ?: "falha desconhecida"
                LogStore.log("driver", "instalação falhou: ${error.message}")
            }
        }
    }

    /** Seleciona um driver da biblioteca; `null` = driver Vulkan do sistema. */
    fun selectTurnipDriver(id: String?) {
        viewModelScope.launch {
            driverInstallError = null
            if (id == null) {
                settingsRepo.clearCustomDriver()
                LogStore.log("driver", "driver do sistema selecionado")
                return@launch
            }
            val app = getApplication<Application>()
            val driver = installedDrivers.firstOrNull { it.id == id }
                ?: withContext(Dispatchers.IO) {
                    TurnipDriver.list(app).firstOrNull { it.id == id }
                }
            if (driver == null) {
                driverInstallError = "driver não encontrado na biblioteca"
                return@launch
            }
            settingsRepo.setCustomDriver(driver.soPath, driver.displayName, driver.id)
            LogStore.log("driver", "driver selecionado: ${driver.displayName} (${driver.soPath})")
        }
    }

    /** Remove um driver da biblioteca; se era o ativo, volta ao sistema. */
    fun deleteTurnipDriver(id: String) {
        if (driverInstallInProgress) return
        viewModelScope.launch {
            driverInstallError = null
            val app = getApplication<Application>()
            val current = settings.value
            val wasSelected = current.customDriverId == id ||
                installedDrivers.firstOrNull { it.id == id }?.soPath?.let { it == current.customDriverPath } == true
            withContext(Dispatchers.IO) { TurnipDriver.delete(app, id) }
            installedDrivers = withContext(Dispatchers.IO) { TurnipDriver.list(app) }
            if (wasSelected) {
                settingsRepo.clearCustomDriver()
                LogStore.log("driver", "driver ativo removido; voltando ao driver do sistema")
            }
            LogStore.log("driver", "driver removido da biblioteca: $id")
        }
    }

    /** Compatibilidade: volta ao driver Vulkan do sistema. */
    fun clearCustomDriver() = selectTurnipDriver(null)

    /** Recarrega a biblioteca de drivers do disco. */
    fun refreshDrivers() {
        viewModelScope.launch {
            installedDrivers = withContext(Dispatchers.IO) {
                TurnipDriver.list(getApplication())
            }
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

    /** Modo do overlay de controles (gamepad ou teclado virtual), global. */
    fun setControlMode(mode: ControlMode) {
        viewModelScope.launch { settingsRepo.setControlMode(mode) }
    }

    /** Modo de saída do gamepad virtual (DirectInput real), global. */
    fun setPadOutputMode(mode: PadOutputMode) {
        viewModelScope.launch { settingsRepo.setPadOutputMode(mode) }
    }

    /** Como o toque move o cursor no modo mouse por toque, global. */
    fun setTouchMouseMode(mode: TouchMouseMode) {
        viewModelScope.launch { settingsRepo.setTouchMouseMode(mode) }
    }

    /** Sensibilidade do mouse por toque (multiplicador do delta), global. */
    fun setTouchMouseSensitivity(value: Float) {
        viewModelScope.launch { settingsRepo.setTouchMouseSensitivity(value) }
    }

    /** Aceleração do mouse por toque (0 = desligada), global. */
    fun setTouchMouseAcceleration(value: Float) {
        viewModelScope.launch { settingsRepo.setTouchMouseAcceleration(value) }
    }

    /** Botões esquerdo/direito na tela no modo mouse, global. */
    fun setTouchMouseButtons(enabled: Boolean) {
        viewModelScope.launch { settingsRepo.setTouchMouseButtons(enabled) }
    }

    /**
     * Mouse por toque (JNI): movimento RELATIVO do trackpad, já em micks
     * do guest (o engine aplicou sensibilidade/aceleração/escala).
     */
    fun sendTouchMouseMove(dx: Int, dy: Int) {
        runCatching { NativeBridge.nativeMouseMove(dx, dy) }
    }

    /** Mouse por toque (JNI): posição ABSOLUTA em coords do guest. */
    fun sendTouchMouseAbs(x: Int, y: Int) {
        runCatching { NativeBridge.nativeMouse(x, y, 0) }
    }

    /** Mouse por toque (JNI): botão (0 = esquerdo, 1 = direito) pressionado/solto. */
    fun sendTouchMouseButton(index: Int, pressed: Boolean) {
        runCatching { NativeBridge.nativeMouseButton(index, pressed) }
    }

    /** Mouse por toque (JNI): roda em entalhes (positivo = para frente). */
    fun sendTouchMouseWheel(notches: Int) {
        runCatching { NativeBridge.nativeMouseWheel(notches) }
    }

    /** Mapeamento do analógico esquerdo para teclas, global. */
    fun setLeftStickKeys(map: StickKeyMap) {
        viewModelScope.launch { settingsRepo.setLeftStickKeys(map) }
    }

    /** Layout do teclado virtual, global (`null` = padrão). */
    fun setKeyboardLayout(layout: KeyboardLayout?) {
        viewModelScope.launch { settingsRepo.setKeyboardLayout(layout) }
    }

    /** Layout do gamepad, global (`null` = overlay como hoje). */
    fun setGamepadLayout(layout: GamepadLayout?) {
        viewModelScope.launch { settingsRepo.setGamepadLayout(layout) }
    }

    // ---- Perfis de controles (ver data/ControlProfiles.kt) ----
    //
    // A lista vem do DataStore (ver SettingsRepository): a migração do
    // init garante os padrões (um por modo) na lista. As mutações são
    // funções puras sobre a lista (testadas em unidade); aqui só persiste
    // o resultado. O overlay ainda lê KeyboardLayout/GamepadLayout — a
    // frente 4 liga o perfil ativo ao overlay; esta frente só gerencia a
    // lista e o ativo.

    /** Perfis de controles (o padrão embutido sempre presente). */
    val controlProfiles: StateFlow<List<ControlProfile>> = settings
        .map { it.controlProfiles }
        .stateIn(
            scope = viewModelScope,
            started = SharingStarted.Eagerly,
            initialValue = listOf(defaultProfileFor(ControlMode.GAMEPAD)),
        )

    /**
     * Perfil ativo para um jogo (`null` = nenhum jogo selecionado, vale o
     * global): 1º o ativo por jogo, 2º o ativo global do modo efetivo,
     * 3º o padrão. Um fluxo novo por chamada — a tela guarda o do jogo
     * selecionado enquanto estiver aberta.
     */
    fun activeProfileFor(gameKey: String?): StateFlow<ControlProfile?> =
        settings
            .map { current ->
                val mode = current.gameOverrides[gameKey]?.controlMode
                    ?: current.controlMode
                resolveActiveProfile(
                    profiles = current.controlProfiles,
                    activeByMode = current.activeControlProfileByMode,
                    perGame = current.controlProfileByGame,
                    mode = mode,
                    gameKey = gameKey,
                )
            }
            .stateIn(
                scope = viewModelScope,
                started = SharingStarted.Eagerly,
                initialValue = null,
            )

    /**
     * Cria um perfil: nome + modo + elementos copiados de [source] (ou
     * vazios, quando `null` = "a partir do padrão"). Nome em branco não
     * cria nada. O perfil criado não vira ativo sozinho.
     */
    fun createProfile(name: String, mode: ControlMode, source: ControlProfile?) {
        val clean = name.trim()
        if (clean.isEmpty()) return
        viewModelScope.launch {
            val current = controlProfiles.value
            val profile = ControlProfile(
                id = newProfileId(),
                name = uniqueProfileName(current, clean),
                mode = mode,
                elements = source?.elements.orEmpty(),
                cursorSpeed = source?.cursorSpeed ?: 1f,
            )
            settingsRepo.saveControlProfile(profile)
            LogStore.log("profiles", "criado ${profile.name} (${mode.id})")
        }
    }

    /** Duplica um perfil (novo id, nome com " (cópia)"). */
    fun duplicateProfile(profileId: String) {
        viewModelScope.launch {
            val updated = duplicateProfileIn(controlProfiles.value, profileId)
                ?: return@launch
            updated.lastOrNull()?.let { settingsRepo.saveControlProfile(it) }
            LogStore.log("profiles", "duplicado $profileId")
        }
    }

    /** Renomeia um perfil (nome em branco não muda nada). */
    fun renameProfile(profileId: String, name: String) {
        viewModelScope.launch {
            val updated = renameProfileIn(controlProfiles.value, profileId, name)
            updated.firstOrNull { it.id == profileId }
                ?.let { settingsRepo.saveControlProfile(it) }
        }
    }

    /**
     * Apaga um perfil. Apagar o ativo (por jogo ou global) volta ao
     * padrão — as referências caem junto com a lista, numa só escrita.
     * O padrão não é apagado.
     */
    fun deleteProfile(profileId: String) {
        if (isDefaultControlProfileId(profileId)) return
        viewModelScope.launch {
            val current = settings.value
            val updated = deleteProfileIn(current.controlProfiles, profileId)
            if (updated.size == current.controlProfiles.size) return@launch
            // O delete apaga o perfil e as referências a ele (ativo global
            // e por jogo) numa só escrita.
            settingsRepo.deleteControlProfile(profileId)
            LogStore.log("profiles", "apagado $profileId")
        }
    }

    /**
     * Importa um perfil do JSON de [encodeControlProfile] (o arquivo que
     * o exportar gera). `false` = JSON inválido, nada muda. Id em colisão
     * ganha id novo; nome repetido ganha " (cópia)".
     */
    suspend fun importProfile(json: String): Boolean {
        // D6: validação estrita na entrada (tamanho, degradação de tipos
        // desconhecidos, clamps, migração v1→v2) — nunca lança.
        val imported = sanitizeImportedProfile(json) ?: return false
        val updated = importProfileInto(controlProfiles.value, imported)
        updated.lastOrNull()?.let { settingsRepo.saveControlProfile(it) }
        LogStore.log("profiles", "importado ${imported.name}")
        return true
    }

    /** Um perfil como JSON (o arquivo do exportar); `null` se não existe. */
    fun exportProfile(profileId: String): String? =
        controlProfiles.value.firstOrNull { it.id == profileId }
            ?.let(::exportProfileJson)

    /**
     * Define o perfil ativo: com [gameKey], vale só para esse jogo;
     * sem ele, vale como global do modo do perfil. Id desconhecido não
     * muda nada.
     */
    fun setActiveProfile(profileId: String, gameKey: String? = null) {
        viewModelScope.launch {
            val profile = controlProfiles.value.firstOrNull { it.id == profileId }
                ?: return@launch
            if (gameKey == null) {
                settingsRepo.setActiveControlProfile(profile.mode, profileId)
            } else {
                settingsRepo.setControlProfileForGame(gameKey, profileId)
            }
            LogStore.log(
                "profiles",
                "ativo ${profile.name} (${gameKey ?: "global"})",
            )
        }
    }

    /** Tira o ativo por jogo ([gameKey] volta ao ativo global do modo). */
    fun clearGameActiveProfile(gameKey: String) {
        viewModelScope.launch { settingsRepo.setControlProfileForGame(gameKey, null) }
    }

    /**
     * Persiste um perfil editado no editor (frente 3): o editor chama a
     * cada mudança discreta (soltar o arraste, nudge, adicionar, salvar o
     * elemento, restaurar o padrão) — não a cada frame do arraste.
     */
    fun saveControlProfile(profile: ControlProfile) {
        viewModelScope.launch { settingsRepo.saveControlProfile(profile) }
    }

    /** Override por jogo do modo de controles (`null` = usar o global). */
    fun setGameControlMode(game: GameEntry, mode: ControlMode?) {
        updateGameOverride(game) { it.copy(controlMode = mode) }
    }

    /** Override por jogo do mapeamento do analógico (`null` = usar o global). */
    fun setGameLeftStickKeys(game: GameEntry, map: StickKeyMap?) {
        updateGameOverride(game) { it.copy(leftStickKeys = map) }
    }

    /** Override por jogo do layout do teclado (`null` = usar o global). */
    fun setGameKeyboardLayout(game: GameEntry, layout: KeyboardLayout?) {
        updateGameOverride(game) { it.copy(keyboardLayout = layout) }
    }

    /** Override por jogo do layout do gamepad (`null` = usar o global). */
    fun setGameGamepadLayout(game: GameEntry, layout: GamepadLayout?) {
        updateGameOverride(game) { it.copy(gamepadLayout = layout) }
    }

    /**
     * Atualiza um campo do override por jogo, removendo a entrada quando
     * todos os campos voltam a `null` (o mesmo padrão das outras telas de
     * override: o override vazio some do DataStore).
     */
    private fun updateGameOverride(game: GameEntry, transform: (GameOverrides) -> GameOverrides) {
        viewModelScope.launch {
            val current = settings.value.gameOverrides[game.key] ?: GameOverrides()
            val updated = transform(current)
            settingsRepo.setGameOverride(game.key, updated)
            LogStore.log("settings", "override ${game.key}: $updated")
        }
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
        // Release sempre atravessa o portão: sem isso, soltar um botão
        // com os controles desligados era engolido e a tecla ficava presa.
        if (!settings.value.touchControlsEnabled && pressed) return
        runCatching { NativeBridge.nativeInput(control, pressed) }
    }

    fun sendTouchAxis(stick: Int, x: Float, y: Float) {
        if (!settings.value.touchControlsEnabled) {
            runCatching { NativeBridge.nativeAxis(stick, 0f, 0f) }
            return
        }
        runCatching { NativeBridge.nativeAxis(stick, x, y) }
    }

    /**
     * Tecla do teclado virtual (scan-code DirectInput, ex. `0x11` = DIK_W):
     * vai para o estado de 256 bytes do `emu-input`, que o guest lê via
     * `GetDeviceState` do teclado. Mesmo portão dos controles de toque.
     */
    fun sendKey(dik: Int, pressed: Boolean) {
        if (!settings.value.touchControlsEnabled && pressed) return
        if (dik !in 0..255) return
        runCatching { NativeBridge.nativeKey(dik, pressed) }
    }

    /**
     * Tecla sintética da digitação de nome (IME): ignora o portão de
     * controles de toque de propósito — é ação explícita do usuário no
     * diálogo, não o overlay. Releases seguem o mesmo caminho.
     */
    fun sendInjectedKey(dik: Int, pressed: Boolean) {
        if (dik !in 0..255) return
        runCatching { NativeBridge.nativeKey(dik, pressed) }
    }

    fun sendGamepadInput(control: Int, pressed: Boolean) {
        if (!settings.value.gamepadEnabled && pressed) return
        runCatching { NativeBridge.nativeInput(control, pressed) }
    }

    fun sendGamepadAxis(stick: Int, x: Float, y: Float) {
        if (!settings.value.gamepadEnabled) {
            runCatching { NativeBridge.nativeAxis(stick, 0f, 0f) }
            return
        }
        runCatching { NativeBridge.nativeAxis(stick, x, y) }
    }

    override fun onCleared() {
        gameSession.stop()
    }

    companion object {
        /** Lado maior máximo da capa embutida no ISO (ver [IsoMetadata]). */
        private const val MAX_COVER_SIDE = 512
    }
}
