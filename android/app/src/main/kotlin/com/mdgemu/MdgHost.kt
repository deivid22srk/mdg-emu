package com.mdgemu

import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.VibrationEffect
import android.os.Vibrator
import com.mdgemu.PigeonApi.DeviceDto
import com.mdgemu.PigeonApi.InstallProgressDto
import com.mdgemu.PigeonApi.LayoutsDto
import com.mdgemu.PigeonApi.LibraryDto
import com.mdgemu.PigeonApi.MdgFlutterApi
import com.mdgemu.PigeonApi.MdgHostApi
import com.mdgemu.PigeonApi.NativeConfigDto
import com.mdgemu.PigeonApi.ProfilesDto
import com.mdgemu.PigeonApi.ProbeDto
import com.mdgemu.PigeonApi.ProfileDto
import com.mdgemu.PigeonApi.DriverResultDto
import com.mdgemu.PigeonApi.ConvertStateDto
import com.mdgemu.PigeonApi.GameEntryDto
import com.mdgemu.PigeonApi.InstallableDto
import com.mdgemu.PigeonApi.SessionDto
import com.mdgemu.PigeonApi.StatsDto
import com.mdgemu.data.AppSettings
import com.mdgemu.data.ControlMode
import com.mdgemu.data.ControlProfile
import com.mdgemu.data.CpuMode
import com.mdgemu.data.EffectiveSettings
import com.mdgemu.data.GameOverrides
import com.mdgemu.data.LibraryError
import com.mdgemu.data.LibraryState
import com.mdgemu.data.LogStore
import com.mdgemu.data.PhysicalGamepadMapping
import com.mdgemu.data.Resolution
import com.mdgemu.data.SettingsRepository
import com.mdgemu.data.StickKeyMap
import com.mdgemu.data.ThemeMode
import com.mdgemu.data.TouchMouseMode
import com.mdgemu.data.decodeControlProfile
import com.mdgemu.data.defaultCmdlineArgs
import com.mdgemu.data.encodeControlProfile
import com.mdgemu.data.encodeGamepadLayout
import com.mdgemu.data.encodeKeyboardLayout
import com.mdgemu.data.gameOverridesFromJson
import com.mdgemu.install.InstallKind
import com.mdgemu.data.toSettingsJson
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** Ações que exigem uma Activity (pickers SAF, permissão, orientação). */
interface MdgHostActivity {
    fun openFolderPicker()
    fun openDriverPicker()
    fun openCoverPicker()
    fun openProfileImport()
    fun openProfileExport(profileId: String)
    fun openAllFilesAccess()
    fun applyGameMode(active: Boolean)
    fun applyEditorMode(active: Boolean)
    fun hapticTick()
}

/**
 * Implementação Kotlin da ponte Pigeon: a UI Flutter fala só com esta classe;
 * o domínio (scanner, instalador, conversor, driver, sessão, entrada) fica
 * nas classes originais do app, agora sem dependência de Compose.
 */
class MdgHost(private val context: Context) : MdgHostApi() {

    /** API de eventos para o Dart (injetada quando o engine sobe). */
    var flutterApi: MdgFlutterApi? = null

    /** Activity dona dos pickers; set/clear pelo ciclo do FlutterEngine. */
    var hostActivity: MdgHostActivity? = null

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val settingsRepo = SettingsRepository(context)
    private val libraryRepo = GameLibraryRepository(context)
    val gameSession = GameSession(context)

    private val settingsCache = MutableStateFlow(AppSettings())
    private var libraryState: LibraryState = LibraryState.Idle
    var selectedGame: GameEntry? = null
        private set
    private var selectedProfile: ControlProfile? = null

    private val _connectedGamepads = MutableStateFlow(PhysicalGamepad.scanDevices())
    val connectedGamepads: StateFlow<List<PhysicalGamepad.Info>> = _connectedGamepads.asStateFlow()

    private val _gamepadUiCapture = MutableStateFlow(false)
    private val _gamepadProbeActive = MutableStateFlow(false)
    private val _lastProbeEvent = MutableStateFlow<ProbeDto?>(null)
    private val _axisCaptureTarget = MutableStateFlow<Pair<Int, Int>?>(null)

    private var pendingExportProfileId: String? = null
    private val installCancelled = AtomicBoolean(false)
    private val convertCancelled = AtomicBoolean(false)
    private var installState: InstallProgressDto = idleInstall()
    private var convertState: ConvertStateDto = idleConvert()
    private var convertEditing: ConvertEditingState? = null
    private var convertCoverJpeg: ByteArray? = null
    private var lastConvertEditing: ConvertEditingState? = null

    /** Estado interno da edição de conversão (nome/capa/saída). */
    private data class ConvertEditingState(
        val item: com.mdgemu.install.InstallableGame,
        val sourceFile: File,
        val cueFile: File?,
        val detectedName: String,
        val gameName: String,
        val outputIso: File,
        val hasCover: Boolean = false,
    )

