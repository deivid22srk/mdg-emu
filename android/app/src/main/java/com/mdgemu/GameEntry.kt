package com.mdgemu

import android.net.Uri

/**
 * Um jogo detectado na pasta escolhida pelo usuário.
 *
 * A pasta do jogo pode conter um ou vários `.exe` (jogo, launcher, setup). Nós
 * procuramos os que "parecem" jogos e escondemos instaladores/desinstaladores.
 *
 * @param name        nome amigável mostrado na lista.
 * @param relativeExe caminho do `.exe` relativo à raiz da tree (ex.: "Game/Game.exe").
 * @param coverUri    URI da capa encontrada ao lado do exe, ou `null`.
 * @param iconUri     URI do ícone extraído do PE (PNG no cache do app), ou `null`.
 * @param folderLabel rótulo da pasta (para a capa gerada).
 */
data class GameEntry(
    val name: String,
    val relativeExe: String,
    val coverUri: Uri? = null,
    val iconUri: Uri? = null,
    val folderLabel: String = "",
) {
    /** Chave estável para persistir a seleção. */
    val key: String get() = relativeExe

    /** Iniciais para a capa gerada quando não há imagem. */
    val initials: String
        get() {
            val words = name.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }
            return when {
                words.isEmpty() -> "?"
                words.size == 1 -> words[0].take(2).uppercase()
                else -> (words[0].take(1) + words[1].take(1)).uppercase()
            }
        }
}
