package com.mdgemu.rnbridge

import android.content.Context
import android.content.res.Configuration
import androidx.appcompat.app.AppCompatDelegate
import com.facebook.react.bridge.Promise
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.bridge.ReactContextBaseJavaModule
import com.facebook.react.bridge.ReactMethod
import com.mdgemu.R
import java.lang.reflect.Field

/**
 * Módulo de strings: devolve o mapa `nome → texto` da localidade vigente
 * (pt-BR padrão / values-en) e a localidade atual. O idioma continua
 * seguindo o sistema + app language do app (AppCompatDelegate).
 */
class MdgStringsModule(private val reactContext: ReactApplicationContext) :
    ReactContextBaseJavaModule(reactContext) {

    override fun getName(): String = "MdgStrings"

    /** Lista dos nomes de recursos de string (cacheada por processo). */
    private val stringNames: List<String> by lazy {
        val fields: Array<Field> = R.string::class.java.declaredFields
        fields.filter { it.type == Int::class.javaPrimitiveType }.map { it.name }
    }

    private fun stringsMap(context: Context): Map<String, String> =
        buildMap {
            for (name in stringNames) {
                val id = context.resources.getIdentifier(name, "string", context.packageName)
                if (id != 0) {
                    put(name, context.resources.getString(id))
                }
            }
        }

    @ReactMethod
    fun getStrings(promise: Promise) {
        val context = reactContext.currentContext ?: reactContext
        promise.resolve(stringsMap(context))
    }

    @ReactMethod
    fun getLocale(promise: Promise) {
        val locales = AppCompatDelegate.getApplicationLocales()
        if (!locales.isEmpty) {
            promise.resolve(locales.toLanguageTags())
            return
        }
        val configuration: Configuration = reactContext.resources.configuration
        promise.resolve(configuration.locales[0]?.toLanguageTag() ?: "pt-BR")
    }
}
