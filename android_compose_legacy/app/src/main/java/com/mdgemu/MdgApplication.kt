package com.mdgemu

import android.app.Application
import com.mdgemu.data.LogStore

/**
 * Application do MDG Emu.
 *
 * Mantido simples: o carregamento de `libemu.so` acontece em [NativeBridge] e
 * a primeira tela decide se mostra aviso. Aqui só registramos o início do
 * processo no diário exportável.
 */
class MdgApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        LogStore.log("app", "processo iniciado (pid=${android.os.Process.myPid()})")
    }
}