    init {
        LogStore.log("app", "host iniciado; nativo=${if (NativeBridge.isAvailable) "ok" else "ausente"}")
        if (NativeBridge.isAvailable) {
            runCatching { NativeBridge.nativeVersion() }
                .onSuccess { LogStore.log("native", it) }
        }
        gameSession.onState = { state -> postMain { pushSession(state) } }
        gameSession.onStats = { stats ->
            postMain {
                flutterApi?.onStats(
                    StatsDto(
                        fps = stats.fps.toLong(),
                        instructions = stats.instructions,
                        frames = stats.frames,
                        jit = stats.mode == CpuMode.JIT,
                    ),
                )
            }
        }
        scope.launch {
            settingsRepo.migrateLegacyIfNeeded()
            settingsRepo.migrateGameKeysIfNeeded()
            settingsRepo.migrateControlProfilesIfNeeded()
            settingsRepo.settings.collect { settings ->
                settingsCache.value = settings
                postMain {
                    flutterApi?.onSettingsChanged(settings.toSettingsJson())
                }
            }
        }
        scope.launch {
            libraryRepo.state.collect { state ->
                libraryState = state
                postMain { flutterApi?.onLibraryChanged(state.toDto(context)) }
            }
        }
        scope.launch {
            val current = settingsRepo.settings.first()
            if (current.gameFolderUri != null && !GameFolder.hasAllFilesAccess(context)) {
                postMain { hostActivity?.openAllFilesAccess() }
            }
            current.gameFolderUri?.let { uri ->
                LogStore.log("library", "varrendo pasta inicial")
                libraryRepo.refresh(Uri.parse(uri), current.exeOverrides)
            }
        }
    }

    private fun postMain(block: () -> Unit) {
        scope.launch { block() }
    }

    fun dispose() {
        gameSession.stop()
        scope.cancel()
    }

    // ------------------------------------------------------------------
    // Preferências
    // ------------------------------------------------------------------

    override fun getSettings(): String = settingsCache.value.toSettingsJson()

    private fun editSettings(block: suspend (SettingsRepository) -> Unit) {
        scope.launch { block(settingsRepo) }
    }

    override fun setOnboardingDone(done: Boolean) = editSettings { it.setOnboardingDone(done) }
    override fun setThemeMode(mode: String) = editSettings { it.setThemeMode(ThemeMode.fromId(mode)) }
    override fun setLanguageTag(tag: String?) = editSettings { it.setLanguageTag(tag) }
    override fun setCpuMode(mode: String) = editSettings { it.setCpuMode(CpuMode.fromId(mode)) }
    override fun setFpsLimit(fps: Int) = editSettings { it.setFpsLimit(fps) }
    override fun setResolution(resolution: String) = editSettings { it.setResolution(Resolution.fromId(resolution)) }
    override fun setShowFps(value: Boolean) = editSettings { it.setShowFps(value) }
    override fun setTouchControlsEnabled(value: Boolean) = editSettings { it.setTouchControlsEnabled(value) }
    override fun setTouchOpacity(value: Double) = editSettings { it.setTouchOpacity(value.toFloat()) }
    override fun setTouchScale(value: Double) = editSettings { it.setTouchScale(value.toFloat()) }
    override fun setLeftHanded(value: Boolean) = editSettings { it.setLeftHanded(value) }
    override fun setHaptics(value: Boolean) = editSettings { it.setHaptics(value) }
    override fun setAnalogSticksEnabled(value: Boolean) = editSettings { it.setAnalogSticksEnabled(value) }

    override fun setGamepadEnabled(value: Boolean) = editSettings { it.setGamepadEnabled(value) }
    override fun setControlMode(mode: String) = editSettings { it.setControlMode(ControlMode.fromId(mode)) }
    override fun setTouchMouseMode(mode: String) = editSettings { it.setTouchMouseMode(TouchMouseMode.fromId(mode)) }
    override fun setTouchMouseSensitivity(value: Double) = editSettings { it.setTouchMouseSensitivity(value.toFloat()) }
    override fun setTouchMouseAcceleration(value: Double) = editSettings { it.setTouchMouseAcceleration(value.toFloat()) }
    override fun setTouchMouseButtons(value: Boolean) = editSettings { it.setTouchMouseButtons(value) }
    override fun setLeftStickKeys(map: String) = editSettings { it.setLeftStickKeys(StickKeyMap.fromId(map)) }
    override fun setKeyboardLayoutJson(json: String?) = editSettings {
        it.setKeyboardLayout(json?.let { raw -> com.mdgemu.data.decodeKeyboardLayout(raw).takeIf { l -> raw.isNotBlank() } })
    }

    override fun setGamepadLayoutJson(json: String?) = editSettings {
        it.setGamepadLayout(json?.let { raw -> com.mdgemu.data.decodeGamepadLayout(raw).takeIf { l -> raw.isNotBlank() } })
    }

    override fun resetBehavior() {
        editSettings { it.resetBehaviorToDefaults() }
        LogStore.log("settings", "padrões restaurados")
    }

    override fun toggleFavorite(gameKey: String) {
        editSettings { it.toggleFavorite(gameKey) }
        LogStore.log("library", "favorito $gameKey")
    }

    override fun setGameOverrideJson(gameKey: String, json: String?) {
        val override = gameOverridesFromJson(json)
        editSettings {
            if (override.isEmpty) {
                it.clearGameOverride(gameKey)
            } else {
                it.setGameOverride(gameKey, override)
            }
        }
    }

    override fun setExecutableOverride(gameKey: String, relativeExe: String) {
        editSettings { it.setExecutableOverride(gameKey, relativeExe) }
        LogStore.log("library", "executável $gameKey -> $relativeExe")
        refreshLibrary()
        selectedGame = selectedGame?.withExecutable(relativeExe)
    }

    // ------------------------------------------------------------------
    // Biblioteca e pastas
    // ------------------------------------------------------------------

    override fun scanLibrary() = refreshLibrary()

    private fun refreshLibrary() {
        val uri = settingsCache.value.gameFolderUri?.let(Uri::parse)
        LogStore.log("library", "refresh folder=${uri != null}")
        scope.launch { libraryRepo.refresh(uri, settingsCache.value.exeOverrides) }
    }

    override fun pickFolder() {
        hostActivity?.openFolderPicker() ?: error("sem activity")
    }

