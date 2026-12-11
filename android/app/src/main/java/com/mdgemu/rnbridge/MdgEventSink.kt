package com.mdgemu.rnbridge

import android.os.Handler
import android.os.Looper

/**
 * Canal de eventos Kotlin → JS. O módulo RN registra o emissor quando o
 * contexto React fica pronto; antes disso, emitir é um no-op (os snapshots
 * iniciais chegam via `MdgBridge.getState`).
 *
 * Eventos:
 * - `mdgState`  — snapshot JSON completo do estado observável (1 por mudança).
 * - `mdgEvent`  — eventos pontuais (`{"type": "gameExited"}` etc.).
 */
object MdgEventSink {

    @Volatile
    private var emitter: ((name: String, payload: String) -> Unit)? = null

    private val mainHandler = Handler(Looper.getMainLooper())

    /** Registrado por [MdgBridgeModule.initialize]. */
    fun register(emitter: (name: String, payload: String) -> Unit) {
        this.emitter = emitter
    }

    fun unregister(emitter: (name: String, payload: String) -> Unit) {
        if (this.emitter === emitter) {
            this.emitter = null
        }
    }

    /** Envia um evento nomeado com payload JSON serializado. */
    fun emit(name: String, payload: String) {
        val current = emitter ?: return
        mainHandler.post { current(name, payload) }
    }

    /** Envia um evento pontual (`mdgEvent`) com o tipo tipado. */
    fun emitEvent(type: String) {
        val payload = org.json.JSONObject().put("type", type).toString()
        emit("mdgEvent", payload)
    }
}
