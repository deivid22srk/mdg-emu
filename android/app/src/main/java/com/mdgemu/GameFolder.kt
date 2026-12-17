package com.mdgemu

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.Settings
import androidx.documentfile.provider.DocumentFile
import androidx.core.net.toUri
import com.mdgemu.data.LogStore
import java.io.File

/**
 * Utilitários para a pasta do jogo escolhida pelo usuário via SAF
 * (`ACTION_OPEN_DOCUMENT_TREE`).
 *
 * O SAF entrega uma *tree URI*, não um caminho de arquivo real. O núcleo em
 * Rust usa `std::fs`/caminhos POSIX, então convertemos a tree URI para o
 * caminho real de armazenamento externo — isso exige **acesso a todos os
 * arquivos** (`MANAGE_EXTERNAL_STORAGE`), que o usuário concede em
 * Configurações. Assim o jogo roda **no lugar**, sem copiar nada para o app.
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

    /** O app tem a permissão de "todos os arquivos" (Android 11+)? */
    fun hasAllFilesAccess(context: Context): Boolean =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            Environment.isExternalStorageManager()
        } else {
            true
        }

    /** Intent para o usuário conceder "todos os arquivos". */
    fun allFilesAccessIntent(context: Context): Intent =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            Intent(
                Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                "package:${context.packageName}".toUri(),
            ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        } else {
            Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS)
                .setData("package:${context.packageName}".toUri())
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }

    /**
     * Garante o acesso a todos os arquivos (Android 11+), pedindo ao usuário se
     * necessário. Sem isso o núcleo não abre o jogo por caminho POSIX.
     *
     * O `FLAG_ACTIVITY_NEW_TASK` é obrigatório: sem ele, `startActivity` a
     * partir de um contexto de Application lança `AndroidRuntimeException` —
     * e o `runCatching` a engolia em silêncio, então o app "nunca pedia".
     */
    fun ensureAllFilesAccess(context: Context) {
        if (hasAllFilesAccess(context)) return
        runCatching { context.startActivity(allFilesAccessIntent(context)) }
            .onSuccess { LogStore.log("folder", "pedi acesso a todos os arquivos") }
            .onFailure { LogStore.log("folder", "não consegui pedir acesso: ${it.message}") }
    }

    /**
     * Converte uma tree URI SAF (`content://com.android.externalstorage.documents/tree/primary%3AGames`)
     * no caminho real (`/storage/emulated/0/Games`).
     *
     * Retorna `null` para provedores que não sejam o armazenamento externo
     * primário (aí não há caminho POSIX equivalente).
     */
    fun treeUriToPath(uri: Uri): String? {
        if (uri.authority != "com.android.externalstorage.documents") return null
        val docId = uri.lastPathSegment ?: return null
        val decoded = Uri.decode(docId) // "primary:Games/Madagascar"
        val parts = decoded.split(':', limit = 2)
        if (parts.size != 2) return null
        val (volume, relative) = parts
        val base = when (volume.lowercase()) {
            "primary" -> Environment.getExternalStorageDirectory().absolutePath
            "home" -> Environment.getExternalStorageDirectory().absolutePath
            else -> "/storage/$volume" // ex.: "1A2B-3C4D"
        }
        return if (relative.isBlank()) base else "$base/${relative.trim('/')}"
    }

    /**
     * Resolve o caminho real do `.exe` a partir da pasta escolhida e do
     * `relativeExe` (ex.: `Game/Game.exe`). `null` se não der para mapear.
     */
    fun resolveExePath(treeUri: Uri, relativeExe: String): String? {
        val root = treeUriToPath(treeUri) ?: return null
        val exe = File(root, relativeExe.replace('/', File.separatorChar))
        return if (exe.isFile) exe.absolutePath else null
    }

    /**
     * Caminho absoluto que seria usado para o `.exe`, mesmo que o arquivo não
     * exista por ele (útil para diagnosticar o erro de início). `null` só se
     * a pasta não mapear para um caminho POSIX.
     */
    fun resolveExeAttempt(treeUri: Uri, relativeExe: String): String? {
        val root = treeUriToPath(treeUri) ?: return null
        return File(root, relativeExe.replace('/', File.separatorChar)).absolutePath
    }

    /**
     * Procura o `.exe` na árvore SAF seguindo os segmentos do `relativeExe`;
     * se não achar no caminho exato, procura um `Game.exe` até 2 níveis.
     * Devolve o caminho relativo encontrado, ou `null`. Serve para reparar
     * uma entrada desatualizada e para distinguir "arquivo sumiu" de
     * "caminho POSIX não enxerga o arquivo".
     */
    fun findExeViaSaf(context: Context, treeUri: Uri, relativeExe: String): String? {
        val root = fromTree(context, treeUri) ?: return null
        val segments = relativeExe.split('/').filter { it.isNotBlank() }
        var dir: DocumentFile? = root
        for (seg in segments.dropLast(1)) {
            dir = dir?.findFile(seg)?.takeIf { it.isDirectory } ?: return null
        }
        val leaf = segments.lastOrNull() ?: return null
        if (dir?.findFile(leaf)?.takeIf { it.isFile } != null) return relativeExe
        return findGameExeRecursive(root, "", 0)
    }

    private fun findGameExeRecursive(dir: DocumentFile, prefix: String, depth: Int): String? {
        if (depth > 2) return null
        for (child in dir.listFiles()) {
            val name = child.name ?: continue
            if (child.isDirectory) {
                if (name.startsWith(".")) continue
                val childPrefix = if (prefix.isEmpty()) name else "$prefix/$name"
                findGameExeRecursive(child, childPrefix, depth + 1)?.let { return it }
            } else if (name.equals("game.exe", ignoreCase = true)) {
                return if (prefix.isEmpty()) name else "$prefix/$name"
            }
        }
        return null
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