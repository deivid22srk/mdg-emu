package com.mdgemu

import android.view.Surface

/**
 * Ponte JNI mínima com o núcleo em Rust (`libemu.so`).
 *
 * ## Contrato com o lado Rust
 *
 * O crate `emu-android-jni` exporta os símbolos abaixo. Como o pacote é
 * `com.mdgemu` e a classe é `NativeBridge`, os nomes JNI são
 * `Java_com_mdgemu_NativeBridge_<metodo>`.
 *
 * - `nativeStart(surface, gamePath, fps, width, height) -> Boolean`: bloqueia
 *   enquanto o jogo roda; deve ser chamada numa thread dedicada.
 * - `nativeStop`, `nativePause`, `nativeResume`.
 * - `nativeSurfaceChanged(surface, w, h)`, `nativeSurfaceDestroyed`.
 * - `nativeSetFpsLimit(fps)`: 0 = sem limite.
 * - `nativeResize(w, h)`: resolução interna (0,0 = nativa).
 * - `nativeSetCpuMode(mode)`: 0 = interpretador, 1 = JIT.
 * - `nativeSetDriverPath(path)`: caminho do driver Vulkan personalizado
 *   (Turnip/AdrenoTools, `.so` extraído); `null`/vazio = driver do sistema.
 *   Deve ser chamada antes de `nativeStart`; vale no próximo início.
 * - `nativeSetCmdlineArgs(args)`: argumentos de linha de comando do jogo
 *   (ex.: `"-C2"` para o Antz, que exige `-C<n>` e sai com 123 sem ele);
 *   `null`/vazio = nenhum. Deve ser chamada antes de `nativeStart`; vale
 *   no próximo início (vira `Machine::cmdline_args`, como o `EMU_CMDLINE`).
 * - `nativeSetAffinity(spec)`: afinidade da thread do emulador (`"prime"`,
 *   `"big"`, `"little"`, `"7"`, `"4-7"`); `null`/vazio = vale `EMU_AFFINITY`.
 *   Deve ser chamada antes de `nativeStart`; vale no próximo início.
 *   Opt-in: sem spec e sem variável, a thread roda sem afinidade.
 * - `nativeCpuStatus() -> String`: resumo da amostragem de CPU da thread
 *   do emulador (`"cpu=7:58% … prime:58% … migr:3 …"` + o relatório de
 *   afinidade, quando há); "" sem amostras. É o diagnóstico de onde o JIT
 *   roda — o `eprintln` do Rust não chega ao logcat.
 * - `nativeGetConfig() -> IntArray`: `[cpuPedido, cpuEfetivo, w, h, fps,
 *   jitSuportado]`. É a leitura de volta que comprova o que o núcleo aceitou.
 * - `nativeInput(control, pressed)`: entrada — o estado vai para o estado
 *   compartilhado de `emu-input` (botões); o encaminhamento ao guest é M14
 *   (ver docs/redesign/configuracoes-matriz.md).
 * - `nativeAxis(stick, x, y)`: eixos do analógico (`stick` é
 *   `EmuInput.STICK_LEFT` ou `STICK_RIGHT`; x/y em [-1, 1], com zona morta
 *   já aplicada no lado Kotlin). O símbolo existe em `emu-android-jni` e
 *   grava no estado compartilhado de `emu-input`; o encaminhamento ao guest
 *   é M14 — mesmo status de `nativeInput` hoje.
 * - `nativeKey(dik, pressed)`: tecla do teclado virtual (`dik` é o
 *   scan-code DirectInput, ex. `0x11` = DIK_W). Vai para o estado de 256
 *   bytes de `emu-input` (`set_key`) — o mesmo que o `GetDeviceState` do
 *   teclado devolve ao guest; é a ponte JNI do caminho de injeção de teclas
 *   que já existia no lado Rust (usado no desktop via `EMU_KEYS`).
 * - `nativeVersion()`, `nativeStats()`, `nativeFrameTick()`.
 *
 * ## Carregamento seguro
 *
 * `System.loadLibrary` é chamado uma vez no `init`. Se a `.so` não estiver no
 * APK (build sem o passo do cargo-ndk), [isAvailable] fica `false` e a UI
 * mostra uma mensagem em vez de crashar.
 */