    /** Resultado do picker SAF (MainActivity). */
    fun onFolderPicked(uri: Uri?) {
        if (uri == null) {
            flutterApi?.onFolderPicked(null)
            return
        }
        hostActivity?.openAllFilesAccess()
        scope.launch {
            settingsRepo.setFolder(uri.toString())
            LogStore.log("library", "pasta escolhida: ${uri.lastPathSegment}")
            flutterApi?.onFolderPicked(uri.toString())
            libraryRepo.refresh(uri, settingsCache.value.exeOverrides)
        }
    }

    override fun addRecentFolder(uri: String) {
        // setFolder já mantém a lista de pastas recentes; o contrato mantém o
        // método para o Dart não precisar saber disso.
        LogStore.log("library", "pasta recente registrada: $uri")
    }

    override fun hasAllFilesAccess(): Boolean = GameFolder.hasAllFilesAccess(context)

    override fun ensureAllFilesAccess() {
        hostActivity?.openAllFilesAccess()
    }

    /** MainActivity relata a checagem ao voltar da tela de permissão. */
    fun pushAllFilesAccess(granted: Boolean) {
        flutterApi?.onAllFilesAccessChanged(granted)
    }

    // ------------------------------------------------------------------
    // Driver Turnip
    // ------------------------------------------------------------------

    override fun pickDriverZip() {
        hostActivity?.openDriverPicker() ?: flutterApi?.onDriverPicked(DriverResultDto(ok = false, error = "sem activity"))
    }

    /** Resultado do picker de zip (MainActivity). */
    fun onDriverZipPicked(uri: Uri?) {
        if (uri == null) {
            flutterApi?.onDriverPicked(DriverResultDto(ok = false))
            return
        }
        scope.launch(Dispatchers.IO) {
            val result = TurnipDriver.install(context, uri)
            result.onSuccess { installed ->
                settingsRepo.setCustomDriver(installed.soPath, installed.displayName)
                LogStore.log("driver", "Turnip instalado: ${installed.displayName}")
                postMain {
                    flutterApi?.onDriverPicked(DriverResultDto(ok = true, name = installed.displayName))
                    flutterApi?.onDriverError(null)
                }
            }.onFailure { error ->
                val message = error.message ?: "falha desconhecida"
                LogStore.log("driver", "instalação falhou: $message")
                postMain {
                    flutterApi?.onDriverPicked(DriverResultDto(ok = false, error = message))
                    flutterApi?.onDriverError(message)
                }
            }
        }
    }

    override fun clearCustomDriver() {
        scope.launch {
            TurnipDriver.clear(context)
            settingsRepo.clearCustomDriver()
            LogStore.log("driver", "driver personalizado removido; driver do sistema")
            postMain { flutterApi?.onDriverError(null) }
        }
    }

    // ------------------------------------------------------------------
    // Instalação de jogos
    // ------------------------------------------------------------------

    private fun libraryRootFile(): File? {
        val uri = settingsCache.value.gameFolderUri?.let(Uri::parse) ?: return null
        return GameFolder.treeUriToPath(uri)?.let(::File)
    }

    private fun installableByPath(relativePath: String): com.mdgemu.install.InstallableGame? =
        (libraryState as? LibraryState.Ready)?.installables?.firstOrNull { it.relativePath == relativePath }

    override fun requestInstall(relativePath: String) {
        val item = installableByPath(relativePath)
        if (item == null) {
            pushInstall(InstallProgressDto(state = "failed", itemName = relativePath, error = "arquivo não está mais na pasta"))
            return
        }
        installCancelled.set(false)
        pushInstall(InstallProgressDto(state = "estimating", itemName = item.name))
        scope.launch(Dispatchers.IO) {
            val root = libraryRootFile()
            if (root == null) {
                pushInstall(
                    InstallProgressDto(
                        state = "failed",
                        itemName = item.name,
                        error = "não consegui mapear a pasta da biblioteca para um caminho (é preciso conceder o acesso a todos os arquivos).",
                    ),
                )
                return@launch
            }
            runCatching { com.mdgemu.install.GameInstaller(root).estimate(item) }
                .onSuccess { estimate ->
                    LogStore.log(
                        "install",
                        "estimativa ${item.name}: jogo=${estimate.gameBytes} precisa=${estimate.needsBytes}",
                    )
                    pushInstall(
                        InstallProgressDto(
                            state = "confirming",
                            itemName = item.name,
                            estimateGameBytes = estimate.gameBytes,
                            estimateNeedsBytes = estimate.needsBytes,
                            estimateFreeBytes = estimate.freeBytes,
                            keepSource = installState.keepSource ?: true,
                        ),
                    )
                }
                .onFailure { error ->
                    LogStore.log("install", "estimativa falhou: ${error.message}")
                    pushInstall(InstallProgressDto(state = "failed", itemName = item.name, error = error.message))
                }
        }
    }

    override fun setInstallKeepSource(keep: Boolean) {
        pushInstall(installState.copy(keepSource = keep))
    }

