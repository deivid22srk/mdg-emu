package com.mdgemu

import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.Surface
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.mdgemu.data.CpuMode
import com.mdgemu.data.EffectiveSettings
import com.mdgemu.data.LogStore
import com.mdgemu.data.Resolution
import com.mdgemu.data.toPixelSize
import java.util.concurrent.atomic.AtomicInteger

/** Estado visível da sessão de jogo. Vive fora da composição. */
sealed interface GameRuntimeState {
    data object Idle : GameRuntimeState
    data object Preparing : GameRuntimeState
    data object Running : GameRuntimeState
    data object Paused : GameRuntimeState
    data object Finished : GameRuntimeState
    data class Error(val kind: GameErrorKind, val detail: String? = null) : GameRuntimeState
}

enum class GameErrorKind { NATIVE_MISSING, FOLDER_LOST, START_FAILED }

data class NativeConfig(
    val requestedCpu: CpuMode = CpuMode.JIT,
    val effectiveCpu: CpuMode = CpuMode.INTERPRETER,
    val width: Int = 0,
    val height: Int = 0,
    val fpsLimit: Int = 0,
    val jitSupported: Boolean = false,
)

data class GameStats(
    val fps: Int = 0,
    val instructions: Long = 0,
    val frames: Long = 0,
    val mode: CpuMode = CpuMode.INTERPRETER,
)

/**
 * Dono do loop nativo. A Activity/Compose pode ser recriada ou girar sem
 * perder a emulação: a thread, a Surface e o estado ficam aqui (no ViewModel),
 * não na composição.
 */
class GameSession(private val appContext: android.content.Context) {

    var state: GameRuntimeState by mutableStateOf(GameRuntimeState.Idle)
        private set

    var stats: GameStats by mutableStateOf(GameStats())
        private set

    var nativeConfig: NativeConfig by mutableStateOf(NativeConfig())
        private set

    var activeGame: GameEntry? by mutableStateOf(null)
        private set

    private val mainHandler = Handler(Looper.getMainLooper())
    private val generation = AtomicInteger(0)
    private val startRunnable = Runnable { maybeStartNow() }

    private var surface: Surface? = null
    private var surfaceWidth = 0
    private var surfaceHeight = 0
    private var thread: Thread? = null

    private var launchGame: GameEntry? = null
    private var launchSettings: EffectiveSettings? = null
    private var lastFpsAt = 0L
    private var lastFrames = 0L
    private var currentFps = 0
    private var lastConfigAt = 0L
    private var gpuStatusLogged = false
    private var presentStatusLogged = false
    private var jitStatusLogged = false

    fun prepare(game: GameEntry, settings: EffectiveSettings) {
        if (!NativeBridge.isAvailable) {
            state = GameRuntimeState.Error(
                GameErrorKind.NATIVE_MISSING,
                NativeBridge.loadError,
            )
            return
        }
        stopInternal(notifyNative = false)
        activeGame = game
        launchGame = game
        launchSettings = settings
        state = GameRuntimeState.Preparing
        maybeStart()
    }

    fun attachSurface(surface: Surface, width: Int, height: Int) {
        this.surface = surface
        surfaceWidth = width
        surfaceHeight = height
        if (state is GameRuntimeState.Running || state is GameRuntimeState.Paused) {
            runCatching { NativeBridge.nativeSurfaceChanged(surface, width, height) }
        }
        maybeStart()
    }

    fun detachSurface() {
        mainHandler.removeCallbacks(startRunnable)
        if (state is GameRuntimeState.Running || state is GameRuntimeState.Paused) {
            runCatching { NativeBridge.nativeSurfaceDestroyed() }
        }
        surface = null
    }

    fun pause() {
        if (state is GameRuntimeState.Running) {
            runCatching { NativeBridge.nativePause() }
            state = GameRuntimeState.Paused
            LogStore.log("game", "pausado")
        }
    }

