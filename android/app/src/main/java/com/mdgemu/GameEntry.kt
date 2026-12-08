package com.mdgemu

import android.net.Uri

/**
 * Um jogo detectado na pasta escolhida pelo usuário.
 *
 * A pasta do jogo pode conter um ou vários `.exe` (jogo, launcher, setup).
 * Todos os `.exe` de uma mesma pasta formam UM jogo: a biblioteca mostra
 * uma única entrada por jogo, e o usuário pode trocar o executável que roda
 * (ver [executables] e a tela de configurações do jogo). Instaladores e
 * desinstaladores são escondidos pelo scanner ([GameGrouping]).
 *
 * @param name        nome amigável mostrado na lista.
 * @param relativeExe caminho do `.exe` selecionado, relativo à raiz da tree
 *                    (ex.: "Game/Game.exe"). É o `.exe` que vai rodar.
 * @param coverUri    URI da capa encontrada ao lado do exe, ou `null`.
 * @param iconUri     URI do ícone extraído do PE (PNG no cache do app), ou `null`.
 * @param folderLabel rótulo da pasta (para a capa gerada).
 * @param executables todos os `.exe` do jogo (caminhos relativos), com o
 *                    padrão primeiro. Vazio = só o [relativeExe] existe.
 */
data class GameEntry(
    val name: String,
    val relativeExe: String,
    val coverUri: Uri? = null,
    val iconUri: Uri? = null,
    val folderLabel: String = "",
    val executables: List<String> = emptyList(),
) {
    /** Pasta do jogo (primeiro segmento do caminho) — identidade do jogo. */
    val groupKey: String get() = GameGrouping.groupKeyOf(relativeExe)

    /** Chave estável para persistir a seleção (favoritos, recentes, overrides). */
    val key: String get() = groupKey

    /** Todos os executáveis do jogo (o selecionado sempre está na lista). */
    val allExecutables: List<String>
        get() = if (executables.isEmpty()) listOf(relativeExe) else executables

    /** Uma cópia com outro `.exe` selecionado (o resto — nome, capa, ícone — não muda). */
    fun withExecutable(relativeExe: String): GameEntry = copy(relativeExe = relativeExe)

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