    override fun confirmInstall() {
        val confirming = installState
        if (confirming.state != "confirming") return
        val item = installableByPath(confirming.itemName) ?: return
        val keepSource = confirming.keepSource ?: true
        installCancelled.set(false)
        scope.launch(Dispatchers.IO) {
            val root = libraryRootFile()
            if (root == null) {
                pushInstall(
                    InstallProgressDto(state = "failed", itemName = item.name, error = "a pasta da biblioteca não mapeia para um caminho de arquivo."),
                )
                return@launch
            }
            val installer = com.mdgemu.install.GameInstaller(root)
            runCatching {
                installer.install(
                    item,
                    keepSource,
                    onProgress = { progress ->
                        pushInstall(
                            InstallProgressDto(
                                state = "running",
                                itemName = item.name,
                                phase = progress.phase.name.lowercase(),
                                bytesDone = progress.writtenBytes,
                                bytesTotal = progress.totalBytes,
                                filesDone = progress.filesDone.toLong(),
                                filesTotal = progress.filesTotal.toLong(),
                                keepSource = keepSource,
                            ),
                        )
                    },
                    isCancelled = { installCancelled.get() },
                )
            }.onSuccess { dirName ->
                LogStore.log("install", "instalado ${item.name} em $dirName")
                pushInstall(InstallProgressDto(state = "done", itemName = item.name, resultDir = dirName))
                refreshLibrary()
            }.onFailure { error ->
                if (installCancelled.get()) {
                    pushInstall(idleInstall())
                    LogStore.log("install", "instalação cancelada pelo usuário")
                } else {
                    LogStore.log("install", "instalação falhou: ${error.message}")
                    pushInstall(InstallProgressDto(state = "failed", itemName = item.name, error = error.message))
                }
            }
        }
    }

    override fun cancelInstall() {
        installCancelled.set(true)
    }

    override fun dismissInstall() {
        pushInstall(idleInstall())
    }

    private fun pushInstall(dto: InstallProgressDto) {
        installState = dto
        postMain { flutterApi?.onInstallChanged(dto) }
    }

    private fun idleInstall() = InstallProgressDto(state = "idle", itemName = "")

    // ------------------------------------------------------------------
    // Conversão CUE/BIN → ISO
    // ------------------------------------------------------------------

    override fun requestConvert(relativePath: String) {
        val item = installableByPath(relativePath)
        if (item == null || (item.kind != InstallKind.BIN_CUE && item.kind != InstallKind.ISO)) {
            pushConvert(ConvertStateDto(state = "failed", error = "arquivo não está mais na pasta"))
            return
        }
        convertCancelled.set(false)
        convertCoverJpeg = null
        lastConvertEditing = null
        val root = libraryRootFile()
        if (root == null) {
            pushConvert(
                ConvertStateDto(
                    state = "failed",
                    error = "não consegui mapear a pasta da biblioteca para um caminho (é preciso conceder o acesso a todos os arquivos).",
                ),
            )
            return
        }
        val source = File(root, item.relativePath.replace('/', File.separatorChar))
        if (!source.isFile) {
            pushConvert(ConvertStateDto(state = "failed", error = "o arquivo ${item.relativePath} não foi encontrado."))
            return
        }
        val cueFile = if (item.kind == InstallKind.BIN_CUE) {
            runCatching { com.mdgemu.install.IsoConverter.cueFileFor(source) }.getOrElse { error ->
                pushConvert(ConvertStateDto(state = "failed", error = error.message))
                return
            }
        } else {
            null
        }
        val outputIso = com.mdgemu.install.IsoConverter.uniqueOutputFile(source.parentFile ?: root, item.name)
        convertEditing = ConvertEditingState(
            item = item,
            sourceFile = source,
            cueFile = cueFile,
            detectedName = item.name,
            gameName = item.name,
            outputIso = outputIso,
        )
        LogStore.log("convert", "preparando ${item.name} de ${source.name}")
        pushConvert(editingConvertDto())
    }

    private fun editingConvertDto(): ConvertStateDto {
        val editing = convertEditing ?: return idleConvert()
        return ConvertStateDto(
            state = "editing",
            sourceName = editing.sourceFile.name,
            detectedName = editing.detectedName,
            gameName = editing.gameName,
            outputName = editing.outputIso.name,
            hasCover = editing.hasCover,
            coverResizing = false,
            error = null,
        )
    }

    override fun setConvertName(name: String) {
        val editing = convertEditing ?: return
        val dir = editing.outputIso.parentFile
        val output = if (dir != null && name.isNotBlank()) {
            com.mdgemu.install.IsoConverter.uniqueOutputFile(dir, name)
        } else {
            editing.outputIso
        }
        convertEditing = editing.copy(gameName = name, outputIso = output)
        pushConvert(editingConvertDto())
    }

    override fun pickConvertCover() {
        hostActivity?.openCoverPicker() ?: error("sem activity")
    }

    /** Resultado do picker de capa (MainActivity); `null` remove. */
    fun onConvertCoverPicked(uri: Uri?) {
        val editing = convertEditing ?: return
        if (uri == null) {
            convertCoverJpeg = null
            convertEditing = editing.copy(hasCover = false)
            pushConvert(editingConvertDto().copy(hasCover = false))
            return
        }
        pushConvert(editingConvertDto().copy(coverResizing = true))
        scope.launch(Dispatchers.IO) {
            val jpeg = resizeCoverToJpeg(uri)
            if (convertEditing !== editing) return@launch
            if (jpeg == null) {
                convertCoverJpeg = null
                LogStore.log("convert", "capa inválida: $uri")
                pushConvert(editingConvertDto().copy(hasCover = false, error = "não consegui ler essa imagem como capa."))
            } else {
                convertCoverJpeg = jpeg
                LogStore.log("convert", "capa pronta: ${jpeg.size} bytes")
                pushConvert(editingConvertDto().copy(hasCover = true))
            }
        }
    }

    override fun removeConvertCover() {
        val editing = convertEditing ?: return
        convertCoverJpeg = null
        pushConvert(editingConvertDto().copy(hasCover = false))
    }