    fun resume() {
        if (state is GameRuntimeState.Paused) {
            runCatching { NativeBridge.nativeResume() }
            state = GameRuntimeState.Running
            LogStore.log("game", "retomado")
        }
    }

    /** Encerra a sessão e volta a Idle. Seguro para chamar várias vezes. */
    fun stop() {
        stopInternal(notifyNative = true)
        activeGame = null
        state = GameRuntimeState.Idle
    }

    /** Atualiza o limitador/FPS sem reiniciar (o núcleo lê o valor no loop). */
    fun updateFpsLimit(fps: Int) {
        runCatching { NativeBridge.nativeSetFpsLimit(fps) }
        refreshConfig()
    }

    /**
     * Aplica uma nova configuração ao próximo início. Com o jogo aberto, o
     * núcleo atual não recria o `Machine`; a UI mostra "aplica ao reiniciar".
     */
    fun prepareNextLaunch(settings: EffectiveSettings) {
        launchSettings = settings
        runCatching {
            NativeBridge.nativeSetCpuMode(settings.cpuMode.wire)
            NativeBridge.nativeSetFpsLimit(settings.fpsLimit)
            NativeBridge.nativeSetDriverPath(settings.customDriverPath)
            NativeBridge.nativeSetCmdlineArgs(settings.cmdlineArgs.ifBlank { null })
            if (settings.resolution != Resolution.NATIVE) {
                NativeBridge.nativeResize(settings.resolution.width, settings.resolution.height)
            } else {
                NativeBridge.nativeResize(0, 0)
            }
        }
        refreshConfig()
    }

    fun refreshStats() {
        if (!NativeBridge.isAvailable) return
        val values = runCatching { NativeBridge.nativeStats() }.getOrDefault(LongArray(0))
        val now = SystemClock.elapsedRealtime()
        val frames = if (values.size > 1) values[1] else 0L
        if (lastFpsAt == 0L) {
            lastFpsAt = now
            lastFrames = frames
        } else if (now - lastFpsAt >= 500) {
            currentFps = (((frames - lastFrames) * 1000) / (now - lastFpsAt))
                .toInt()
                .coerceAtLeast(0)
            lastFrames = frames
            lastFpsAt = now
        }
        if (values.isNotEmpty()) {
            runCatching { NativeBridge.nativeFrameTick() }
        }
        stats = GameStats(
            fps = currentFps,
            instructions = if (values.isNotEmpty()) values[0] else 0,
            frames = frames,
            mode = if (values.size > 2 && values[2] == 1L) CpuMode.JIT else CpuMode.INTERPRETER,
        )
        // A config só muda por ação do usuário ou no início (que chamam
        // refreshConfig direto); no laço de stats, reler no máximo a cada
        // 5 s evita uma chamada JNI por tick de 500 ms.
        if (now - lastConfigAt >= 5_000) {
            lastConfigAt = now
            refreshConfig()
        }
    }

