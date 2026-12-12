package com.mdgemu

import android.content.Context
import android.net.Uri
import androidx.documentfile.provider.DocumentFile
import com.mdgemu.install.InstallableDetector
import com.mdgemu.install.InstallableGame
import com.mdgemu.install.IsoImage
import com.mdgemu.install.Iso9660Reader
import com.mdgemu.install.IsoMetadata
import com.mdgemu.install.RandomAccessFileInput
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.Locale

/**
 * Varre a pasta escolhida (SAF) e monta a lista de jogos.
 *
 * Estratégia:
 *  1. procura `.exe` na raiz e até 2 níveis de subpastas;
 *  2. descarta instaladores/desinstaladores por nome ou por pasta;
 *  3. agrupa os `.exe` por jogo (uma pasta = um jogo) e escolhe o
 *     executável padrão; nome, capa e ícone vêm do `.exe` padrão:
 *     - uma imagem com o mesmo nome base (`Game.jpg`);
 *     - `cover.png/jpg`, `folder.png/jpg`, `boxart.*` na mesma pasta;
 *     - a primeira imagem "solta" da pasta (se houver só uma).
 *  4. extrai nome e ícone do próprio `.exe` (recursos PE: `RT_VERSION` e
 *     `RT_GROUP_ICON`/`RT_ICON`), com cache persistido por jogo — o PE é
 *     lido uma única vez; scans seguintes reutilizam o cache.
 *  5. detecta arquivos instaláveis (`.zip`, `.iso`, `.bin` + `.cue`) na
 *     mesma varredura — eles viram a seção "Para instalar" da biblioteca
 *     (ver [InstallableDetector]).
 *  6. arquivos `.iso` que contêm um `.exe` de jogo (não-instalador) viram
 *     jogos jogáveis direto do ISO, sem extrair — o launcher passa o
 *     caminho do `.iso` ao core, que monta o ISO e localiza o `.exe`
 *     dentro dele (mesma lógica de seleção do Rust). O nome e a capa vêm
 *     dos metadados embutidos no ISO (`MDG-EMU.JSON`/`COVER.JPG`, ver
 *     [IsoMetadata]) quando existirem — sem eles, o nome é o do arquivo
 *     e a capa é a da pasta, como hoje. A capa lida do ISO é guardada
 *     em cache ([IsoCoverCache]) para a UI receber uma URI.
 *  7. pares `.bin`+`.cue` jogáveis direto do disco (com `.exe` de jogo
 *     no ISO9660) viram entradas como os `.iso` do passo 6 — o launcher
 *     passa o caminho do `.cue` ao core, que monta o BIN/CUE via
 *     `IsoImage::open_disc` (o mesmo caminho do `.iso`). Discos só com
 *     instalador continuam como instaláveis (passo 5).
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

    /** Extensões de arquivos instaláveis (ZIP / imagem de CD). */
    private val INSTALLABLE_EXT = setOf("zip", "iso", "bin", "cue")

    /** Tamanho máximo de `.exe` lido para extrair metadados (32 MiB). */
    private const val MAX_EXE_BYTES = 32 * 1024 * 1024

    /** Um `.exe` encontrado na varredura, com o que o agrupamento precisa. */
    private data class ExeCandidate(
        val exe: DocumentFile,
        val fileName: String,
        val relativePath: String,
        val sizeBytes: Long,
        /** Pasta do `.exe`, relativa à raiz ("" na raiz). */
        val folderPrefix: String,
        /** Imagens da pasta do `.exe` (para procurar a capa). */
        val images: List<DocumentFile>,
    ) {
        fun toInfo() = GameGrouping.ExeInfo(relativePath, fileName, sizeBytes)
    }

    /** Um par `.bin`+`.cue` (candidato a jogo direto do disco, como o ISO). */
    private data class CueCandidate(
        val bin: DocumentFile,
        val cue: DocumentFile,
        val fileName: String,
        val relativePath: String,
        val binRelativePath: String,
        /** Pasta do `.cue`, relativa à raiz ("" na raiz). */
        val folderPrefix: String,
        /** Imagens da mesma pasta (para procurar a capa). */
        val images: List<DocumentFile>,
    )

    /** Um `.iso` encontrado na varredura (candidato a jogo direto do ISO). */
    private data class IsoCandidate(
        val iso: DocumentFile,
        val fileName: String,
        val relativePath: String,
        /** Pasta do `.iso`, relativa à raiz ("" na raiz). */
        val folderPrefix: String,
        /** Imagens da pasta do `.iso` (para procurar a capa). */
        val images: List<DocumentFile>,
    )

    /** Varre a árvore e devolve os jogos e os instaláveis, ordenados por nome. */
    fun scan(context: Context, treeUri: Uri): ScanResult {
        val root = GameFolder.fromTree(context, treeUri) ?: return ScanResult(emptyList(), emptyList())
        val candidates = ArrayList<ExeCandidate>()
        val isoCandidates = ArrayList<IsoCandidate>()
        val cueCandidates = ArrayList<CueCandidate>()
        val installableCandidates = ArrayList<InstallableDetector.ScannedFile>()
        val iconCache = GameIconCache(context)
        val isoCoverCache = IsoCoverCache(context)
        val treeRootName = GameFolder.displayName(treeUri)
        walk(root, "", 0, candidates, isoCandidates, cueCandidates, installableCandidates)
        // Um jogo por pasta: todos os `.exe` de uma mesma pasta viram uma
        // única entrada, com o executável padrão selecionado. Nome, capa e
        // ícone vêm do `.exe` padrão.
        val games = GameGrouping.groupExecutables(candidates.map { it.toInfo() })
            .mapNotNull { group ->
                val default = group.first()
                val candidate = candidates.firstOrNull { it.relativePath == default.relativePath }
                    ?: return@mapNotNull null
                val cover = findCover(candidate.exe, candidate.fileName, candidate.images)
                val label = candidate.fileName.substringBeforeLast('.')
                val (name, iconUri) = resolveGameArt(
                    context, iconCache, treeUri, candidate.exe, candidate.relativePath,
                    candidate.folderPrefix, treeRootName, candidate.fileName,
                )
                GameEntry(
                    name = name,
                    relativeExe = candidate.relativePath,
                    coverUri = cover,
                    iconUri = iconUri,
                    folderLabel = label,
                    executables = group.map { it.relativePath },
                )
            }
            .toMutableList()
        // ISOs jogáveis: um `.iso` que contém um `.exe` de jogo vira um
        // jogo direto do ISO (sem extrair). O nome e a capa vêm dos
        // metadados embutidos no ISO quando existirem; sem eles, o nome é
        // o do arquivo e a capa é a da pasta, como antes. Sem ícone PE
        // (a UI usa as iniciais).
        val playableIsos = ArrayList<String>()
        for (iso in isoCandidates) {
            // Uma única abertura do ISO: jogabilidade + metadados.
            val info = readIsoInfo(treeUri, iso.relativePath) ?: continue
            if (!info.playable) continue
            val name = info.metadata?.metadata?.name ?: prettyName(iso.fileName)
            val cover = info.metadata?.coverBytes?.let { bytes ->
                val key = isoCoverCache.keyFor(
                    treeUri, iso.relativePath, iso.iso.length(), iso.iso.lastModified(),
                )
                isoCoverCache.lookup(key) ?: isoCoverCache.store(key, bytes)
            } ?: findCover(iso.iso, iso.fileName, iso.images)
            games.add(
                GameEntry(
                    name = name,
                    relativeExe = iso.relativePath,
                    coverUri = cover,
                    iconUri = null,
                    folderLabel = iso.fileName.substringBeforeLast('.'),
                    executables = listOf(iso.relativePath),
                    // O ISO jogável não é agrupado por pasta: sem override,
                    // um ISO na mesma pasta de um jogo de .exe teria a
                    // mesma chave que ele (ver GameEntry.keyOverride).
                    keyOverride = iso.relativePath,
                ),
            )
            playableIsos.add(iso.relativePath)
        }
        // BIN/CUE jogáveis: mesmo tratamento, com o `.cue` como caminho
        // do jogo (o core monta o par via `open_disc`). O `.bin` jogável
        // sai dos instaláveis (a chave dele é o caminho do `.bin`).
        val playableCueBins = ArrayList<String>()
        for (cue in cueCandidates) {
            val info = readCueInfo(treeUri, cue.binRelativePath, cue.relativePath) ?: continue
            if (!info.playable) continue
            val name = info.metadata?.metadata?.name ?: prettyName(cue.fileName)
            val cover = info.metadata?.coverBytes?.let { bytes ->
                val key = isoCoverCache.keyFor(
                    treeUri, cue.relativePath, cue.bin.length(), cue.bin.lastModified(),
                )
                isoCoverCache.lookup(key) ?: isoCoverCache.store(key, bytes)
            } ?: findCover(cue.cue, cue.fileName, cue.images)
            games.add(
                GameEntry(
                    name = name,
                    relativeExe = cue.relativePath,
                    coverUri = cover,
                    iconUri = null,
                    folderLabel = cue.fileName.substringBeforeLast('.'),
                    executables = listOf(cue.relativePath),
                    // Mesmo caso do ISO jogável (ver acima).
                    keyOverride = cue.relativePath,
                ),
            )
            playableCueBins.add(cue.binRelativePath)
        }
        // Locale.ROOT: lowercase() sem locale depende do locale do
        // aparelho (o "I" turco ordenaria errado).
        games.sortBy { it.name.lowercase(Locale.ROOT) }
        // Jogos já instalados não aparecem para instalar: o arquivo de
        // origem é mantido por padrão após instalar, então sem este filtro
        // ele seria redetectado como instalável a cada varredura.
        val installedFolders = games.mapNotNull { game ->
            game.groupKey.takeIf { '/' in game.relativeExe }
        }
        // ISOs jogáveis não aparecem para instalar (já estão na biblioteca).
        val installables = InstallableDetector.filterInstalled(
            InstallableDetector.detect(installableCandidates),
            installedFolders,
        ).filterNot { it.relativePath in playableIsos || it.relativePath in playableCueBins }
        return ScanResult(
            games = games,
            installables = installables,
        )
    }

    private fun walk(
        dir: DocumentFile,
        prefix: String,
        depth: Int,
        out: MutableList<ExeCandidate>,
        isos: MutableList<IsoCandidate>,
        cues: MutableList<CueCandidate>,
        candidates: MutableList<InstallableDetector.ScannedFile>,
    ) {
        if (depth > 2) return
        val children = dir.listFiles()
        // Primeiro passa: coleta exes, ISOs e imagens desta pasta.
        val exes = ArrayList<Pair<DocumentFile, String>>()
        val isoFiles = ArrayList<Pair<DocumentFile, String>>()
        val cueFiles = ArrayList<Pair<DocumentFile, String>>()
        val binFiles = ArrayList<Pair<DocumentFile, String>>()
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
                if (ext == "iso") {
                    isoFiles.add(child to name)
                }
                if (ext == "cue") {
                    cueFiles.add(child to name)
                }
                if (ext == "bin") {
                    binFiles.add(child to name)
                }
            }
        }

        // ISOs: candidatos a jogo direto do ISO (a jogabilidade é decidida
        // no scan, lendo o ISO; aqui só coleta).
        for ((iso, fileName) in isoFiles) {
            val rel = if (prefix.isEmpty()) fileName else "$prefix/$fileName"
            isos.add(
                IsoCandidate(
                    iso = iso,
                    fileName = fileName,
                    relativePath = rel,
                    folderPrefix = prefix,
                    images = images.toList(),
                ),
            )
        }

        // BIN/CUE: candidatos a jogo direto do disco (a jogabilidade é
        // decidida no scan, abrindo o par; aqui só casa cue↔bin pelo
        // nome base, sem diferenciar caixa).
        for ((cue, fileName) in cueFiles) {
            val cueBase = fileName.substringBeforeLast('.').lowercase()
            val bin = binFiles.firstOrNull { (f, n) ->
                n.substringBeforeLast('.').lowercase() == cueBase
            } ?: continue
            val rel = if (prefix.isEmpty()) fileName else "$prefix/$fileName"
            val binRel = if (prefix.isEmpty()) bin.second else "$prefix/${bin.second}"
            cues.add(
                CueCandidate(
                    bin = bin.first,
                    cue = cue,
                    fileName = fileName,
                    relativePath = rel,
                    binRelativePath = binRel,
                    folderPrefix = prefix,
                    images = images.toList(),
                ),
            )
        }

        val folderSegments = prefix.split('/').filter { it.isNotBlank() }
        for ((exe, fileName) in exes) {
            // Instaladores/desinstaladores e utilitários (DirectX, setup...)
            // não são jogos — nem entram no grupo (ver GameGrouping).
            if (GameGrouping.isExcludedExe(fileName, folderSegments)) continue
            val rel = if (prefix.isEmpty()) fileName else "$prefix/$fileName"
            out.add(
                ExeCandidate(
                    exe = exe,
                    fileName = fileName,
                    relativePath = rel,
                    sizeBytes = exe.length(),
                    folderPrefix = prefix,
                    images = images.toList(),
                ),
            )
        }

        for (sub in subdirs) {
            val name = sub.name ?: continue
            if (name.startsWith(".")) continue
            val childPrefix = if (prefix.isEmpty()) name else "$prefix/$name"
            walk(sub, childPrefix, depth + 1, out, isos, cues, candidates)
        }
    }

    /** Informações lidas de um `.iso` numa única abertura. */
    private data class IsoInfo(
        /** Contém um `.exe` de jogo (não-instalador). */
        val playable: Boolean,
        /** Metadados MDG-EMU.JSON + capa (se o ISO os trouxer). */
        val metadata: IsoMetadata.ReadResult?,
    )

    /**
     * Abre um `.iso` e devolve se ele é jogável direto (contém um `.exe`
     * que não é instalador/utilitário, mesma exclusão do [GameGrouping])
     * e os metadados embutidos (nome/capa). Uma única abertura: a
     * jogabilidade lê a lista de arquivos e os metadados lêem só 2
     * arquivos pequenos da raiz — o ISO inteiro nunca é lido para listar.
     * `null` se o caminho POSIX não mapear (SAF sem "todos os arquivos")
     * ou o ISO não abrir (aí o ISO fica só como instalável, sem quebrar
     * nada).
     */
    private fun readIsoInfo(treeUri: Uri, relativeIso: String): IsoInfo? {
        val root = GameFolder.treeUriToPath(treeUri) ?: return null
        val file = File(root, relativeIso.replace('/', File.separatorChar))
        if (!file.isFile) return null
        return try {
            RandomAccessFileInput(file).use { input ->
                val reader = Iso9660Reader(input)
                val playable = reader.listFiles().any { isoFile ->
                    val name = isoFile.path.substringAfterLast('/')
                    val folderSegments = isoFile.path.split('/').dropLast(1)
                    name.lowercase().endsWith(".exe") &&
                        !GameGrouping.isExcludedExe(name, folderSegments)
                }
                // Metadados só valem a pena se o ISO for jogável; a leitura
                // é barata (JSON + capa da raiz, na mesma abertura).
                val metadata = if (playable) {
                    runCatching { IsoMetadata.read(reader) }.getOrNull()
                } else {
                    null
                }
                IsoInfo(playable, metadata)
            }
        } catch (_: Exception) {
            null
        }
    }

    /**
     * Como [readIsoInfo], mas para um par `.bin`+`.cue`: abre via
     * [IsoImage.openBinCue] (setores crus 2352→2048 conforme o modo da
     * trilha) e aplica a mesma regra de jogabilidade. `null` se o par
     * não mapear/abrir (aí fica só como instalável).
     */
    private fun readCueInfo(treeUri: Uri, relativeBin: String, relativeCue: String): IsoInfo? {
        val root = GameFolder.treeUriToPath(treeUri) ?: return null
        val binFile = File(root, relativeBin.replace('/', File.separatorChar))
        val cueFile = File(root, relativeCue.replace('/', File.separatorChar))
        if (!binFile.isFile || !cueFile.isFile) return null
        return try {
            val reader = IsoImage.openBinCue(binFile, cueFile)
            val playable = reader.listFiles().any { isoFile ->
                val name = isoFile.path.substringAfterLast('/')
                val folderSegments = isoFile.path.split('/').dropLast(1)
                name.lowercase().endsWith(".exe") &&
                    !GameGrouping.isExcludedExe(name, folderSegments)
            }
            val metadata = if (playable) {
                runCatching { IsoMetadata.read(reader) }.getOrNull()
            } else {
                null
            }
            IsoInfo(playable, metadata)
        } catch (_: Exception) {
            null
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