    override fun confirmConvert() {
        val editing = convertEditing ?: return
        if (editing.gameName.isBlank()) {
            pushConvert(editingConvertDto().copy(error = "o nome do jogo não pode ficar vazio."))
            return
        }
        val request = com.mdgemu.install.IsoConverter.ConvertRequest(
            sourceFile = editing.sourceFile,
            cueFile = editing.cueFile,
            gameName = editing.gameName.trim(),
            coverJpeg = convertCoverJpeg,
            outputIso = editing.outputIso,
        )
        convertCancelled.set(false)
        lastConvertEditing = editing
        pushConvert(
            ConvertStateDto(
                state = "running",
                sourceName = editing.sourceFile.name,
                gameName = editing.gameName,
                outputName = editing.outputIso.name,
                hasCover = editing.hasCover,
            ),
        )
        scope.launch(Dispatchers.IO) {
            val converter = com.mdgemu.install.IsoConverter(
                editing.outputIso.parentFile ?: context.cacheDir,
            )
            runCatching {
                converter.convert(
                    request,
                    onProgress = { progress ->
                        pushConvert(
                            ConvertStateDto(
                                state = "running",
                                gameName = editing.gameName,
                                outputName = editing.outputIso.name,
                                hasCover = editing.hasCover,
                                phase = when (progress.phase) {
                                    com.mdgemu.install.InstallPhase.CD -> "reading"
                                    else -> "writing"
                                },
                                bytesDone = progress.writtenBytes,
                                bytesTotal = progress.totalBytes,
                            ),
                        )
                    },
                    isCancelled = { convertCancelled.get() },
                )
            }.onSuccess { result ->
                lastConvertEditing = null
                LogStore.log(
                    "convert",
                    "convertido ${editing.item.name} -> ${result.outputIso.name} (${result.gameFiles} arquivos)",
                )
                pushConvert(
                    ConvertStateDto(state = "done", gameName = editing.gameName, outputName = result.outputIso.name),
                )
                refreshLibrary()
            }.onFailure { error ->
                if (convertCancelled.get()) {
                    lastConvertEditing = null
                    pushConvert(idleConvert())
                    LogStore.log("convert", "conversão cancelada pelo usuário")
                } else {
                    LogStore.log("convert", "conversão falhou: ${error.message}")
                    pushConvert(ConvertStateDto(state = "failed", error = error.message))
                }
            }
        }
    }

    override fun cancelConvert() {
        convertCancelled.set(true)
    }

    override fun retryConvert() {
        val snapshot = lastConvertEditing
        if (snapshot != null) {
            convertEditing = snapshot
            confirmConvert()
        }
    }

    override fun dismissConvert() {
        convertEditing = null
        convertCoverJpeg = null
        lastConvertEditing = null
        pushConvert(idleConvert())
    }

    private fun pushConvert(dto: ConvertStateDto) {
        convertState = dto
        postMain { flutterApi?.onConvertChanged(dto) }
    }

    private fun idleConvert() = ConvertStateDto(state = "idle")

    /**
     * Redimensiona a imagem da [uri] para JPEG ≤512px (lado maior),
     * qualidade 85 — o formato da capa embutida no ISO (mesma regra do app
     * Compose). `null` se a imagem não decodificar.
     */
    private fun resizeCoverToJpeg(uri: Uri): ByteArray? {
        val resolver = context.contentResolver
        return try {
            val bounds = android.graphics.BitmapFactory.Options().apply { inJustDecodeBounds = true }
            resolver.openInputStream(uri)?.use { android.graphics.BitmapFactory.decodeStream(it, null, bounds) }
            val (w, h) = bounds.outWidth to bounds.outHeight
            if (w <= 0 || h <= 0) return null
            var sample = 1
            while (maxOf(w, h) / sample > MAX_COVER_SIDE * 2) sample *= 2
            val opts = android.graphics.BitmapFactory.Options().apply { inSampleSize = sample }
            val decoded = resolver.openInputStream(uri)?.use {
                android.graphics.BitmapFactory.decodeStream(it, null, opts)
            } ?: return null
            val scale = (MAX_COVER_SIDE.toFloat() / maxOf(decoded.width, decoded.height)).coerceAtMost(1f)
            val scaled = if (scale < 1f) {
                android.graphics.Bitmap.createScaledBitmap(
                    decoded,
                    (decoded.width * scale).toInt().coerceAtLeast(1),
                    (decoded.height * scale).toInt().coerceAtLeast(1),
                    true,
                )
            } else {
                decoded
            }
            val out = ByteArrayOutputStream()
            val ok = scaled.compress(android.graphics.Bitmap.CompressFormat.JPEG, 85, out)
            if (decoded !== scaled) decoded.recycle()
            scaled.recycle()
            if (ok) out.toByteArray() else null
        } catch (_: Exception) {
            null
        }
    }

    // ------------------------------------------------------------------
    // Sessão de jogo
    // ------------------------------------------------------------------

    override fun prepareGame(relativeExe: String) {
        val settings = settingsCache.value
        val game = (libraryState as? LibraryState.Ready)?.games?.firstOrNull { it.relativeExe == relativeExe }
            ?: GameEntry(name = prettyName(relativeExe), relativeExe = relativeExe)
        selectGame(game)
        gameSession.prepare(game, settings.effectiveFor(game.key))
    }

    private fun selectGame(game: GameEntry) {
        selectedGame = game
        editSettings { it.addRecentGame(game.key) }
    }

    override fun pauseGame() = gameSession.pause()

    override fun resumeGame() = gameSession.resume()

    override fun stopGame() = gameSession.stop()

    override fun updateFpsLimit(fps: Int) {
        val effective = settingsCache.value.effectiveFor(selectedGame?.key)
        gameSession.updateFpsLimit(effective.fpsLimit)
    }