    private fun refreshConfig() {
        if (!NativeBridge.isAvailable) return
        val values = runCatching { NativeBridge.nativeGetConfig() }.getOrDefault(IntArray(0))
        if (values.size >= 6) {
            nativeConfig = NativeConfig(
                requestedCpu = CpuMode.fromWire(values[0]),
                effectiveCpu = CpuMode.fromWire(values[1]),
                width = values[2],
                height = values[3],
                fpsLimit = values[4],
                jitSupported = values[5] == 1,
            )
        }
        // Status da GPU (só uma vez por sessão): o `eprintln` do Rust não
        // chega ao logcat, então o núcleo expõe o resultado da
        // inicialização do Vulkan aqui — é o que confirma no celular se a
        // GPU inicializou ou falhou (e o motivo).
        if (!gpuStatusLogged) {
            val gpu = runCatching { NativeBridge.nativeGpuStatus() }.getOrDefault("")
            if (gpu.isNotBlank()) {
                gpuStatusLogged = true
                LogStore.log("native", gpu)
            }
        }
        // Status do Present (só uma vez por sessão, quando houver o primeiro
        // Present): contadores ok/erros por estágio e o último erro — é o
        // diagnóstico da tela branca quando o Vulkan inicializa mas nada
        // aparece. O status final (totais da sessão) é logado no stop.
        if (!presentStatusLogged) {
            val present = runCatching { NativeBridge.nativePresentStatus() }.getOrDefault("")
            if (present.isNotBlank()) {
                presentStatusLogged = true
                LogStore.log("native", present)
            }
        }
        // Status do probe do JIT (só uma vez por sessão, quando houver): qual
        // método de mapeamento funcionou (memfd/ashmem/rwx) ou o errno de cada
        // método que falhou — é o diagnóstico do `effective=interpreter` no
        // celular. O `readback` logado no início da sessão é anterior ao probe
        // e sempre mostra `effective=interpreter`; esta linha é a autoridade
        // sobre o JIT (o `eprintln` do Rust não chega ao logcat).
        if (!jitStatusLogged) {
            val jit = runCatching { NativeBridge.nativeJitStatus() }.getOrDefault("")
            if (jit.isNotBlank()) {
                jitStatusLogged = true
                LogStore.log("native", jit)
            }
        }
    }

    private fun stopInternal(notifyNative: Boolean) {
        generation.incrementAndGet()
        mainHandler.removeCallbacks(startRunnable)
        val wasActive = state is GameRuntimeState.Running ||
            state is GameRuntimeState.Paused ||
            state is GameRuntimeState.Preparing
        if (wasActive && notifyNative) {
            runCatching { NativeBridge.nativeStop() }
        }
        thread?.join(1_500)
        thread = null
        launchGame = null
        launchSettings = null
        lastFpsAt = 0
        lastFrames = 0
        currentFps = 0
        gpuStatusLogged = false
        presentStatusLogged = false
        jitStatusLogged = false
        if (wasActive) {
            // Status final do Present (totais da sessão): fecha o diagnóstico
            // da tela branca mesmo que o primeiro log não tenha aparecido.
            val present = runCatching { NativeBridge.nativePresentStatus() }.getOrDefault("")
            if (present.isNotBlank()) LogStore.log("native", present)
            LogStore.log("game", "sessão encerrada")
        }
    }

    /**
     * Agenda o início com um atraso curto. Ao entrar no jogo a Activity muda
     * para paisagem; a primeira Surface pode ter o tamanho antigo (retrato).
     * Esperar o próximo `surfaceChanged` evita iniciar com resolução errada.
     */
    private fun maybeStart() {
        if (state != GameRuntimeState.Preparing) return
        if (surface == null) return
        mainHandler.removeCallbacks(startRunnable)
        mainHandler.postDelayed(startRunnable, START_DELAY_MS)
    }

