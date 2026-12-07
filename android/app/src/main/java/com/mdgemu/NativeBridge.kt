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
 * - `nativeGetConfig() -> IntArray`: `[cpuPedido, cpuEfetivo, w, h, fps,
 *   jitSuportado]`. É a leitura de volta que comprova o que o núcleo aceitou.
 * - `nativeInput(control, pressed)`: entrada (o backend Android ainda não
 *   encaminha ao guest; ver docs/redesign/configuracoes-matriz.md).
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

    external fun nativeResume()

    // --- Superfície ----------------------------------------------------------

    external fun nativeSurfaceChanged(surface: Surface, width: Int, height: Int)

    external fun nativeSurfaceDestroyed()

    // --- Configurações -------------------------------------------------------

    external fun nativeSetFpsLimit(fps: Int)

    external fun nativeResize(width: Int, height: Int)

    external fun nativeSetCpuMode(mode: Int)

    /** Caminho do driver Vulkan personalizado (`.so` Turnip); `null` = sistema. */
    external fun nativeSetDriverPath(path: String?)

    /** `[cpuPedido, cpuEfetivo, width, height, fps, jitSuportado]`. */
    external fun nativeGetConfig(): IntArray

    // --- Entrada -------------------------------------------------------------

    external fun nativeInput(control: Int, pressed: Boolean)

    // --- Diagnóstico ---------------------------------------------------------

    external fun nativeVersion(): String

    /** Motivo da última falha de início ("" se nenhuma). */
    external fun nativeLastError(): String

    /** `[instruções executadas, quadros, modo]` — para o overlay. */
    external fun nativeStats(): LongArray

    external fun nativeFrameTick()
}