    private fun pushSession(state: GameRuntimeState) {
        val config = gameSession.nativeConfig
        val (kind, detail) = when (val s = state) {
            is GameRuntimeState.Error -> errorKind(s.kind) to s.detail
            else -> null to null
        }
        flutterApi?.onSessionChanged(
            SessionDto(
                state = when (state) {
                    is GameRuntimeState.Idle -> "idle"
                    is GameRuntimeState.Preparing -> "preparing"
                    is GameRuntimeState.Running -> "running"
                    is GameRuntimeState.Paused -> "paused"
                    is GameRuntimeState.Finished -> "finished"
                    is GameRuntimeState.Error -> "error"
                },
                requestedCpu = config.requestedCpu.wire.toLong(),
                effectiveCpu = config.effectiveCpu.wire.toLong(),
                width = config.width.toLong(),
                height = config.height.toLong(),
                fpsLimit = config.fpsLimit.toLong(),
                jitSupported = config.jitSupported,
                errorKind = kind,
                detail = detail,
            ),
        )
        startStatsLoopIfNeeded()
    }

    private fun errorKind(kind: GameErrorKind): String = when (kind) {
        GameErrorKind.NATIVE_MISSING -> "native_missing"
        GameErrorKind.FOLDER_LOST -> "folder_lost"
        GameErrorKind.START_FAILED -> "start_failed"
    }

    private var statsLoop: Job? = null

    private fun startStatsLoopIfNeeded() {
        if (stateIsLive() && statsLoop == null) {
            statsLoop = scope.launch {
                while (isActive && stateIsLive()) {
                    runCatching { gameSession.refreshStats() }
                    delay(500)
                }
                statsLoop = null
            }
        }
    }

    private fun stateIsLive(): Boolean =
        gameSession.state is GameRuntimeState.Running || gameSession.state is GameRuntimeState.Paused

    // ------------------------------------------------------------------
    // Entrada virtual (overlay Dart → JNI)
    // ------------------------------------------------------------------

    override fun sendInput(control: Int, pressed: Boolean) {
        val settings = settingsCache.value
        // Release sempre atravessa o portão (botão nunca fica preso).
        if (!settings.touchControlsEnabled && pressed) return
        runCatching { NativeBridge.nativeInput(control, pressed) }
    }

    override fun sendAxis(stick: Int, x: Double, y: Double) {
        val settings = settingsCache.value
        if (!settings.touchControlsEnabled) {
            runCatching { NativeBridge.nativeAxis(stick, 0f, 0f) }
            return
        }
        runCatching { NativeBridge.nativeAxis(stick, x.toFloat(), y.toFloat()) }
    }

    override fun sendKey(dik: Int, pressed: Boolean) {
        val settings = settingsCache.value
        if (!settings.touchControlsEnabled && pressed) return
        if (dik !in 0..255) return
        runCatching { NativeBridge.nativeKey(dik, pressed) }
    }

    /** Tecla sintética da digitação de nome: ignora o portão de propósito. */
    override fun sendInjectedKey(dik: Int, pressed: Boolean) {
        if (dik !in 0..255) return
        runCatching { NativeBridge.nativeKey(dik, pressed) }
    }

    override fun sendMouseMove(dx: Int, dy: Int) = runCatching { NativeBridge.nativeMouseMove(dx, dy) }
    override fun sendMouseAbs(x: Int, y: Int) = runCatching { NativeBridge.nativeMouse(x, y, 0) }
    override fun sendMouseButton(index: Int, pressed: Boolean) =
        runCatching { NativeBridge.nativeMouseButton(index, pressed) }

    override fun sendMouseWheel(notches: Int) = runCatching { NativeBridge.nativeMouseWheel(notches) }

    override fun hapticTick() {
        hostActivity?.hapticTick()
    }

    // ------------------------------------------------------------------
    // Gamepad físico (roteamento fica no MainActivity; estado aqui)
    // ------------------------------------------------------------------

    override fun setGamepadUiCapture(active: Boolean) {
        _gamepadUiCapture.value = active
    }

    /** Snapshot das preferências para o MainActivity (roteamento de entrada). */
    fun settingsSnapshot(): AppSettings = settingsCache.value

    /** Mapeamento corrente do controle físico. */
    fun currentPhysicalMapping(): PhysicalGamepadMapping = settingsCache.value.physicalGamepadMapping

    private val bindingCaptureActive = AtomicBoolean(false)

    /** Liga/desliga a captura de ligação do editor de controles. */
    fun setBindingCaptureActive(active: Boolean) {
        bindingCaptureActive.set(active)
    }

    fun isCapturingBinding(): Boolean = bindingCaptureActive.get()

    /** MainActivity relata um evento físico durante a captura. */
    fun reportCaptureKeyEvent(keyCode: Int, source: Int, unicodeChar: Int) {
        if (!bindingCaptureActive.get()) return
        val binding = ControlBindingCapture.capture(keyCode, source, unicodeChar)
        if (binding != null) {
            bindingCaptureActive.set(false)
            postMain {
                flutterApi?.onCaptureComplete(
                    if (binding.target == com.mdgemu.data.BindingTarget.GAMEPAD) "pad" else "key",
                    binding.code.toLong(),
                    binding.label,
                )
            }
        }
    }

    /** Falha de leitura do arquivo de importação de perfil. */
    fun notifyProfileImportFailed() {
        postMain { flutterApi?.onProfileImported(false) }
    }

    fun routeToGuest(deviceId: Int): Boolean = GamepadInput.routeToGuest(
        gamepadEnabled = settingsCache.value.gamepadEnabled,
        gameRunning = gameSession.state is GameRuntimeState.Running,
        uiCapture = _gamepadUiCapture.value,
        deviceId = deviceId,
        activeDeviceId = settingsCache.value.physicalGamepadActiveId,
    )

    fun sendGamepadInput(control: Int, pressed: Boolean) {
        if (!settingsCache.value.gamepadEnabled && pressed) return
        runCatching { NativeBridge.nativeInput(control, pressed) }
    }