    private fun maybeStartNow() {
        if (state != GameRuntimeState.Preparing) return
        val game = launchGame ?: return
        val settings = launchSettings ?: return
        val currentSurface = surface ?: return
        if (thread != null) return

        val config = settings.resolution.toPixelSize(
            surfaceWidth.coerceAtLeast(1),
            surfaceHeight.coerceAtLeast(1),
        )
        // O núcleo Rust usa caminhos POSIX. Resolvemos o `.exe` real a partir da
        // tree URI SAF (exige "todos os arquivos"); sem isso o jogo não inicia e
        // o overlay fica em `inst 0 • Interp`.
        val context = appContext
        val folderUri = settings.gameFolderUri?.let(Uri::parse)
        var exePathResolved = folderUri?.let { GameFolder.resolveExePath(it, game.relativeExe) }
        var detail: String? = null
        if (exePathResolved == null && folderUri != null) {
            // A entrada pode estar desatualizada (pasta movida/renomeada):
            // procura o .exe de novo na árvore SAF e tenta o caminho fresco.
            val freshRel = GameFolder.findExeViaSaf(context, folderUri, game.relativeExe)
            if (freshRel != null && freshRel != game.relativeExe) {
                exePathResolved = GameFolder.resolveExePath(folderUri, freshRel)
                detail = "relativeExe desatualizado (era ${game.relativeExe}, achei $freshRel)"
            }
            if (exePathResolved == null) {
                val attempt = GameFolder.resolveExeAttempt(folderUri, game.relativeExe)
                detail = (detail?.let { "$it; " } ?: "") + when {
                    attempt == null -> "não mapeei a pasta para um caminho ($folderUri)"
                    freshRel == null -> "Game.exe não está na pasta; tentado: $attempt"
                    else -> "existe via SAF mas File().isFile=false; tentado: $attempt"
                }
            }
        }
        if (exePathResolved == null) {
            state = GameRuntimeState.Error(
                if (folderUri == null || !GameFolder.hasAllFilesAccess(context)) {
                    GameErrorKind.FOLDER_LOST
                } else {
                    GameErrorKind.START_FAILED
                },
                detail ?: if (folderUri == null) "sem pasta configurada" else null,
            )
            LogStore.log(
                "game",
                "não resolvi o caminho do exe (uri=$folderUri allFiles=${GameFolder.hasAllFilesAccess(context)}; $detail)",
            )
            return
        }
        val exePath = exePathResolved!!
        val g = generation.get()
        runCatching {
            NativeBridge.nativeSetCpuMode(settings.cpuMode.wire)
            NativeBridge.nativeResize(config.first, config.second)
            NativeBridge.nativeSetFpsLimit(settings.fpsLimit)
            // Jogos que rodam direto de um `.iso` escrevem num diretório de
            // trabalho sob o `filesDir` (o ISO é somente leitura).
            NativeBridge.nativeSetIsoWorkDir(appContext.filesDir.absolutePath)
            NativeBridge.nativeSetDriverPath(settings.customDriverPath)
            NativeBridge.nativeSetCmdlineArgs(settings.cmdlineArgs.ifBlank { null })
        }
        refreshConfig()
        LogStore.log(
            "game",
            "start path=$exePath cpu=${settings.cpuMode.id} " +
                "fps=${settings.fpsLimit} display=${config.first}x${config.second} " +
                "args=${settings.cmdlineArgs.ifBlank { "(nenhum)" }}",
        )
        LogStore.log(
            "native",
            "readback requested=${nativeConfig.requestedCpu.id} " +
                "effective=${nativeConfig.effectiveCpu.id} " +
                "display=${nativeConfig.width}x${nativeConfig.height} " +
                "fps=${nativeConfig.fpsLimit} jitSupported=${nativeConfig.jitSupported}",
        )
        state = GameRuntimeState.Running
        lastFpsAt = 0
        lastFrames = 0

        thread = Thread({
            val ok = try {
                NativeBridge.nativeStart(
                    currentSurface,
                    exePath,
                    settings.fpsLimit,
                    config.first,
                    config.second,
                )
            } catch (error: Throwable) {
                LogStore.log("game", "nativeStart falhou: ${error.message}")
                false
            }
            mainHandler.post {
                if (generation.get() != g) return@post
                thread = null
                if (ok) {
                    state = GameRuntimeState.Finished
                    LogStore.log("game", "jogo encerrou sozinho")
                } else {
                    val reason = runCatching { NativeBridge.nativeLastError() }
                        .getOrDefault("").ifBlank { null }
                    state = GameRuntimeState.Error(GameErrorKind.START_FAILED, reason)
                    LogStore.log(
                        "game",
                        "nativeStart retornou false${reason?.let { ": $it" } ?: ""}",
                    )
                }
            }
        }, "mdg-emu-loop").also { it.start() }
    }

    private companion object {
        const val START_DELAY_MS = 350L
    }
}
