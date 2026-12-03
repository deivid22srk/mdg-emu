package com.mdgemu

import android.content.Context
import android.content.SharedPreferences
import android.net.Uri

/**
 * Preferências persistidas do app.
 *
 * A filosofia é "zero-fuss": só guardamos o essencial — a pasta do jogo
 * escolhida pelo usuário e as duas opções de configuração (limite de FPS e
 * resolução). Nada de dezenas de toggles.
 *
 * A URI da pasta é persistida de forma durável (SAF), então sobrevive a
 * reinícios do app e do aparelho.
 */
class GamePreferences(context: Context) {

    private val prefs: SharedPreferences =
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    /** URI da pasta que contém o Game.exe, ou `null` se ainda não escolhida. */
    var gameFolderUri: String?
        get() = prefs.getString(KEY_GAME_URI, null)
        set(value) {
            prefs.edit().putString(KEY_GAME_URI, value).apply()
        }

    /** Limite de FPS alvo (0 = ilimitado). Padrão: 60. */
    var fpsLimit: Int
        get() = prefs.getInt(KEY_FPS, DEFAULT_FPS)
        set(value) {
            prefs.edit().putInt(KEY_FPS, value).apply()
        }

    /**
     * Resolução interna de renderização.
     * Valores: [Resolution.NATIVE], [Resolution.P720], [Resolution.P540],
     * [Resolution.P480]. Padrão: nativa.
     */
    var resolution: Resolution
        get() = Resolution.fromId(prefs.getString(KEY_RESOLUTION, Resolution.NATIVE.id))
        set(value) {
            prefs.edit().putString(KEY_RESOLUTION, value.id).apply()
        }

    /** Converte a URI salva em [Uri], ou `null`. */
    val gameFolder: Uri?
        get() = gameFolderUri?.let(Uri::parse)

    /** Último `.exe` escolhido (relativo à raiz da tree), para "continuar". */
    var lastExe: String?
        get() = prefs.getString(KEY_LAST_EXE, null)
        set(value) {
            prefs.edit().putString(KEY_LAST_EXE, value).apply()
        }

    companion object {
        private const val PREFS_NAME = "mdg_emu_prefs"
        private const val KEY_GAME_URI = "game_folder_uri"
        private const val KEY_LAST_EXE = "last_exe"
        private const val KEY_FPS = "fps_limit"
        private const val KEY_RESOLUTION = "resolution"
        const val DEFAULT_FPS = 60
    }
}

/**
 * Resolução interna de renderização apresentada ao backend Rust.
 *
 * `width`/`height` são 0 quando a opção é "nativa" (o backend decide pelo
 * tamanho real da superfície).
 */
enum class Resolution(val id: String, val width: Int, val height: Int) {
    NATIVE("native", 0, 0),
    P720("720p", 1280, 720),
    P540("540p", 960, 540),
    P480("480p", 854, 480);

    companion object {
        fun fromId(id: String?): Resolution =
            entries.firstOrNull { it.id == id } ?: NATIVE
    }
}