    fun sendGamepadAxis(stick: Int, x: Float, y: Float) {
        if (!settingsCache.value.gamepadEnabled) {
            runCatching { NativeBridge.nativeAxis(stick, 0f, 0f) }
            return
        }
        runCatching { NativeBridge.nativeAxis(stick, x, y) }
    }

    /** Solta todos os botões e zera os analógicos do gamepad no guest. */
    fun releaseGamepadInputs() {
        for (control in GamepadInput.ALL_CONTROLS) {
            sendGamepadInput(control, false)
        }
        sendGamepadAxis(EmuInput.STICK_LEFT, 0f, 0f)
        sendGamepadAxis(EmuInput.STICK_RIGHT, 0f, 0f)
    }

    override fun refreshGamepads() {
        val previous = _connectedGamepads.value
        val next = PhysicalGamepad.scanDevices()
        _connectedGamepads.value = next
        val lost = previous.map { it.id }.toSet() - next.map { it.id }.toSet()
        if (lost.isNotEmpty() && gameSession.state is GameRuntimeState.Running) {
            releaseGamepadInputs()
        }
        val active = settingsCache.value.physicalGamepadActiveId
        if (active != -1 && next.none { it.id == active }) {
            editSettings { it.setActiveGamepadId(-1) }
        }
        postMain {
            flutterApi?.onGamepadsChanged(next.map { DeviceDto(id = it.id.toLong(), name = it.name) })
        }
    }

    override fun getConnectedGamepads(): List<DeviceDto> =
        _connectedGamepads.value.map { DeviceDto(id = it.id.toLong(), name = it.name) }

    override fun setActiveGamepad(deviceId: Int) {
        if (deviceId == settingsCache.value.physicalGamepadActiveId) return
        if (deviceId != -1 && _connectedGamepads.value.none { it.id == deviceId }) return
        if (gameSession.state is GameRuntimeState.Running) releaseGamepadInputs()
        editSettings { it.setActiveGamepadId(deviceId) }
    }

    override fun setGamepadProbeActive(active: Boolean) {
        _gamepadProbeActive.value = active
        if (!active) _axisCaptureTarget.value = null
    }

    override fun startAxisCapture(stick: Int, axisIndex: Int) {
        _axisCaptureTarget.value = stick to axisIndex
    }

    override fun cancelAxisCapture() {
        _axisCaptureTarget.value = null
    }

    fun axisCaptureTarget(): Pair<Int, Int>? = _axisCaptureTarget.value

    /** MainActivity completa a captura de eixo com o eixo movido. */
    fun completeAxisCapture(axis: Int) {
        val target = _axisCaptureTarget.value ?: return
        _axisCaptureTarget.value = null
        scope.launch {
            settingsRepo.setPhysicalGamepadMapping(
                settingsCache.value.physicalGamepadMapping.withStickAxis(target.first, target.second, axis),
            )
        }
    }

    /** Sonda de entrada (tecla/eixo observado na tela de controle físico). */
    fun reportProbe(label: String, detail: String?) {
        if (_gamepadProbeActive.value) {
            val dto = ProbeDto(label = label, detail = detail)
            _lastProbeEvent.value = dto
            postMain { flutterApi?.onProbe(dto) }
        }
    }

    override fun setPhysicalButtonBinding(control: Int, keyCode: Int) {
        scope.launch {
            settingsRepo.setPhysicalGamepadMapping(
                settingsCache.value.physicalGamepadMapping.withButton(control, keyCode),
            )
        }
    }

    override fun setPhysicalStickAxis(stick: Int, axisIndex: Int, axis: Int) {
        scope.launch {
            settingsRepo.setPhysicalGamepadMapping(
                settingsCache.value.physicalGamepadMapping.withStickAxis(stick, axisIndex, axis),
            )
        }
    }

    override fun resetPhysicalMapping() {
        scope.launch {
            settingsRepo.setPhysicalGamepadMapping(PhysicalGamepadMapping.default())
        }
    }

    // ------------------------------------------------------------------
    // Perfis de controles
    // ------------------------------------------------------------------

    override fun getProfiles(): ProfilesDto {
        val settings = settingsCache.value
        return ProfilesDto(
            profiles = settings.controlProfiles.map { profile ->
                ProfileDto(
                    id = profile.id,
                    name = profile.name,
                    mode = profile.mode.id,
                    elementsJson = encodeControlProfile(profile),
                    cursorSpeed = profile.cursorSpeed.toDouble(),
                )
            },
            activeByMode = settings.activeControlProfileByMode.mapKeys { it.key.id },
            activeByGame = settings.controlProfileByGame,
        )
    }

    override fun saveProfileJson(json: String) {
        val profile = decodeControlProfile(json) ?: run {
            LogStore.log("profiles", "saveProfileJson: JSON inválido")
            return
        }
        scope.launch { settingsRepo.saveControlProfile(profile) }
        if (selectedProfile?.id == profile.id) selectedProfile = profile
    }

    override fun deleteProfile(id: String) {
        if (com.mdgemu.data.isDefaultControlProfileId(id)) return
        scope.launch { settingsRepo.deleteControlProfile(id) }
        LogStore.log("profiles", "apagado $id")
    }

    override fun setActiveProfile(profileId: String, gameKey: String?) {
        val profile = settingsCache.value.controlProfiles.firstOrNull { it.id == profileId } ?: return
        scope.launch {
            if (gameKey == null) {
                settingsRepo.setActiveControlProfile(profile.mode, profileId)
            } else {
                settingsRepo.setControlProfileForGame(gameKey, profileId)
            }
            LogStore.log("profiles", "ativo ${profile.name} (${gameKey ?: "global"})")
        }
    }

    override fun clearGameActiveProfile(gameKey: String) {
        scope.launch { settingsRepo.setControlProfileForGame(gameKey, null) }
    }

