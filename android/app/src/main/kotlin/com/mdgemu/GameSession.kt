package com.mdgemu

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.Surface
import com.mdgemu.data.CpuMode
import com.mdgemu.data.EffectiveSettings
import com.mdgemu.data.LogStore
import com.mdgemu.data.Resolution
import com.mdgemu.data.toPixelSize
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

/** Estado visível da sessão de jogo. Vive fora da UI (host Kotlin). */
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
    val effectiveCpu: CpuMode = INTERPRETER_FALLBACK,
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

private val INTERPRETER_FALLBACK = CpuMode.INTERPRETER

/**
 * Dono do loop nativo. Sem dependência de Compose: a UI (Flutter) observa os
 * listeners; a thread, a Surface e o estado ficam aqui, sobrevivendo a
 * recriação do engine. Mesma lógica de superfície/áudio do app Compose.
 */
class GameSession(private val appContext: android.content.Context) {

    /** Mudanças de estado → ponte Flutter (MdgHost). */
    var onState: ((GameRuntimeState) -> Unit)? = null

    /** Estatísticas (500 ms) → ponte Flutter. */
    var onStats: ((GameStats) -> Unit)? = null

    var state: GameRuntimeState = GameRuntimeState.Idle
        private set

    var nativeConfig: NativeConfig = NativeConfig()
        private set

    var activeGame: GameEntry? = null
        private set

    private val mainHandler = Handler(Looper.getMainLooper())
    private val generation = AtomicInteger(0)
    private val startRunnable = Runnable { maybeStartNow() }

    private var surface: Surface? = null
    private var surfaceWidth = 0
    private var surfaceHeight = 0
    private var thread: Thread? = null

    // Dreno de áudio (modo Pull): só existe quando o AAudio falha no Rust.
    private var audioDrainThread: Thread? = null
    private val audioDrainRunning = AtomicBoolean(false)
    private val audioPaused = AtomicBoolean(false)
    private var audioStatusLogged = false

    private var launchGame: GameEntry? = null
    private var launchSettings: EffectiveSettings? = null
    private val fpsEstimator = FpsEstimator()
    private var lastConfigAt = 0L
    private var gpuStatusLogged = false
    private var presentStatusLogged = false
    private var jitStatusLogged = false

    private fun setState(next: GameRuntimeState) {
        state = next
        onState?.invoke(next)
    }

