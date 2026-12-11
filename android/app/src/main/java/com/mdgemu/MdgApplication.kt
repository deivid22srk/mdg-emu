package com.mdgemu

import android.app.Application
import com.facebook.react.PackageList
import com.facebook.react.ReactApplication
import com.facebook.react.ReactHost
import com.facebook.react.ReactNativeApplicationEntryPoint.loadReactNative
import com.facebook.react.defaults.DefaultReactHost.getDefaultReactHost
import com.mdgemu.data.LogStore
import com.mdgemu.rnbridge.MdgPackage

/**
 * Application do MDG Emu — agora também inicializa o React Native
 * (bridgeless, New Architecture, Hermes).
 *
 * O carregamento de `libemu.so` acontece em [NativeBridge] (init do objeto,
 * quando o ViewModel toque nele pela primeira vez). Aqui registramos o
 * início do processo e preparamos o ReactHost com os pacotes nativos do app
 * ([MdgPackage]).
 */
class MdgApplication : Application(), ReactApplication {

    override val reactHost: ReactHost by lazy {
        getDefaultReactHost(
            context = applicationContext,
            packageList =
                PackageList(this).packages.apply {
                    // Módulos nativos do shell RN (ponte de estado + strings).
                    add(MdgPackage())
                },
        )
    }

    override fun onCreate() {
        super.onCreate()
        LogStore.log("app", "processo iniciado (pid=${android.os.Process.myPid()})")
        // Inicializa o RN (SoLoader + ReactHost bridgeless).
        loadReactNative(this)
    }
}