object NativeBridge {

    private const val LIB_NAME = "emu"

    var isAvailable: Boolean = false
        private set

    var loadError: String? = null
        private set

    init {
        try {
            System.loadLibrary(LIB_NAME)
            isAvailable = true
        } catch (t: Throwable) {
            isAvailable = false
            loadError = t.message ?: t.toString()
        }
    }

    // --- Ciclo de vida -------------------------------------------------------

    external fun nativeStart(
        surface: Surface,
        gamePath: String,
        fpsLimit: Int,
        width: Int,
        height: Int,
    ): Boolean

    external fun nativeStop()

    external fun nativePause()

    /**
     * Modo de saída do gamepad virtual (0 = Gamepad/DirectInput, 1 =
     * Teclado/Mouse legado). No modo Gamepad o núcleo NÃO gera teclado
     * (A7); chamar quando o modo muda e ao abrir o jogo.
     */
    external fun nativeSetPadOutputMode(mode: Int)

    /**
     * Foco perdido sem pausar (A10): neutraliza o estado do gamepad
     * (eixos/botões) para nunca deixar botão preso.
     */
    external fun nativeInputFocusLost()

    external fun nativeResume()

    // --- Superfície ----------------------------------------------------------

    external fun nativeSurfaceChanged(surface: Surface, width: Int, height: Int)

    external fun nativeSurfaceDestroyed()

    // --- Save states / lifecycle (Fase 5) ------------------------------------

    /** Enfileira o save do estado p/ [path]; o loop executa entre fatias. */
    external fun nativeSaveState(path: String): Boolean

    /** Enfileira o load do estado de [path]; o loop executa entre fatias. */
    external fun nativeLoadState(path: String): Boolean

    /** Último resultado de save/load ("pendente", "save ok: ...", erro). */
    external fun nativeSaveStateStatus(): String

    /**
     * Último resultado de save/load em campos separados por US (`\u001f`):
     * `seq, state, op, path, detail`; `state` ∈ `pending|ok|error|cancelado`.
     * Vazio se nunca houve pedido.
     */
    external fun nativeSaveStateResult(): String

    /** Pressão de memória (onTrimMemory): o loop solta caches entre fatias. */
    external fun nativeTrimMemory(level: Int)

    // --- Configurações -------------------------------------------------------

    external fun nativeSetFpsLimit(fps: Int)

    external fun nativeResize(width: Int, height: Int)

    external fun nativeSetCpuMode(mode: Int)

    /** Caminho do driver Vulkan personalizado (`.so` Turnip); `null` = sistema. */
    external fun nativeSetDriverPath(path: String?)

    /** `ApplicationInfo.nativeLibraryDir`: onde estão `libadrenotools.so` e os hooks. */
    external fun nativeSetNativeLibDir(path: String)

    /** Argumentos de linha de comando do jogo (ex.: `"-C2"`); `null` = nenhum. */
    external fun nativeSetCmdlineArgs(args: String?)

    /** Afinidade da thread do emulador (`"prime"`, `"big"`, `"7"`, `"4-7"`); `null` = vale `EMU_AFFINITY`. */
    external fun nativeSetAffinity(spec: String?)

    /** Base do diretório de trabalho para escritas de jogos que rodam de um ISO (o `filesDir`); `null` = padrão. */
    external fun nativeSetIsoWorkDir(path: String?)

    /** `[cpuPedido, cpuEfetivo, width, height, fps, jitSuportado]`. */
    external fun nativeGetConfig(): IntArray

    // --- Entrada -------------------------------------------------------------

    external fun nativeInput(control: Int, pressed: Boolean)

    /** Eixos do analógico; ver o contrato no KDoc da classe. */
    external fun nativeAxis(stick: Int, x: Float, y: Float)

    /** Tecla do teclado virtual (scan-code DirectInput, 0..255); ver o contrato no KDoc da classe. */
    external fun nativeKey(dik: Int, pressed: Boolean)

