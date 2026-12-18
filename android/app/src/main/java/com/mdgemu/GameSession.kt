package com.mdgemu

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.Surface
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.net.toUri
import com.mdgemu.data.CpuMode
import com.mdgemu.data.EffectiveSettings
import com.mdgemu.data.LogStore
import com.mdgemu.data.Resolution
import com.mdgemu.data.toPixelSize
import java.util.concurrent.atomic.AtomicBoolean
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

    /** Feedback visível do último save/load (drawer); null = nenhum. */
    var saveFeedback: String? by mutableStateOf(null)
        private set

    /** Slot a que o [saveFeedback] se refere (para mostrar no card certo). */
    var saveFeedbackSlot: Int? by mutableStateOf<Int?>(null)
        private set

    /** O [saveFeedback] é um erro (cor de erro no drawer). */
    var saveFeedbackError: Boolean by mutableStateOf(false)
        private set

    /** Os 5 slots do jogo ativo (arquivo, existência, data, tamanho). */
    var saveSlots: List<SaveSlotInfo> by mutableStateOf(emptyList())
        private set

    /** Slot com save/load em andamento; null = nenhum. */
    var saveBusySlot: Int? by mutableStateOf<Int?>(null)
        private set

    /** O pedido em andamento é um load (senão save). */
    var saveBusyIsLoad: Boolean by mutableStateOf(false)
        private set

    /**
     * Incrementa quando um load termina com sucesso; a GameScreen observa
     * para fechar o drawer e retomar o jogo sozinha (o "Carregando estado…"
     * não fica mais preso esperando o usuário tocar em Retomar).
     */
    var loadCompletedToken: Int by mutableIntStateOf(0)
        private set

    private var savePollSeq = 0L
    private var savePollSlot = 0
    private var savePollIsLoad = false
    private var savePollDeadline = 0L
    private val savePollRunnable = Runnable { pollSaveRequest() }

    private val mainHandler = Handler(Looper.getMainLooper())
    private val generation = AtomicInteger(0)
    private val startRunnable = Runnable { maybeStartNow() }

    private var surface: Surface? = null
    private var surfaceWidth = 0
    private var surfaceHeight = 0

    // Thread do loop nativo. `@Volatile`: quem a lê é a main thread,
    // mas a referência só é limpa no post do reaper (main) ou no post
    // de fim natural da própria thread (main) — nunca de outra thread.
    @Volatile
    private var thread: Thread? = null

    // Reaper: thread de fundo que faz join no loop nativo + dreno de
    // áudio e avisa a main quando morreram. É ele que permite parar
    // SEM join na main thread (ver [requestStop]).
    private var reaperThread: Thread? = null
    private var logFinalStatusOnDeath = false

    // Dreno de áudio (modo Pull): só existe quando o AAudio falha no Rust.
    // A thread espera `nativeAudioNeedsPull()` a sessão inteira (o AAudio
    // pode cair para Pull no meio da sessão se a reabertura após desconexão
    // falhar) e drena para um AudioTrack enquanto a sessão está ativa.
    // Cada sessão tem seu token: parar uma sessão não desliga o dreno
    // da próxima, e o reaper só libera o próximo start com o dreno
    // antigo morto (dois drenos lendo o ring roubariam amostras um do
    // outro).
    private var audioDrainThread: Thread? = null
    private var audioDrainToken: AtomicBoolean? = null
    private val audioPaused = AtomicBoolean(false)
    private var audioStatusLogged = false

    private var launchGame: GameEntry? = null
    private var launchSettings: EffectiveSettings? = null
    private val fpsEstimator = FpsEstimator()
    private var lastConfigAt = 0L
    private var gpuStatusLogged = false
    private var presentStatusLogged = false
    private var lastPresentStatus = ""
    private var jitStatusLogged = false

    fun prepare(game: GameEntry, settings: EffectiveSettings) {
        if (!NativeBridge.isAvailable) {
            state = GameRuntimeState.Error(
                GameErrorKind.NATIVE_MISSING,
                NativeBridge.loadError,
            )
            return
        }
        // Para a sessão anterior SEM bloquear a main thread. Se a
        // thread antiga ainda estiver viva (fatia longa, Present
        // esperando imagem do swapchain), o launch fica enfileirado
        // em Preparing e o reaper dispara o start quando ela morrer
        // — antes isto era join de até 1,5 s na UI a cada tentativa
        // (ANR) seguido do erro "sessão anterior ainda encerrando",
        // e o usuário ficava preso sem conseguir reiniciar.
        requestStop()
        activeGame = game
        launchGame = game
        launchSettings = settings
        cancelSaveRequest()
        clearSaveFeedback()
        refreshSaveSlots()
        state = GameRuntimeState.Preparing
        if (thread?.isAlive == true || audioDrainThread?.isAlive == true) {
            LogStore.log("game", "start enfileirado: sessão anterior encerrando")
            ensureReaper()
        } else {
            maybeStart()
        }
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
            audioPaused.set(true) // o dreno Pull para junto
            state = GameRuntimeState.Paused
            LogStore.log("game", "pausado")
        }
    }

    fun resume() {
        if (state is GameRuntimeState.Paused) {
            runCatching { NativeBridge.nativeResume() }
            audioPaused.set(false)
            state = GameRuntimeState.Running
            LogStore.log("game", "retomado")
        }
    }

    /** Relê os slots do jogo ativo (chamado ao abrir o drawer e após salvar). */
    fun refreshSaveSlots() {
        val game = activeGame
        saveSlots = if (game == null) emptyList() else readSaveSlots(appContext, game)
    }

    fun clearSaveFeedback() {
        saveFeedback = null
        saveFeedbackSlot = null
        saveFeedbackError = false
    }

    /**
     * Salva o estado no [slot] (1..[SAVE_SLOT_COUNT]); o núcleo executa
     * entre fatias e grava a miniatura PNG ao lado do `.mgst`. A UI
     * acompanha o resultado por polling curto (não fica presa em
     * "Salvando estado…").
     */
    fun saveState(slot: Int) {
        if (saveBusySlot != null) return
        val game = activeGame ?: return
        val file = saveSlotStateFile(appContext, game, slot)
        val queued = runCatching {
            NativeBridge.nativeSaveState(file.absolutePath)
        }.getOrDefault(false)
        if (!queued) {
            saveFeedback = appContext.getString(R.string.drawer_save_refused)
            saveFeedbackSlot = slot
            saveFeedbackError = true
            LogStore.log("game", "save state slot $slot recusado: ${file.name}")
            return
        }
        saveFeedback = appContext.getString(R.string.drawer_save_pending)
        saveFeedbackSlot = slot
        saveFeedbackError = false
        beginSavePoll(slot, isLoad = false)
        LogStore.log("game", "save state slot $slot enfileirado: ${file.name}")
    }

    /** Carrega o estado do [slot]; ao terminar com sucesso o jogo retoma sozinho. */
    fun loadState(slot: Int) {
        if (saveBusySlot != null) return
        val game = activeGame ?: return
        val file = saveSlotStateFile(appContext, game, slot)
        if (!file.isFile) {
            saveFeedback = appContext.getString(R.string.drawer_load_missing)
            saveFeedbackSlot = slot
            saveFeedbackError = true
            LogStore.log("game", "load state slot $slot: sem arquivo ${file.name}")
            return
        }
        val queued = runCatching {
            NativeBridge.nativeLoadState(file.absolutePath)
        }.getOrDefault(false)
        if (!queued) {
            saveFeedback = appContext.getString(R.string.drawer_save_refused)
            saveFeedbackSlot = slot
            saveFeedbackError = true
            LogStore.log("game", "load state slot $slot recusado: ${file.name}")
            return
        }
        saveFeedback = appContext.getString(R.string.drawer_load_pending)
        saveFeedbackSlot = slot
        saveFeedbackError = false
        beginSavePoll(slot, isLoad = true)
        LogStore.log("game", "load state slot $slot enfileirado: ${file.name}")
    }

    /** Apaga estado + miniatura do slot (não mexe na sessão ativa). */
    fun deleteSlot(slot: Int) {
        if (saveBusySlot != null) return
        val game = activeGame ?: return
        runCatching { deleteSaveSlot(appContext, game, slot) }
        if (saveFeedbackSlot == slot) clearSaveFeedback()
        refreshSaveSlots()
        LogStore.log("game", "save state slot $slot apagado")
    }

    private fun beginSavePoll(slot: Int, isLoad: Boolean) {
        mainHandler.removeCallbacks(savePollRunnable)
        val immediate = runCatching { NativeBridge.nativeSaveStateResult() }.getOrDefault("")
        val parsed = parseNativeSaveResult(immediate)
        savePollSeq = parsed?.seq ?: 0L
        savePollSlot = slot
        savePollIsLoad = isLoad
        savePollDeadline = SystemClock.elapsedRealtime() + SAVE_TIMEOUT_MS
        saveBusySlot = slot
        saveBusyIsLoad = isLoad
        mainHandler.postDelayed(savePollRunnable, SAVE_POLL_INTERVAL_MS)
    }

    /**
     * Lê o resultado estruturado do núcleo a cada [SAVE_POLL_INTERVAL_MS]
     * enquanto há um pedido em andamento. Antes o status só era lido no
     * `refreshConfig` (a cada 5 s, junto do `refreshStats`) e o drawer
     * ficava preso em "Carregando estado…" até o usuário tocar em Retomar:
     * agora o resultado chega em ~100 ms, o slot é atualizado e um load
     * bem-sucedido sinaliza a GameScreen para fechar o drawer e retomar.
     */
    private fun pollSaveRequest() {
        val busySlot = saveBusySlot ?: return
        val raw = runCatching { NativeBridge.nativeSaveStateResult() }.getOrDefault("")
        val result = parseNativeSaveResult(raw)
        if (result != null && result.seq == savePollSeq && result.isTerminal) {
            finishSaveRequest(result)
            return
        }
        if (SystemClock.elapsedRealtime() >= savePollDeadline) {
            mainHandler.removeCallbacks(savePollRunnable)
            saveBusySlot = null
            saveBusyIsLoad = false
            saveFeedback = appContext.getString(R.string.saves_timeout)
            saveFeedbackSlot = busySlot
            saveFeedbackError = true
            refreshSaveSlots()
            LogStore.log("game", "save/load slot $busySlot: tempo esgotado")
            return
        }
        mainHandler.postDelayed(savePollRunnable, SAVE_POLL_INTERVAL_MS)
    }

    private fun finishSaveRequest(result: NativeSaveResult) {
        mainHandler.removeCallbacks(savePollRunnable)
        val slot = savePollSlot
        val isLoad = savePollIsLoad
        saveBusySlot = null
        saveBusyIsLoad = false
        val ok = result.isOk
        val human = when {
            ok -> "${result.op} ok: ${result.path}"
            result.state == "cancelado" -> "cancelado: ${result.detail}"
            else -> "${result.op} falhou (${result.path}): ${result.detail}"
        }
        LogStore.log("native", human)
        refreshSaveSlots()
        when {
            ok && isLoad -> {
                saveFeedback = appContext.getString(R.string.saves_loaded_slot, slot)
                saveFeedbackSlot = slot
                saveFeedbackError = false
                loadCompletedToken += 1
            }
            ok -> {
                saveFeedback = appContext.getString(R.string.saves_saved_slot, slot)
                saveFeedbackSlot = slot
                saveFeedbackError = false
            }
            else -> {
                saveFeedback = appContext.getString(
                    if (isLoad) R.string.drawer_load_failed else R.string.drawer_save_failed,
                )
                saveFeedbackSlot = slot
                saveFeedbackError = true
            }
        }
    }

    private fun cancelSaveRequest() {
        mainHandler.removeCallbacks(savePollRunnable)
        saveBusySlot = null
        saveBusyIsLoad = false
        savePollSeq = 0L
    }

    /**
     * Pressão de memória (ACHADO-046): repassa ao núcleo (solta
     * caches entre fatias) e, no nível crítico, pausa o jogo.
     */
    fun onTrimMemory(level: Int) {
        LogStore.log("game", "onTrimMemory level=$level")
        runCatching { NativeBridge.nativeTrimMemory(level) }
        // NÃO pausar por trim: TRIM_MEMORY_UI_HIDDEN (20) e
        // BACKGROUND (40) disparam com o app em uso (seletor de
        // arquivos, drawer) e nada retomava o jogo depois — tela
        // congelada branca com present_ok=0 (reteste 2026-12-18).
        // Pressão de memória só solta caches no núcleo; pausa é
        // decisão do usuário (drawer) ou do ON_PAUSE da Activity.
    }

    /**
     * Encerra a sessão e volta a Idle, sem bloquear a main thread.
     * Seguro para chamar várias vezes (inclusive de `onDestroy`).
     * Se a thread nativa demorar a morrer, ela fica com o reaper: a
     * biblioteca continua usável e o próximo [prepare] enfileira o
     * start em vez de falhar.
     */
    fun stop() {
        cancelSaveRequest()
        clearSaveFeedback()
        requestStop()
        launchGame = null
        launchSettings = null
        activeGame = null
        saveSlots = emptyList()
        state = GameRuntimeState.Idle
        ensureReaper()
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
        // Janela deslizante de 2s (ver FpsEstimator): a contagem por
        // janela fixa de 500ms marcava 0 espúrio a ~5 fps — qualquer
        // janela sem um Present completo (stall de 600ms–1s) dava 0.
        val currentFps = fpsEstimator.sample(now, frames)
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
        // Periódico (a cada refresh, ~5 s) e só quando muda: se a
        // thread do guest travar dentro do driver, o último BEGIN
        // sem END do anel de diagnóstico aparece no log mesmo sem a
        // sessão encerrar — antes só o 1º status era logado e o
        // final só na morte da thread, então um hang não deixava
        // evidência nenhuma.
        run {
            val present = runCatching { NativeBridge.nativePresentStatus() }.getOrDefault("")
            if (present.isNotBlank() && present != lastPresentStatus) {
                lastPresentStatus = present
                presentStatusLogged = true
                LogStore.log("native", present)
            }
        }
        // Status do áudio (só uma vez por sessão, quando o backend decide):
        // "aaudio <taxa>Hz ..." ou "pull <taxa>Hz (AAudio falhou: ...)".
        // "parado" ainda não é decisão — espera a próxima leitura.
        if (!audioStatusLogged) {
            val audio = runCatching { NativeBridge.nativeAudioStatus() }.getOrDefault("")
            if (audio.startsWith("aaudio") || audio.startsWith("pull")) {
                audioStatusLogged = true
                LogStore.log("native", "audio: $audio")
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

    /**
     * Pede a parada da sessão atual SEM bloquear quem chama (main
     * thread): avisa o núcleo, desliga o dreno de áudio e invalida a
     * geração. Quem espera as threads morrerem é o reaper
     * ([ensureReaper]), numa thread de fundo.
     *
     * Por que não join aqui: a thread nativa só checa o flag de stop
     * ENTRE fatias de 5M instruções, e dentro da fatia um Present pode
     * esperar imagem/fence do swapchain. Com a sessão pausada e a
     * superfície morrendo (sair do jogo, background), essa espera pode
     * passar de segundos — o join na main congelava a UI (ANR "não
     * está respondendo"), impedia até o `surfaceDestroyed` de ser
     * entregue (ele vem pela main) e, ao estourar o orçamento, o
     * próximo start era recusado com "sessão anterior ainda
     * encerrando" para sempre. Agora: stop é instantâneo, o start
     * seguinte enfileira em Preparing e sai sozinho quando a thread
     * antiga morre (as esperas do Vulkan também ganharam timeout —
     * ver `acquire_swap_image`/`wait_pending` no emu-gpu).
     */
    private fun requestStop() {
        generation.incrementAndGet()
        mainHandler.removeCallbacks(startRunnable)
        // Para o dreno de áudio antes do núcleo (o `nativeStop` do Rust
        // fecha o stream; o dreno não deve mais ler depois disso).
        // Interrupt acorda os sleeps do dreno (até 1 s no retry); quem
        // confirma a morte é o reaper, sem travar a UI.
        audioDrainToken?.set(false)
        audioDrainThread?.interrupt()
        audioPaused.set(false)
        val wasActive = state is GameRuntimeState.Running ||
            state is GameRuntimeState.Paused ||
            state is GameRuntimeState.Preparing
        if (wasActive) logFinalStatusOnDeath = true
        // SEMPRE avisa o núcleo quando havia sessão (ACHADO-046): o
        // prepare antigo passava notifyNative=false e a thread velha
        // seguia rodando por cima da nova. O nativeStop também limpa
        // o flag de pausa — sessão pausada parada não fica presa no
        // sleep de pausa do loop.
        if (wasActive || thread?.isAlive == true) {
            runCatching { NativeBridge.nativeStop() }
        }
        fpsEstimator.reset()
    }

    /**
     * Garante um reaper esperando o loop nativo + dreno atuais. Ao
     * morrerem, a main limpa as referências, loga o status final e,
     * se houver launch enfileirado ([prepare] durante o encerramento),
     * dispara o start. Sem sobreposição: nenhum `nativeStart` novo
     * roda com a thread antiga viva (estado global do núcleo).
     */
    private fun ensureReaper() {
        if (reaperThread?.isAlive == true) return
        val emuThread = thread?.takeIf { it.isAlive }
        val audioThread = audioDrainThread?.takeIf { it.isAlive }
        if (emuThread == null && audioThread == null) {
            // Nada vivo: limpa referências mortas e loga na hora.
            onThreadsDead(thread, audioDrainThread)
            return
        }
        reaperThread = Thread({
            // Join sem timeout, mas fora da main: se a thread nativa
            // estiver presa numa espera do driver, a UI segue viva e
            // o start enfileirado só sai quando ela realmente morrer.
            emuThread?.join()
            audioThread?.join()
            mainHandler.post { onThreadsDead(emuThread, audioThread) }
        }, "mdg-emu-reaper").also {
            it.isDaemon = true
            it.start()
        }
    }

    /** Main thread: as threads da sessão anterior morreram. */
    private fun onThreadsDead(emuThread: Thread?, audioThread: Thread?) {
        reaperThread = null
        if (thread === emuThread) thread = null
        if (audioDrainThread === audioThread) {
            audioDrainThread = null
            audioDrainToken = null
        }
        if (logFinalStatusOnDeath) {
            logFinalStatusOnDeath = false
            logFinalSessionStatus()
        }
        gpuStatusLogged = false
        presentStatusLogged = false
        lastPresentStatus = ""
        jitStatusLogged = false
        audioStatusLogged = false
        // Launch enfileirado durante o encerramento: agora pode sair.
        if (state is GameRuntimeState.Preparing && launchGame != null) {
            maybeStart()
        }
    }

    private fun logFinalSessionStatus() {
        // Status final do Present (totais da sessão): fecha o diagnóstico
        // da tela branca mesmo que o primeiro log não tenha aparecido.
        // O resumo de CPU vai anexado a ele quando há Present.
        val present = runCatching { NativeBridge.nativePresentStatus() }.getOrDefault("")
        if (present.isNotBlank()) LogStore.log("native", present)
        // Sem Present (sem GPU), o resumo de CPU não tem onde ir: loga
        // sozinho — é o diagnóstico de onde o JIT rodou (núcleo,
        // cluster, migrações, afinidade) na sessão sem apresentação.
        if (present.isBlank()) {
            val cpu = runCatching { NativeBridge.nativeCpuStatus() }.getOrDefault("")
            if (cpu.isNotBlank()) LogStore.log("native", "cpu: $cpu")
        }
        LogStore.log("game", "sessão encerrada")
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
        // Sessão anterior ainda encerrando: o reaper chama maybeStart
        // de novo quando as threads morrerem (sem sobreposição).
        if (thread?.isAlive == true || audioDrainThread?.isAlive == true) return
        thread = null
        audioDrainThread = null
        audioDrainToken = null

        val config = settings.resolution.toPixelSize(
            surfaceWidth.coerceAtLeast(1),
            surfaceHeight.coerceAtLeast(1),
        )
        // O núcleo Rust usa caminhos POSIX. Resolvemos o `.exe` real a partir da
        // tree URI SAF (exige "todos os arquivos"); sem isso o jogo não inicia e
        // o overlay fica em `inst 0 • Interp`.
        val context = appContext
        val folderUri = settings.gameFolderUri?.toUri()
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
            NativeBridge.nativeSetNativeLibDir(appContext.applicationInfo.nativeLibraryDir)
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
        state = GameRuntimeState.Running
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
        startAudioDrain()
    }

    /**
     * Dreno de áudio do modo Pull: só faz alguma coisa se o Rust decidir que
     * o AAudio falhou (`nativeAudioNeedsPull()`). A thread vive a sessão
     * inteira dormindo em `needsPull` — o AAudio pode cair para Pull no meio
     * da sessão se a reabertura após desconexão falhar — e só cria o
     * AudioTrack quando o Pull é confirmado. O `write()` bloqueia quando o
     * buffer do track está cheio, então o loop é naturalmente limitado pela
     * taxa de reprodução; em pausa, não drena (a posição no Rust congela
     * junto).
     */
    private fun startAudioDrain() {
        if (audioDrainThread?.isAlive == true) return
        val token = AtomicBoolean(true)
        audioDrainToken = token
        audioDrainThread = Thread({
            var audioTrack: AudioTrack? = null
            val buf = ShortArray(PULL_CHUNK_SAMPLES)
            // Instrumentação por segundo (vai ao log exportado): sem
            // isto o log só tinha 2 linhas de áudio e underrun/drift
            // eram invisíveis no reteste. As janelas de 1 s são
            // AGREGADAS (1 linha a cada 10 s, `pull 10s ...`): 1
            // linha/s evictava o boot do LogStore/anel em ~5 min.
            // Emissão imediata: 1ª janela e janela com
            // underrun/write_err (a anomalia do reteste).
            var statWindowStart = SystemClock.elapsedRealtime()
            var statWrittenFrames = 0L
            var statWriteErr = 0
            var statShortReads = 0
            var statEmptyReads = 0
            var statUnderrunsPrev = 0
            var aggWindows = 0
            var aggWrittenFrames = 0L
            var aggUnderruns = 0
            var aggWriteErr = 0
            var aggShortReads = 0
            var aggEmptyReads = 0
            var aggEmittedOnce = false
            var totalWrittenFrames = 0L
            var trackPaused = false
            try {
                while (token.get()) {
                    if (!runCatching { NativeBridge.nativeAudioNeedsPull() }.getOrDefault(false)) {
                        Thread.sleep(200)
                        continue
                    }
                    if (audioTrack == null) {
                        audioTrack = createPullTrack(token) ?: run {
                            // Sem AudioTrack (taxa inválida, sem recurso):
                            // tenta de novo em 1 s em vez de girar.
                            Thread.sleep(1_000)
                            null
                        }
                        if (audioTrack == null) continue
                        statUnderrunsPrev = runCatching { audioTrack.underrunCount }.getOrDefault(0)
                    }
                    if (audioPaused.get()) {
                        // Pausa de verdade: sem pause+flush o track
                        // continuava tocando o buffer (~250 ms) com o
                        // jogo pausado e o resume saía dessincronizado.
                        if (!trackPaused) {
                            runCatching { audioTrack.pause() }
                            runCatching { audioTrack.flush() }
                            trackPaused = true
                        }
                        Thread.sleep(50)
                        continue
                    }
                    if (trackPaused) {
                        runCatching { audioTrack.play() }
                        trackPaused = false
                    }
                    val frames = runCatching {
                        NativeBridge.nativeAudioRead(buf, 0, buf.size)
                    }.getOrDefault(0)
                    if (frames > 0) {
                        if (frames * 2 < buf.size) statShortReads++
                        val written = runCatching {
                            audioTrack.write(buf, 0, frames * 2)
                        }.getOrDefault(-1)
                        if (written < frames * 2) {
                            statWriteErr++
                        } else {
                            statWrittenFrames += frames
                            totalWrittenFrames += frames
                        }
                    } else {
                        statEmptyReads++
                        Thread.sleep(5)
                    }
                    val nowMs = SystemClock.elapsedRealtime()
                    if (nowMs - statWindowStart >= 1_000) {
                        val underruns = runCatching { audioTrack.underrunCount }.getOrDefault(0)
                        val head = runCatching {
                            audioTrack.playbackHeadPosition.toLong() and 0xFFFF_FFFFL
                        }.getOrDefault(0L)
                        val windowUnderruns = underruns - statUnderrunsPrev
                        aggWindows++
                        aggWrittenFrames += statWrittenFrames
                        aggUnderruns += windowUnderruns
                        aggWriteErr += statWriteErr
                        aggShortReads += statShortReads
                        aggEmptyReads += statEmptyReads
                        val anomaly = windowUnderruns > 0 || statWriteErr > 0
                        if (!aggEmittedOnce || anomaly || aggWindows >= 10) {
                            LogStore.log(
                                "audio",
                                "pull ${aggWindows}s written_frames=$aggWrittenFrames " +
                                    "underruns=$aggUnderruns " +
                                    "write_err=$aggWriteErr short_reads=$aggShortReads " +
                                    "empty_reads=$aggEmptyReads " +
                                    "buffered_frames=${totalWrittenFrames - head}",
                            )
                            aggWindows = 0
                            aggWrittenFrames = 0
                            aggUnderruns = 0
                            aggWriteErr = 0
                            aggShortReads = 0
                            aggEmptyReads = 0
                            aggEmittedOnce = true
                        }
                        statWindowStart = nowMs
                        statWrittenFrames = 0
                        statWriteErr = 0
                        statShortReads = 0
                        statEmptyReads = 0
                        statUnderrunsPrev = underruns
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

    /**
     * Cria o AudioTrack do modo Pull na taxa do Rust (fixa, 48 kHz — o
     * `nativeAudioRateReady()` já é verdadeiro quando o Pull é confirmado,
     * mas a espera é mantida por segurança). `null` se não der para criar
     * (o dreno tenta de novo).
     */
    private fun createPullTrack(token: AtomicBoolean): AudioTrack? {
        val deadline = SystemClock.elapsedRealtime() + 2_000
        while (token.get() && SystemClock.elapsedRealtime() < deadline) {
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
        // ~250 ms de buffer (estéreo i16), no mínimo o mínimo do sistema.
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
        /** Intervalo de leitura do resultado de save/load enquanto há pedido. */
        const val SAVE_POLL_INTERVAL_MS = 100L
        /** Prazo máximo para o núcleo concluir um save/load (o loop é pausado entre fatias). */
        const val SAVE_TIMEOUT_MS = 30_000L
    }
}
