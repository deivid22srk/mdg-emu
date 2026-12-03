package com.mdgemu

import android.content.Context
import android.net.Uri
import androidx.documentfile.provider.DocumentFile

/**
 * Utilitários para a pasta do jogo escolhida pelo usuário via SAF
 * (`ACTION_OPEN_DOCUMENT_TREE`).
 *
 * O SAF entrega uma *tree URI*, não um caminho de arquivo real. Para ler os
 * arquivos por dentro é preciso passar pelo [DocumentFile] (ou por
 * `ContentResolver.openFileDescriptor`). O backend Rust (Fase 2) decide como
 * acessar os arquivos; aqui só resolvemos a pasta e damos um nome amigável.
 */
object GameFolder {

    /** Abre a tree URI como [DocumentFile], ou `null` se indisponível. */
    fun fromTree(context: Context, uri: Uri): DocumentFile? =
        try {
            DocumentFile.fromTreeUri(context, uri)
        } catch (_: Exception) {
            null
        }

    /**
     * Procura um `Game.exe` na raiz da pasta. Retorna `null` se não achar
     * (o jogo pode estar numa subpasta; o Rust faz a busca recursiva).
     */
    fun findGameExe(tree: DocumentFile): DocumentFile? =
        tree.listFiles().firstOrNull { file ->
            file.isFile && file.name?.equals("game.exe", ignoreCase = true) == true
        }

    /** Nome amigável da pasta: o último segmento da tree URI. */
    fun displayName(uri: Uri): String {
        val raw = uri.lastPathSegment ?: return "pasta do jogo"
        // Tree URIs vêm como "primary:Games/Madagascar" ou ".../tree/primary%3A...".
        val afterScheme = raw.substringAfterLast(':')
        val name = afterScheme.substringAfterLast('/')
        return name.ifBlank { "pasta do jogo" }
    }
}
