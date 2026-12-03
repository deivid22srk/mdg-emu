package com.mdgemu

import android.view.Surface

/**
 * Ponte JNI mínima com o núcleo em Rust (`libemu.so`).
 *
 * ## Contrato com o lado Rust
 *
 * O crate que produz a `.so` deve ser `crate-type = ["cdylib"]` e exportar,
 * com `#[no_mangle] pub extern "system"` (ou `"C"`), os símbolos abaixo. Como
 * o pacote é `com.mdgemu` e a classe é `NativeBridge`, os nomes JNI são:
 *
 * ```
 * Java_com_mdgemu_NativeBridge_nativeStart
 * Java_com_mdgemu_NativeBridge_nativeStop
 * Java_com_mdgemu_NativeBridge_nativePause
 * Java_com_mdgemu_NativeBridge_nativeResume
 * Java_com_mdgemu_NativeBridge_nativeSurfaceChanged
 * Java_com_mdgemu_NativeBridge_nativeSurfaceDestroyed
 * Java_com_mdgemu_NativeBridge_nativeSetFpsLimit
 * Java_com_mdgemu_NativeBridge_nativeResize
 * Java_com_mdgemu_NativeBridge_nativeInput
 * Java_com_mdgemu_NativeBridge_nativeVersion
 * ```
 *
 * Assinaturas (JNI, em Rust com `jni` crate):
 * - `nativeStart(env, _this, surface: JObject, game_path: JString, fps: jint,
 *   width: jint, height: jint) -> jboolean`
 *   Recebe um `android.view.Surface`; o Rust obtém o `ANativeWindow*` com
 *   `ANativeWindow_fromSurface(env, surface)`. **Bloqueia** enquanto o jogo
 *   roda (loop principal), por isso a UI a chama numa thread própria.
 * - `nativeStop(env, _this)` — encerra o jogo e libera o `ANativeWindow`.
 * - `nativePause` / `nativeResume` — pausa/retoma o loop.
 * - `nativeSurfaceChanged(env, _this, surface: JObject, w: jint, h: jint)` —
 *   a superfície foi recriada/redimensionada (rotação); recria a swapchain.
 * - `nativeSurfaceDestroyed(env, _this)` — a superfície vai sumir; solta a
 *   swapchain antes do `Surface` ser destruído.
 * - `nativeSetFpsLimit(fps: jint)` — 0 = ilimitado.
 * - `nativeResize(w: jint, h: jint)` — resolução interna (0,0 = nativa).
 * - `nativeInput(control: jint, pressed: jboolean)` — ver [EmuInput].
 * - `nativeVersion() -> jstring` — versão do núcleo.
 *
 * Enquanto o backend Android não existe (Fase 2 / M14), estes símbolos podem
 * ser implementados como no-ops; o app só os chama se `libemu.so` estiver
 * presente. Ver docs/ANDROID.md.
 *
 * ## Carregamento seguro
 *
 * `System.loadLibrary` é chamado uma vez no `init`. Se a `.so` não estiver no
 * APK (build sem o passo do cargo-ndk), [isAvailable] fica `false` e a UI
 * mostra uma mensagem em vez de crashar.
 */
object NativeBridge {

    /** Nome do arquivo: `libemu.so` (o carregador adiciona o prefixo/sufixo). */
    private const val LIB_NAME = "emu"

    /** `true` se `libemu.so` carregou neste processo. */
    var isAvailable: Boolean = false
        private set

    /** Mensagem de erro do carregamento, ou `null` em caso de sucesso. */
    var loadError: String? = null
        private set

    init {
        try {
            System.loadLibrary(LIB_NAME)
            isAvailable = true
        } catch (t: Throwable) {
            // UnsatisfiedLinkError, se a .so não estiver empacotada.
            isAvailable = false
            loadError = t.message ?: t.toString()
        }
    }

    // --- Ciclo de vida -------------------------------------------------------

    /** Inicia o jogo. Bloqueia; chame numa thread dedicada. */
    external fun nativeStart(
        surface: Surface,
        gamePath: String,
        fpsLimit: Int,
        width: Int,
        height: Int,
    ): Boolean

    /** Encerra o jogo e libera recursos nativos. */
    external fun nativeStop()

    /** Pausa o loop principal. */
    external fun nativePause()

    /** Retoma o loop principal. */
    external fun nativeResume()

    // --- Superfície ----------------------------------------------------------

    /** A superfície mudou de tamanho ou foi recriada. */
    external fun nativeSurfaceChanged(surface: Surface, width: Int, height: Int)

    /** A superfície será destruída; solte a swapchain. */
    external fun nativeSurfaceDestroyed()

    // --- Configurações -------------------------------------------------------

    /** Limite de FPS (0 = ilimitado). */
    external fun nativeSetFpsLimit(fps: Int)

    /** Resolução interna de renderização (0,0 = nativa). */
    external fun nativeResize(width: Int, height: Int)

    // --- Entrada -------------------------------------------------------------

    /** Estado de um controle. `control` segue [EmuInput]. */
    external fun nativeInput(control: Int, pressed: Boolean)

    // --- Diagnóstico ---------------------------------------------------------

    /** Versão do núcleo, para exibir em "sobre". */
    external fun nativeVersion(): String

    /** `[instruções executadas, quadros]` — para o overlay de estatísticas. */
    external fun nativeStats(): LongArray

    /** Marca um quadro do overlay (mantém o contador de FPS ativo). */
    external fun nativeFrameTick()
}