    /**
     * Mouse por toque — posição ABSOLUTA (coords do guest; o Kotlin mapeia
     * o toque pelos limites do jogo na tela) + máscara de botões (bit 0 =
     * esquerdo, bit 1 = direito, bit 2 = meio). Vai para o estado
     * compartilhado de `emu-input` (`set_mouse_pos` + `set_mouse_button`);
     * o poll do núcleo posta `WM_MOUSEMOVE`/`WM_*BUTTONDOWN|UP`/
     * `WM_LBUTTONDBLCLK` ao guest e o DirectInput vê o delta relativo.
     */
    external fun nativeMouse(x: Int, y: Int, buttons: Int)

    /**
     * Mouse por toque — movimento RELATIVO (modo trackpad), em micks do
     * guest (o Kotlin já aplica sensibilidade/aceleração e a escala
     * tela-do-celular → tela-do-jogo). Vai para `emu_input::move_mouse`
     * (delta do DirectInput + avanço do cursor absoluto).
     */
    external fun nativeMouseMove(dx: Int, dy: Int)

    /**
     * Mouse por toque — botão (0 = esquerdo, 1 = direito, 2 = meio)
     * pressionado/solto, SEM tocar na posição do cursor (a transição
     * vira evento na fila de bordas do `emu-input`; as mensagens do
     * Win32 usam a posição corrente do cursor).
     */
    external fun nativeMouseButton(index: Int, pressed: Boolean)

    /** Roda do mouse em entalhes (positivo = para frente; ±120 = `WHEEL_DELTA`). */
    external fun nativeMouseWheel(notches: Int)

    /**
     * `[cursorSistemaVisível, 0]` — o contador de `ShowCursor` do HLE
     * (>= 0 = visível). O overlay do mouse desenha o cursor por software
     * SÓ quando o jogo não escondeu o cursor do sistema (senão o sprite
     * do jogo duplicaria o cursor).
     */
    external fun nativeMouseStatus(): IntArray

    // --- Áudio ---------------------------------------------------------------

    /** Pede áudio para a sessão (o Rust também instala sozinho no `nativeStart`). */
    external fun nativeAudioStart()

    /** Fecha o stream / desmarca o áudio (o Rust também desliga no `nativeStop`). */
    external fun nativeAudioStop()

    /** Pausa/retoma o stream (o Rust também pausa no `nativePause`). */
    external fun nativeAudioPause()

    external fun nativeAudioResume()

    /** Trava a taxa de saída (no-op: a taxa do modo Pull é fixa, 48 kHz). */
    external fun nativeAudioLockRate()

    /** Taxa do modo Pull em Hz (fixa, 48 kHz). */
    external fun nativeAudioRate(): Int

    /** A taxa do Pull é fixa — pronta assim que o modo Pull é confirmado. */
    external fun nativeAudioRateReady(): Boolean

    /** O AAudio falhou e o Kotlin deve drenar via AudioTrack (`nativeAudioRead`). */
    external fun nativeAudioNeedsPull(): Boolean

    /** Uma linha de diagnóstico do backend de áudio. */
    external fun nativeAudioStatus(): String

    /** Drena até `len` amostras no `ShortArray`; devolve os FRAMES drenados. */
    external fun nativeAudioRead(buf: ShortArray, offset: Int, len: Int): Int

    // --- Diagnóstico ---------------------------------------------------------

    external fun nativeVersion(): String

    /** Motivo da última falha de início ("" se nenhuma). */
    external fun nativeLastError(): String

    /** Resultado da inicialização do Vulkan ("" se ainda não tentou). */
    external fun nativeGpuStatus(): String

    /** Contadores do Present com superfície ("" sem superfície ou antes do primeiro Present). */
    external fun nativePresentStatus(): String

    /** Anel completo de diagnóstico da sessão (export); "" se vazio. */
    external fun nativeDiagLog(): String

    /** Resumo da amostragem de CPU da thread do emulador ("" sem amostras): núcleo, cluster, migrações e afinidade. */
    external fun nativeCpuStatus(): String

    /** Resultado da sondagem do JIT ("" se o JIT não foi pedido): qual método de mapeamento funcionou ou o errno de cada método. */
    external fun nativeJitStatus(): String

    /** `[instruções executadas, quadros, modo]` — para o overlay. */
    external fun nativeStats(): LongArray

    external fun nativeFrameTick()
}
