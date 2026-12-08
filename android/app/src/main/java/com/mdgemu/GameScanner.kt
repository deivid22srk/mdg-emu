package com.mdgemu

import android.content.Context
import android.net.Uri
import androidx.documentfile.provider.DocumentFile
import com.mdgemu.install.InstallableDetector
import com.mdgemu.install.InstallableGame
import java.io.ByteArrayOutputStream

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
 *  4. extrai nome e ícone do próprio `.exe` (recursos PE: `RT_VERSION` e
 *     `RT_GROUP_ICON`/`RT_ICON`), com cache persistido por jogo — o PE é
 *     lido uma única vez; scans seguintes reutilizam o cache.
 *  5. detecta arquivos instaláveis (`.zip`, `.iso`, `.bin` + `.cue`) na
 *     mesma varredura — eles viram a seção "Para instalar" da biblioteca
 *     (ver [InstallableDetector]).
 *
 * A leitura é síncrona; chame de uma thread de trabalho.
 */
object GameScanner {

    /** Resultado da varredura: jogos jogáveis + arquivos para instalar. */
    data class ScanResult(
        val games: List<GameEntry>,
        val installables: List<InstallableGame>,
    )

    private val IMPAGE_EXT = listOf("png", "jpg", "jpeg", "webp", "bmp")
    private val EXCLUDE = listOf(
        "setup", "install", "unins", "uninstall", "vcredist", "dxsetup",
        "dxweb", "directx", "redist", "autorun", "launcher", "launch", "config",
        "graphicsetup",
        // Instaladores temporários do DirectX que vêm dentro dos CABs
        // InstallShield (ex.: dx80eng.exe) — não são jogos.
        "dx80",
    )

    /** Extensões de arquivos instaláveis (ZIP / imagem de CD). */
    private val INSTALLABLE_EXT = setOf("zip", "iso", "bin", "cue")

    /** Tamanho máximo de `.exe` lido para extrair metadados (32 MiB). */
    private const val MAX_EXE_BYTES = 32 * 1024 * 1024

    /** Varre a árvore e devolve os jogos e os instaláveis, ordenados por nome. */
    fun scan(context: Context, treeUri: Uri): ScanResult {
        val root = GameFolder.fromTree(context, treeUri) ?: return ScanResult(emptyList(), emptyList())
        val out = ArrayList<GameEntry>()
        val candidates = ArrayList<InstallableDetector.ScannedFile>()
        val iconCache = GameIconCache(context)
        val treeRootName = GameFolder.displayName(treeUri)
        walk(root, "", 0, out, candidates, context, treeUri, iconCache, treeRootName)
        val games = out.sortedBy { it.name.lowercase() }
        // Jogos já instalados não aparecem para instalar: o arquivo de
        // origem é mantido por padrão após instalar, então sem este filtro
        // ele seria redetectado como instalável a cada varredura.
        val installedFolders = games.mapNotNull { game ->
            game.relativeExe.substringBefore('/').takeIf { '/' in game.relativeExe }
        }
        return ScanResult(
            games = games,
            installables = InstallableDetector.filterInstalled(
                InstallableDetector.detect(candidates),
                installedFolders,
            ),
        )
    }

    private fun walk(
        dir: DocumentFile,
        prefix: String,
        depth: Int,
        out: MutableList<GameEntry>,
        candidates: MutableList<InstallableDetector.ScannedFile>,
        context: Context,
        treeUri: Uri,
        iconCache: GameIconCache,
        treeRootName: String,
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
                } else if (ext in INSTALLABLE_EXT) {
                    val rel = if (prefix.isEmpty()) name else "$prefix/$name"
                    candidates.add(
                        InstallableDetector.ScannedFile(name, rel, child.length()),
                    )
                }
            }
        }

        for ((exe, fileName) in exes) {
            if (isExcluded(fileName)) continue
            val rel = if (prefix.isEmpty()) fileName else "$prefix/$fileName"
            val cover = findCover(exe, fileName, images)
            val label = fileName.substringBeforeLast('.')
            val (name, iconUri) = resolveGameArt(
                context, iconCache, treeUri, exe, rel, prefix, treeRootName, fileName,
            )
            out.add(
                GameEntry(
                    name = name,
                    relativeExe = rel,
                    coverUri = cover,
                    iconUri = iconUri,
                    folderLabel = label,
                ),
            )
        }

        for (sub in subdirs) {
            val name = sub.name ?: continue
            if (name.startsWith(".")) continue
            val childPrefix = if (prefix.isEmpty()) name else "$prefix/$name"
            walk(sub, childPrefix, depth + 1, out, candidates, context, treeUri, iconCache, treeRootName)
        }
    }

    /**
     * Nome e ícone do jogo, do cache quando possível; senão, lendo o `.exe`
     * uma vez e guardando o resultado. Sem versão no PE, o nome cai para a
     * pasta significativa mais próxima (ou o nome do arquivo); sem ícone no
     * PE, o ícone fica `null` e a UI usa as iniciais.
     */
    private fun resolveGameArt(
        context: Context,
        iconCache: GameIconCache,
        treeUri: Uri,
        exe: DocumentFile,
        relativeExe: String,
        folderPrefix: String,
        treeRootName: String,
        fileName: String,
    ): Pair<String, Uri?> {
        val pretty = prettyName(fileName)
        val key = iconCache.keyFor(treeUri, relativeExe, exe.length(), exe.lastModified())
        iconCache.lookup(key)?.let { cached ->
            return (cached.displayName ?: pretty) to cached.iconUri
        }
        var name = pretty
        var iconUri: Uri? = null
        runCatching {
            readExeBytes(context, exe)?.let { bytes ->
                val meta = PeMetadata.extract(bytes)
                val segments = folderPrefix.split('/').filter { it.isNotBlank() }
                name = PeMetadata.resolveDisplayName(
                    meta.displayName, segments, treeRootName, pretty,
                )
                val png = meta.icon?.let { iconCache.iconPngBytes(it) }
                iconUri = iconCache.store(key, name, png)
            }
        }
        return name to iconUri
    }

    /** Lê o `.exe` via SAF, até [MAX_EXE_BYTES]; `null` se não der para ler. */
    private fun readExeBytes(context: Context, exe: DocumentFile): ByteArray? {
        return try {
            context.contentResolver.openInputStream(exe.uri)?.use { stream ->
                val out = ByteArrayOutputStream()
                val buf = ByteArray(8192)
                var total = 0
                var tooBig = false
                while (!tooBig) {
                    val read = stream.read(buf)
                    if (read < 0) break
                    total += read
                    if (total > MAX_EXE_BYTES) {
                        tooBig = true
                    } else {
                        out.write(buf, 0, read)
                    }
                }
                if (tooBig) null else out.toByteArray()
            }
        } catch (_: Exception) {
            null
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