    fun prepare(game: GameEntry, settings: EffectiveSettings) {
        if (!NativeBridge.isAvailable) {
            setState(
                GameRuntimeState.Error(
                    GameErrorKind.NATIVE_MISSING,
                    NativeBridge.loadError,
                ),
            )
            return
        }
        stopInternal(notifyNative = false)
        activeGame = game
        launchGame = game
        launchSettings = settings
        setState(GameRuntimeState.Preparing)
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
            audioPaused.set(true)
            setState(GameRuntimeState.Paused)
            LogStore.log("game", "pausado")
        }
    }

    fun resume() {
        if (state is GameRuntimeState.Paused) {
            runCatching { NativeBridge.nativeResume() }
            audioPaused.set(false)
            setState(GameRuntimeState.Running)
            LogStore.log("game", "retomado")
        }
    }

    /** Encerra a sessão e volta a Idle. Seguro para chamar várias vezes. */
    fun stop() {
        stopInternal(notifyNative = true)
        activeGame = null
        setState(GameRuntimeState.Idle)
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
        val currentFps = fpsEstimator.sample(now, frames)
        if (values.isNotEmpty()) {
            runCatching { NativeBridge.nativeFrameTick() }
        }
        onStats?.invoke(
            GameStats(
                fps = currentFps,
                instructions = if (values.isNotEmpty()) values[0] else 0,
                frames = frames,
                mode = if (values.size > 2 && values[2] == 1L) CpuMode.JIT else CpuMode.INTERPRETER,
            ),
        )
        // Releitura de config a cada 5 s no laço (ver AppViewModel original).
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
        if (!gpuStatusLogged) {
            val gpu = runCatching { NativeBridge.nativeGpuStatus() }.getOrDefault("")
            if (gpu.isNotBlank()) {
                gpuStatusLogged = true
                LogStore.log("native", gpu)
            }
        }
        if (!presentStatusLogged) {
            val present = runCatching { NativeBridge.nativePresentStatus() }.getOrDefault("")
            if (present.isNotBlank()) {
                presentStatusLogged = true
                LogStore.log("native", present)
            }
        }
        if (!audioStatusLogged) {
            val audio = runCatching { NativeBridge.nativeAudioStatus() }.getOrDefault("")
            if (audio.startsWith("aaudio") || audio.startsWith("pull")) {
                audioStatusLogged = true
                LogStore.log("native", "audio: $audio")
            }
        }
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
        audioDrainRunning.set(false)
        audioDrainThread?.join(1_500)
        audioDrainThread = null
        audioPaused.set(false)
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
        fpsEstimator.reset()
        gpuStatusLogged = false
        presentStatusLogged = false
        jitStatusLogged = false
        audioStatusLogged = false
        if (wasActive) {
            val present = runCatching { NativeBridge.nativePresentStatus() }.getOrDefault("")
            if (present.isNotBlank()) LogStore.log("native", present)
            if (present.isBlank()) {
                val cpu = runCatching { NativeBridge.nativeCpuStatus() }.getOrDefault("")
                if (cpu.isNotBlank()) LogStore.log("native", "cpu: $cpu")
            }
            LogStore.log("game", "sessão encerrada")
        }
    }

    /**
     * Agenda o início com um atraso curto: a primeira Surface pode ter o
     * tamanho antigo (retrato) — esperar o próximo `surfaceChanged`.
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
        val context = appContext
        val folderUri = settings.gameFolderUri?.let(Uri::parse)
        var exePathResolved = folderUri?.let { GameFolder.resolveExePath(it, game.relativeExe) }
        var detail: String? = null
        if (exePathResolved == null && folderUri != null) {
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
            setState(
                GameRuntimeState.Error(
                    if (folderUri == null || !GameFolder.hasAllFilesAccess(context)) {
                        GameErrorKind.FOLDER_LOST
                    } else {
                        GameErrorKind.START_FAILED
                    },
                    detail ?: if (folderUri == null) "sem pasta configurada" else null,
                ),
            )
            LogStore.log(
                "game",
                "não resolvi o caminho do exe (uri=$folderUri allFiles=${GameFolder.hasAllFilesAccess(context)}; $detail)",
            )
            return
        }
        val exePath = exePathResolved
        val g = generation.get()
        runCatching {
            NativeBridge.nativeSetCpuMode(settings.cpuMode.wire)
            NativeBridge.nativeResize(config.first, config.second)
            NativeBridge.nativeSetFpsLimit(settings.fpsLimit)
            NativeBridge.nativeSetIsoWorkDir(context.filesDir.absolutePath)
            NativeBridge.nativeSetDriverPath(settings.customDriverPath)
            NativeBridge.nativeSetCmdlineArgs(settings.cmdlineArgs.ifBlank { null })
        }
        refreshConfig()
        LogStore.log(
            "game",
            "start path=$exePath cpu=${settings.cpuMode.id} " +
                "fps=${settings.fpsLimit} display=${config.first}x${config.second} " +
                "driver=${settings.customDriverPath ?: "(sistema)"} " +
                "args=${settings.cmdlineArgs.ifBlank { "(nenhum)" }}",
        )
        LogStore.log(
            "native",
            "readback requested=${nativeConfig.requestedCpu.id} " +
                "effective=${nativeConfig.effectiveCpu.id} " +
                "display=${nativeConfig.width}x${nativeConfig.height} " +
                "fps=${nativeConfig.fpsLimit} jitSupported=${nativeConfig.jitSupported}",
        )
        setState(GameRuntimeState.Running)
        fpsEstimator.reset()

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
                    setState(GameRuntimeState.Finished)
                    LogStore.log("game", "jogo encerrou sozinho")
                } else {
                    val reason = runCatching { NativeBridge.nativeLastError() }
                        .getOrDefault("").ifBlank { null }
                    setState(GameRuntimeState.Error(GameErrorKind.START_FAILED, reason))
                    LogStore.log(
                        "game",
                        "nativeStart retornou false${reason?.let { ": $it" } ?: ""}",
                    )
                }
            }
        }, "mdg-emu-loop").also { it.start() }
        startAudioDrain()
    }

    /**
     * Dreno de áudio do modo Pull (idêntico ao app Compose): só cria o
     * AudioTrack quando o Rust confirma que o AAudio falhou.
     */
    private fun startAudioDrain() {
        if (audioDrainThread != null) return
        audioDrainRunning.set(true)
        audioDrainThread = Thread({
            var audioTrack: AudioTrack? = null
            val buf = ShortArray(PULL_CHUNK_SAMPLES)
            try {
                while (audioDrainRunning.get()) {
                    if (!runCatching { NativeBridge.nativeAudioNeedsPull() }.getOrDefault(false)) {
                        Thread.sleep(200)
                        continue
                    }
                    if (audioTrack == null) {
                        audioTrack = createPullTrack() ?: run {
                            Thread.sleep(1_000)
                            null
                        }
                        if (audioTrack == null) continue
                    }
                    if (audioPaused.get()) {
                        Thread.sleep(50)
                        continue
                    }
                    val frames = runCatching {
                        NativeBridge.nativeAudioRead(buf, 0, buf.size)
                    }.getOrDefault(0)
                    if (frames > 0) {
                        audioTrack.write(buf, 0, frames * 2)
                    } else {
                        Thread.sleep(5)
                    }
                }
            } catch (_: InterruptedException) {
                // Saída da sessão; o finally libera o track.
            } finally {
                runCatching { audioTrack?.stop() }
                runCatching { audioTrack?.release() }
            }
        }, "mdg-emu-audio").also { it.start() }
    }

    private fun createPullTrack(): AudioTrack? {
        val deadline = SystemClock.elapsedRealtime() + 2_000
        while (audioDrainRunning.get() && SystemClock.elapsedRealtime() < deadline) {
            if (runCatching { NativeBridge.nativeAudioRateReady() }.getOrDefault(false)) break
            Thread.sleep(50)
        }
        val rate = runCatching { NativeBridge.nativeAudioRate() }.getOrDefault(0)
        if (rate <= 0) return null
        val minBuf = AudioTrack.getMinBufferSize(
            rate,
            AudioFormat.CHANNEL_OUT_STEREO,
            AudioFormat.ENCODING_PCM_16BIT,
        )
        if (minBuf <= 0) return null
        val bufSize = maxOf(minBuf, rate / 4 * 2 * 2)
        val track = AudioTrack.Builder()
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_GAME)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                    .build(),
            )
            .setAudioFormat(
                AudioFormat.Builder()
                    .setSampleRate(rate)
                    .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                    .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .build(),
            )
            .setBufferSizeInBytes(bufSize)
            .setTransferMode(AudioTrack.MODE_STREAM)
            .build()
        track.play()
        LogStore.log("audio", "AudioTrack Pull ${rate}Hz (${bufSize}B)")
        return track
    }

    private companion object {
        const val START_DELAY_MS = 350L

        /** Amostras (i16 estéreo intercalado) por `nativeAudioRead`. */
        const val PULL_CHUNK_SAMPLES = 2048
    }
}
