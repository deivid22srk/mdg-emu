package com.mdgemu

import android.content.Context
import android.net.Uri
import androidx.documentfile.provider.DocumentFile

/**
 * Varre a pasta escolhida (SAF) e monta a lista de jogos.
 *
 * Estratégia:
 *  1. procura `.exe` na raiz e até 2 níveis de subpastas;
 *  2. descarta instaladores/desinstaladores por nome;
 *  3. para cada `.exe`, tenta achar uma capa:
 *     - uma imagem com o mesmo nome base (`Game.jpg`);
 *     - `cover.png/jpg`, `folder.png/jpg`, `boxart.*` na mesma pasta;
 *     - a primeira imagem "solta" da pasta (se houver só uma).
 *
 * A leitura é síncrona; chame de uma thread de trabalho.
 */
object GameScanner {

    private val IMPAGE_EXT = listOf("png", "jpg", "jpeg", "webp", "bmp")
    private val EXCLUDE = listOf(
        "setup", "install", "unins", "uninstall", "vcredist", "dxsetup",
        "dxweb", "directx", "redist", "autorun", "launcher", "config",
        "graphicsetup",
    )

    /** Varre a árvore e devolve os jogos candidatos, ordenados por nome. */
    fun scan(context: Context, treeUri: Uri): List<GameEntry> {
        val root = GameFolder.fromTree(context, treeUri) ?: return emptyList()
        val out = ArrayList<GameEntry>()
        walk(root, "", 0, out)
        return out.sortedBy { it.name.lowercase() }
    }

    private fun walk(
        dir: DocumentFile,
        prefix: String,
        depth: Int,
        out: MutableList<GameEntry>,
    ) {
        if (depth > 2) return
        val children = dir.listFiles()
        // Primeiro passa: coleta exes e imagens desta pasta.
        val exes = ArrayList<Pair<DocumentFile, String>>()
        val images = ArrayList<DocumentFile>()
        val subdirs = ArrayList<DocumentFile>()
        for (child in children) {
            val name = child.name ?: continue
            if (child.isDirectory) {
                subdirs.add(child)
            } else {
                val ext = name.substringAfterLast('.', "").lowercase()
                if (ext == "exe") {
                    exes.add(child to name)
                } else if (ext in IMPAGE_EXT && !isIcon(name)) {
                    images.add(child)
                }
            }
        }

        for ((exe, fileName) in exes) {
            if (isExcluded(fileName)) continue
            val rel = if (prefix.isEmpty()) fileName else "$prefix/$fileName"
            val cover = findCover(exe, fileName, images)
            val label = fileName.substringBeforeLast('.')
            out.add(
                GameEntry(
                    name = prettyName(fileName),
                    relativeExe = rel,
                    coverUri = cover,
                    folderLabel = label,
                ),
            )
        }

        for (sub in subdirs) {
            val name = sub.name ?: continue
            if (name.startsWith(".")) continue
            val childPrefix = if (prefix.isEmpty()) name else "$prefix/$name"
            walk(sub, childPrefix, depth + 1, out)
        }
    }

    private fun isExcluded(fileName: String): Boolean {
        val base = fileName.substringBeforeLast('.').lowercase()
        return EXCLUDE.any { base.contains(it) }
    }

    private fun isIcon(name: String): Boolean {
        val n = name.lowercase()
        return n.startsWith("ic_") || n.contains("icon") || n.contains("launcher_icon")
    }

    private fun findCover(
        exe: DocumentFile,
        exeName: String,
        images: List<DocumentFile>,
    ): Uri? {
        val base = exeName.substringBeforeLast('.').lowercase()
        // 1. mesmo nome base.
        images.firstOrNull { it.name?.substringBeforeLast('.')?.lowercase() == base }
            ?.let { return it.uri }
        // 2. nomes usuais de capa.
        for (candidate in listOf("cover", "folder", "boxart", "box", "poster")) {
            images.firstOrNull {
                it.name?.substringBeforeLast('.')?.lowercase() == candidate
            }?.let { return it.uri }
        }
        // 3. pasta com uma única imagem dentro do próprio exe dir (única).
        if (images.size == 1) return images[0].uri
        // 4. capa ao lado do exe numa subpasta convencional.
        val parent = exe.parentFile
        if (parent != null) {
            for (folder in listOf("cover", "covers", "art", "artwork")) {
                val sub = parent.findFile(folder)
                if (sub != null && sub.isDirectory) {
                    sub.listFiles().firstOrNull {
                        val e = it.name?.substringAfterLast('.', "")?.lowercase()
                        it.isFile && e in IMPAGE_EXT
                    }?.let { return it.uri }
                }
            }
        }
        return null
    }

    /** "game.exe" -> "Game"; "mdg_game.exe" -> "Mdg Game". */
    private fun prettyName(fileName: String): String {
        val base = fileName.substringBeforeLast('.')
        return base
            .replace('_', ' ')
            .replace('-', ' ')
            .split(Regex("\\s+"))
            .filter { it.isNotBlank() }
            .joinToString(" ") { w ->
                w.replaceFirstChar { c -> c.uppercase() }
            }
            .ifBlank { base }
    }
}
