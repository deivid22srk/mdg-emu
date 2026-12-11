package com.mdgemu.rnbridge

import android.view.View
import com.facebook.react.ReactPackage
import com.facebook.react.bridge.NativeModule
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.uimanager.ReactShadowNode
import com.facebook.react.uimanager.ViewManager

/**
 * Pacote RN do MDG Emu: registra os módulos nativos do shell (ponte de
 * estado/comandos e strings). Nenhum componente de UI nativo é registrado
 * aqui — a tela do jogo continua sendo hospedada nativamente pela
 * [com.mdgemu.MainActivity].
 */
class MdgPackage : ReactPackage {

    override fun createNativeModules(
        reactContext: ReactApplicationContext,
    ): List<NativeModule> = listOf(
        MdgBridgeModule(reactContext),
        MdgStringsModule(reactContext),
    )

    override fun createViewManagers(
        reactContext: ReactApplicationContext,
    ): List<ViewManager<View, ReactShadowNode<*>>> = emptyList()
}