    override fun exportProfile(profileId: String) {
        pendingExportProfileId = profileId
        hostActivity?.openProfileExport(profileId)
    }

    fun pendingExportProfile(): ControlProfile? {
        val id = pendingExportProfileId ?: return null
        pendingExportProfileId = null
        return settingsCache.value.controlProfiles.firstOrNull { it.id == id }
    }

    fun onProfileExportResult(ok: Boolean) {
        postMain { flutterApi?.onProfileExported(ok) }
    }

    override fun importProfile() {
        hostActivity?.openProfileImport()
    }

    fun importProfileFrom(json: String): Boolean {
        val imported = decodeControlProfile(json)
        if (imported == null) {
            postMain { flutterApi?.onProfileImported(false) }
            return false
        }
        scope.launch {
            val current = settingsCache.value.controlProfiles
            val updated = com.mdgemu.data.importProfileInto(current, imported)
            updated.lastOrNull()?.let { settingsRepo.saveControlProfile(it) }
            LogStore.log("profiles", "importado ${imported.name}")
            postMain { flutterApi?.onProfileImported(true) }
        }
        return true
    }

    override fun getEffectiveLayouts(gameKey: String, mode: String): LayoutsDto {
        val settings = settingsCache.value
        val controlMode = ControlMode.fromId(mode)
        val profile = settings.activeControlProfile(controlMode, gameKey.ifBlank { null })
        val effective = settings.effectiveFor(gameKey.ifBlank { null })
        return LayoutsDto(
            profileJson = encodeControlProfile(profile),
            profileId = profile.id,
            profileName = profile.name,
            mode = controlMode.id,
            keyboardLayoutJson = encodeKeyboardLayout(effective.keyboardLayout),
            gamepadLayoutJson = encodeGamepadLayout(effective.gamepadLayout),
        )
    }

    fun selectControlProfile(profile: ControlProfile?) {
        selectedProfile = profile
    }

    fun selectedControlProfile(): ControlProfile? = selectedProfile

    // ------------------------------------------------------------------
    // Sistema
    // ------------------------------------------------------------------

    override fun getLog(): String = LogStore.snapshot()

    override fun clearLog() {
        LogStore.clear()
    }

    override fun getNativeConfig(): NativeConfigDto {
        val config = gameSession.nativeConfig
        return NativeConfigDto(
            version = runCatching { NativeBridge.nativeVersion() }.getOrDefault(""),
            requestedCpu = config.requestedCpu.wire.toLong(),
            effectiveCpu = config.effectiveCpu.wire.toLong(),
            width = config.width.toLong(),
            height = config.height.toLong(),
            fpsLimit = config.fpsLimit.toLong(),
            jitSupported = config.jitSupported,
            available = NativeBridge.isAvailable,
            lastError = runCatching { NativeBridge.nativeLastError() }.getOrDefault("").ifBlank { null },
        )
    }

    override fun setGameMode(active: Boolean) {
        hostActivity?.applyGameMode(active)
    }

    override fun setEditorMode(active: Boolean) {
        hostActivity?.applyEditorMode(active)
    }

    companion object {
        private const val MAX_COVER_SIDE = 512

        fun prettyName(relativeExe: String): String =
            relativeExe.substringAfterLast('/').removeSuffix(".exe")
    }
}

/** Mapeia o estado da biblioteca para o DTO da ponte (capas em arquivo). */
private fun LibraryState.toDto(context: Context): LibraryDto = when (this) {
    is LibraryState.Ready -> LibraryDto(
        status = "ready",
        games = games.map { it.toDto(context) },
        installables = installables.map { installable ->
            InstallableDto(
                name = installable.name,
                relativePath = installable.relativePath,
                kind = when (installable.kind) {
                    InstallKind.ZIP -> "zip"
                    InstallKind.BIN_CUE -> "bin_cue"
                    InstallKind.ISO -> "iso"
                },
                sizeBytes = installable.sizeBytes,
            )
        },
        folderLabel = null,
    )
    is LibraryState.Empty -> LibraryDto(status = "empty", games = emptyList(), installables = emptyList(), folderLabel = folderLabel)
    is LibraryState.Error -> LibraryDto(
        status = "error",
        games = emptyList(),
        installables = emptyList(),
        errorDetail = when (reason) {
            LibraryError.NO_FOLDER -> "sem pasta"
            LibraryError.PERMISSION_LOST -> "permissão revogada"
            LibraryError.READ_FAILED -> detail ?: "falha de leitura"
            LibraryError.NATIVE_MISSING -> "nativo ausente"
        },
    )
    LibraryState.Idle -> LibraryDto(status = "idle", games = emptyList(), installables = emptyList())
}

/** Copia capas de `content://` para o cache do app (o Dart lê arquivo). */
private fun GameEntry.toDto(context: Context): GameEntryDto {
    fun resolvePath(uri: Uri?): String? {
        if (uri == null) return null
        if (uri.scheme == "file") return uri.path
        return runCatching {
            val dir = File(context.cacheDir, "library-art").apply { mkdirs() }
            val target = File(dir, key.replace('/', '_').substringBefore('.') + ".${uri.hashCode().toUInt()}.img")
            if (!target.exists() || target.length() == 0L) {
                context.contentResolver.openInputStream(uri)?.use { input ->
                    target.outputStream().use { output -> input.copyTo(output) }
                } ?: return null
            }
            target.absolutePath
        }.getOrNull()
    }
    return GameEntryDto(
        name = name,
        relativeExe = relativeExe,
        key = key,
        folderLabel = folderLabel,
        executables = allExecutables,
        coverPath = resolvePath(coverUri),
        iconPath = resolvePath(iconUri),
    )
}
