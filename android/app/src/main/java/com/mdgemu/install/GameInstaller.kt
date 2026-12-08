package com.mdgemu.install

import java.io.File
import java.io.FileOutputStream

/**
 * Orquestra a instalação de um jogo: ZIP → BIN/CUE → ISO9660 → CAB
 * InstallShield, com progresso único (bytes escritos/total), checagem de
 * espaço, cancelamento e limpeza dos intermediários.
 *
 * O jogo vai para `<pasta-da-biblioteca>/<Nome do Jogo>/`. Os intermediários
 * (BIN/CUE extraídos do ZIP, HDR/CAB extraídos do ISO) vivem numa pasta
 * temporária oculta (`.install-tmp`) dentro da própria biblioteca — mesmo
 * filesystem, então nada é copiado duas vezes — e são apagados no fim
 * (ou se a instalação falhar/cancelar, junto com a pasta parcial do jogo).
 *
 * Cadeia por tipo de origem:
 * - ZIP: extrai o ZIP; se houver BIN/CUE (ou ISO) dentro, encadeia a
 *   instalação da imagem; se não houver, o conteúdo do ZIP já é o jogo.
 * - BIN/CUE / ISO: lê o ISO9660; se houver DATA1.HDR + DATA1.CAB (o
 *   instalador InstallShield), extrai só os arquivos do jogo do CAB
 *   (componente `<Data>`); senão, extrai os arquivos do ISO direto.
 *
 * Tudo roda fora da main thread (o chamador usa `Dispatchers.IO`).
 * Os erros são `IllegalStateException` com mensagem em pt-BR.
 */
class GameInstaller(
    /** Raiz da pasta da biblioteca (caminho POSIX). */
    private val libraryRoot: File,
) {

    companion object {
        /** Margem de segurança além do pico estimado (espaço livre). */
        private const val SPACE_MARGIN_BYTES = 64L * 1024 * 1024

        /** Pasta temporária (oculta: o scanner ignora pastas com `.`). */
        private const val TMP_DIR_NAME = ".install-tmp"

        /** "1,5 GB" / "493 MB" / "12 KB" — para as mensagens. */
        fun formatBytes(bytes: Long): String {
            val units = arrayOf("B", "KB", "MB", "GB")
            var value = bytes.toDouble()
            var unit = 0
            while (value >= 1024 && unit < units.size - 1) {
                value /= 1024
                unit++
            }
            return if (unit == 0) {
                "$bytes B"
            } else {
                "%.1f %s".format(value, units[unit]).replace('.', ',')
            }
        }

        /**
         * Antz: `controller.ini` de topo correto (712 bytes, base64).
         *
         * O CAB não traz `controller.ini` no topo (só em
         * `Graphics/antztexdic/`), e a cópia de lá NÃO serve de topo:
         * além de Video=6, a seção Mouse dela (valores pequenos, ex.
         * 0x18/0x26) faz o jogo falhar em `0x00000008` ao carregar
         * ("Setting up crowd globals", `[0xb66e34]` nulo) — o topo
         * correto usa 0x03ea..0x03f1 no Mouse. Este é o conteúdo do
         * `controller.ini` de topo que funciona (Video=1, Mouse
         * correto); o instalador o grava quando o topo não existe.
         */
        internal val ANTZ_CONTROLLER_INI_BASE64 =
            "UGxheWVyMQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABAAAAUGxheWVyMgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAACAAAAUGxheWVyMwAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAADAAAAUGxheWVyNAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAEAAAAS2V5Ym9hcmQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAADLAAAAzQAAAMgAAADQAAAAHgAAACwAAAAuAAAAOQAAACAAAAAZAAAAHwAAAC0AAAAAAAAAAAAAAE1vdXNlAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAoA8AAKEPAACiDwAAow8AAOgDAADpAwAA6gMAAOsDAADsAwAA7QMAAO4DAADvAwAA8AMAAPEDAABKb3kxAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAKAPAAChDwAAog8AAKMPAADpAwAA6AMAAOsDAADtAwAA7AMAAPEDAADuAwAA7wMAAPADAADtAwAASm95MgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAACgDwAAoQ8AAKIPAACjDwAA6QMAAOgDAADrAwAA7QMAAOwDAADxAwAA7gMAAO8DAADwAwAA7QMAAEpveTMAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAoA8AAKEPAACiDwAAow8AAOkDAADoAwAA6wMAAO0DAADsAwAA8QMAAO4DAADvAwAA8AMAAO0DAABKb3k0AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAKAPAAChDwAAog8AAKMPAADpAwAA6AMAAOsDAADtAwAA7AMAAPEDAADuAwAA7wMAAPADAADtAwAAVmlkZW8AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABAAAAIwAAAA=="

        /**
         * Antz: força o modo de vídeo para 1 no conteúdo de um
         * `controller.ini` e devolve os bytes a gravar — ou `null` se o
         * layout não validar (e aí o chamador não toca no arquivo).
         *
         * Formato (712 bytes, seções de tamanho fixo): a seção "Video"
         * começa no offset do marcador; o byte do modo fica 32 bytes
         * depois dele e 4 bytes depois do modo vem '#' (0x23). Valida
         * que o modo está em 1..8 e que o '#' está no lugar; se o modo
         * já for 1 devolve os bytes originais sem alteração.
         */
        internal fun patchControllerVideoMode1(bytes: ByteArray): ByteArray? {
            val needle = "Video".toByteArray(Charsets.US_ASCII)
            var video = -1
            var i = 0
            while (i + needle.size <= bytes.size) {
                var ok = true
                for (j in needle.indices) {
                    if (bytes[i + j] != needle[j]) {
                        ok = false
                        break
                    }
                }
                if (ok) {
                    video = i
                    break
                }
                i++
            }
            if (video < 0) return null
            val valuePos = video + 32
            val hashPos = video + 36
            if (valuePos >= bytes.size || hashPos >= bytes.size) return null
            if (bytes[hashPos] != '#'.code.toByte()) return null
            val mode = bytes[valuePos].toInt() and 0xFF
            if (mode !in 1..8) return null
            if (mode == 1) return bytes
            val out = bytes.copyOf()
            out[valuePos] = 1
            return out
        }

        /**
         * Decodificador base64 mínimo, puro Kotlin (funciona na JVM dos
         * testes e em qualquer nível de API Android — `java.util.Base64`
         * exige API 26+ e `android.util.Base64` não existe na JVM).
         */
        internal fun decodeBase64(s: String): ByteArray {
            val table = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
            val out = ArrayList<Byte>()
            var acc = 0
            var nbits = 0
            for (ch in s) {
                if (ch == '=') break
                val v = table.indexOf(ch)
                if (v < 0) continue
                acc = (acc shl 6) or v
                nbits += 6
                if (nbits >= 8) {
                    nbits -= 8
                    out.add(((acc shr nbits) and 0xFF).toByte())
                }
            }
            return out.toByteArray()
        }

        /**
         * Nome de pasta válido a partir do nome do jogo.
         *
         * Puro (sem estado da instância): fica no companion para o
         * [InstallableDetector] poder derivar a pasta de destino de um
         * instalável sem instalar nada (ver `filterInstalled`).
         */
        fun sanitizeDirName(name: String): String {
            val clean = name.map { ch ->
                if (ch in "/\\:*?\"<>|" || ch.code < 0x20) '_' else ch
            }.joinToString("").trim().replace(Regex("\\s+"), " ")
            return clean.ifBlank { "Jogo" }.take(100)
        }
    }

    // ---- Estimativa ----

    /** Calcula a estimativa para o diálogo de confirmação (sem extrair nada). */
    fun estimate(item: InstallableGame): InstallEstimate {
        val source = sourceFile(item)
        if (!source.isFile) error("arquivo não encontrado: ${item.relativePath}")
        val free = libraryRoot.usableSpace
        return when (item.kind) {
            InstallKind.ZIP -> estimateZip(source, item.name, free)
            InstallKind.BIN_CUE -> estimateCd(source, cueFileFor(source), item.name, free)
            InstallKind.ISO -> estimateCd(source, null, item.name, free)
        }
    }

    private fun estimateZip(zipFile: File, itemName: String, free: Long): InstallEstimate {
        val entries = ZipExtractor.list(zipFile)
        val zipOut = entries.filter { !it.isDirectory }.sumOf { it.sizeBytes }
        val names = entries.map { it.name }
        val bin = findBinCueInNames(names)
        val iso = names.firstOrNull { it.endsWith(".iso", ignoreCase = true) }
        val dirName = sanitizeDirName(itemName)
        return when {
            bin != null -> {
                // ZIP → BIN/CUE → ISO → CAB. O BIN ainda está dentro do ZIP:
                // usa o tamanho do BIN como proxy (conservador) do total do
                // ISO e do total expandido do CAB.
                val binSize = entries.first { it.name.equals(bin.first, ignoreCase = true) }.sizeBytes
                val phaseBytes = mapOf(
                    InstallPhase.ZIP to zipOut,
                    InstallPhase.CD to binSize,
                    InstallPhase.CAB to binSize,
                )
                InstallEstimate(
                    gameBytes = binSize,
                    needsBytes = zipOut + binSize + binSize,
                    freeBytes = free,
                    dirName = dirName,
                    phaseBytes = phaseBytes,
                    filesTotal = entries.count { !it.isDirectory },
                )
            }
            iso != null -> {
                val isoSize = entries.first { it.name.equals(iso, ignoreCase = true) }.sizeBytes
                val phaseBytes = mapOf(
                    InstallPhase.ZIP to zipOut,
                    InstallPhase.CD to isoSize,
                )
                InstallEstimate(
                    gameBytes = isoSize,
                    needsBytes = zipOut + isoSize,
                    freeBytes = free,
                    dirName = dirName,
                    phaseBytes = phaseBytes,
                    filesTotal = entries.count { !it.isDirectory },
                )
            }
            else -> {
                // O ZIP já é o jogo (extração direta).
                val phaseBytes = mapOf(InstallPhase.ZIP to zipOut)
                InstallEstimate(
                    gameBytes = zipOut,
                    needsBytes = zipOut,
                    freeBytes = free,
                    dirName = dirName,
                    phaseBytes = phaseBytes,
                    filesTotal = entries.count { !it.isDirectory },
                )
            }
        }
    }

    private fun estimateCd(imageFile: File, cueFile: File?, itemName: String, free: Long): InstallEstimate {
        val reader = openIso(imageFile, cueFile)
        val isoFiles = reader.listFiles()
        val isoTotal = isoFiles.sumOf { it.size }
        val dirName = sanitizeDirName(itemName)
        val cab = findCabFiles(isoFiles.map { it.path })
        return if (cab != null) {
            // O CAB ainda não foi extraído: o total expandido é estimado
            // pelo total do ISO (o jogo tem ~o tamanho do conteúdo do CD).
            val phaseBytes = mapOf(
                InstallPhase.CD to cabBytes(isoFiles, cab),
                InstallPhase.CAB to isoTotal,
            )
            InstallEstimate(
                gameBytes = isoTotal,
                needsBytes = cabBytes(isoFiles, cab) + isoTotal,
                freeBytes = free,
                dirName = dirName,
                phaseBytes = phaseBytes,
                filesTotal = isoFiles.size,
            )
        } else {
            val phaseBytes = mapOf(InstallPhase.CD to isoTotal)
            InstallEstimate(
                gameBytes = isoTotal,
                needsBytes = isoTotal,
                freeBytes = free,
                dirName = dirName,
                phaseBytes = phaseBytes,
                filesTotal = isoFiles.size,
            )
        }
    }

    /** Bytes do HDR + CABs no ISO (o que a fase CD escreve para o CAB). */
    private fun cabBytes(isoFiles: List<Iso9660Reader.IsoFile>, cab: CabPair): Long =
        isoFiles.filter { it.path in cab.allPaths }.sumOf { it.size }

    // ---- Instalação ----

    /**
     * Instala [item] e devolve o nome da pasta do jogo instalada.
     * [onProgress] recebe o progresso (0..total, através das fases).
     * Falha (e apaga a pasta parcial) se o espaço não bastar, se o arquivo
     * for inválido ou se [isCancelled] devolver true.
     */
    fun install(
        item: InstallableGame,
        keepSource: Boolean,
        onProgress: (InstallProgress) -> Unit = {},
        isCancelled: () -> Boolean = { false },
    ): String {
        val source = sourceFile(item)
        if (!source.isFile) error("arquivo não encontrado: ${item.relativePath}")
        val estimate = estimate(item)
        checkSpace(estimate)
        val targetDir = uniqueTargetDir(estimate.dirName)
        val tracker = ProgressTracker(estimate.phaseBytes, estimate.filesTotal, onProgress)
        val tmpDir = File(libraryRoot, TMP_DIR_NAME)
        try {
            tmpDir.deleteRecursively()
            targetDir.mkdirs()
            when (item.kind) {
                InstallKind.ZIP -> installZip(source, targetDir, tmpDir, tracker, isCancelled)
                InstallKind.BIN_CUE -> installCd(source, cueFileFor(source), targetDir, tmpDir, tracker, isCancelled)
                InstallKind.ISO -> installCd(source, null, targetDir, tmpDir, tracker, isCancelled)
            }
            // Antz: o CAB não traz controller.ini no topo (só em
            // Graphics/antztexdic/), e a cópia tem Video=6. Com Video=6 o
            // jogo tenta a cutscene de intro via DirectShow, o
            // CoCreateInstance(CLSID_FilterGraph) falha e o jogo
            // dereferencia o ponteiro nulo ([0xaba130]) ao limpar — falha
            // de memória em 0x00000000 aos ~10M no celular. Com Video=1 o
            // jogo nem tenta a cutscene e chega ao título. Garante um
            // controller.ini de topo com Video=1.
            fixAntzControllerIni(targetDir)
            tracker.phase(InstallPhase.FINISHING, null)
            tmpDir.deleteRecursively()
            if (!keepSource) source.delete()
            return targetDir.name
        } catch (e: Throwable) {
            tmpDir.deleteRecursively()
            targetDir.deleteRecursively()
            throw e
        }
    }

    /** Checa o espaço livre antes de escrever (a estimativa pode estar velha). */
    private fun checkSpace(estimate: InstallEstimate) {
        val free = libraryRoot.usableSpace
        if (free < estimate.needsBytes + SPACE_MARGIN_BYTES) {
            error(
                "sem espaço livre suficiente: precisa de ${formatBytes(estimate.needsBytes)} " +
                    "(tem ${formatBytes(free)})",
            )
        }
    }

    // ---- ZIP ----

    private fun installZip(
        zipFile: File,
        targetDir: File,
        tmpDir: File,
        tracker: ProgressTracker,
        isCancelled: () -> Boolean,
    ) {
        tracker.phase(InstallPhase.ZIP, null)
        val extracted = ZipExtractor.extract(
            zipFile, tmpDir,
            onProgress = { written -> tracker.reportPhase(written, null) },
            isCancelled = isCancelled,
        )
        tracker.commitPhase(ZipExtractor.totalUncompressedBytes(zipFile), extracted.size)
        val bin = findBinCueInNames(extracted)
        val iso = extracted.firstOrNull { it.endsWith(".iso", ignoreCase = true) }
        when {
            bin != null -> {
                val binFile = File(tmpDir, bin.first)
                val cueFile = File(tmpDir, bin.second)
                installCd(binFile, cueFile, targetDir, tmpDir, tracker, isCancelled)
            }
            iso != null -> {
                installCd(File(tmpDir, iso), null, targetDir, tmpDir, tracker, isCancelled)
            }
            else -> {
                // O ZIP já é o jogo: move o conteúdo para o destino.
                moveContents(tmpDir, targetDir)
            }
        }
    }

    /** Move todo o conteúdo de [from] para [to] (mesmo filesystem: rename). */
    private fun moveContents(from: File, to: File) {
        from.listFiles()?.forEach { child ->
            val dest = File(to, child.name)
            if (!child.renameTo(dest)) {
                if (child.isDirectory) {
                    dest.mkdirs()
                    moveContents(child, dest)
                    child.deleteRecursively()
                } else {
                    child.copyTo(dest, overwrite = true)
                    child.delete()
                }
            }
        }
    }

    // ---- Imagem de CD (BIN/CUE ou ISO) ----

    private fun installCd(
        imageFile: File,
        cueFile: File?,
        targetDir: File,
        tmpDir: File,
        tracker: ProgressTracker,
        isCancelled: () -> Boolean,
    ) {
        val reader = openIso(imageFile, cueFile)
        val isoFiles = reader.listFiles()
        val cab = findCabFiles(isoFiles.map { it.path })
        if (cab != null) {
            installCab(reader, isoFiles, cab, targetDir, tmpDir, tracker, isCancelled)
        } else {
            // Sem instalador: os arquivos do ISO são o jogo. A fase CAB
            // prevista na estimativa não acontece — tira ela do total.
            tracker.dropPhase(InstallPhase.CAB)
            tracker.phase(InstallPhase.CD, null)
            tracker.setPhaseTotal(isoFiles.sumOf { it.size }, isoFiles.size)
            val isoTotal = isoFiles.sumOf { it.size }
            var written = 0L
            var filesDone = 0
            for (isoFile in isoFiles) {
                if (isCancelled()) error("instalação cancelada")
                val dest = File(targetDir, isoFile.path)
                dest.parentFile?.mkdirs()
                FileOutputStream(dest).use { out ->
                    reader.extractFile(
                        isoFile, out,
                        onProgress = { w -> tracker.reportPhase(written + w, isoFile.path) },
                        isCancelled = isCancelled,
                    )
                }
                written += isoFile.size
                filesDone++
                tracker.reportPhase(written, null, filesDone)
            }
            tracker.commitPhase(isoTotal, isoFiles.size)
        }
    }

    /** Extrai só os arquivos do jogo do CAB InstallShield para o destino. */
    private fun installCab(
        reader: Iso9660Reader,
        isoFiles: List<Iso9660Reader.IsoFile>,
        cab: CabPair,
        targetDir: File,
        tmpDir: File,
        tracker: ProgressTracker,
        isCancelled: () -> Boolean,
    ) {
        // Fase CD: extrai só o HDR + os CABs (o resto do ISO é o instalador).
        tracker.phase(InstallPhase.CD, null)
        val cabIsoFiles = isoFiles.filter { it.path in cab.allPaths }
        val cabIsoTotal = cabIsoFiles.sumOf { it.size }
        tracker.setPhaseTotal(cabIsoTotal, cabIsoFiles.size)
        val cabDir = File(tmpDir, "cab")
        var written = 0L
        var filesDone = 0
        for (isoFile in cabIsoFiles) {
            if (isCancelled()) error("instalação cancelada")
            val dest = File(cabDir, isoFile.path.substringAfterLast('/'))
            dest.parentFile?.mkdirs()
            FileOutputStream(dest).use { out ->
                reader.extractFile(
                    isoFile, out,
                    onProgress = { w -> tracker.reportPhase(written + w, isoFile.path) },
                    isCancelled = isCancelled,
                )
            }
            written += isoFile.size
            filesDone++
            tracker.reportPhase(written, null, filesDone)
        }
        tracker.commitPhase(cabIsoTotal, cabIsoFiles.size)

        // Fase CAB: abre o HDR e extrai os arquivos do jogo.
        val hdrFile = cabDir.listFiles()
            ?.firstOrNull { it.name.endsWith(".hdr", ignoreCase = true) }
            ?: error("o .hdr do instalador não foi encontrado")
        val volumes = HashMap<Int, File>()
        cabDir.listFiles()
            ?.filter { it.name.endsWith(".cab", ignoreCase = true) }
            ?.forEach { file -> volumes[cabVolumeNumber(file.name)] = file }
        if (volumes.isEmpty()) error("nenhum .cab do instalador encontrado")
        val cabReader = InstallShieldCab(hdrFile, volumes)
        val gameEntries = cabReader.gameEntries()
        if (gameEntries.isEmpty()) error("o instalador não tem arquivos do jogo")
        val cabTotal = gameEntries.sumOf { it.expandedSize }
        tracker.phase(InstallPhase.CAB, null)
        tracker.setPhaseTotal(cabTotal, gameEntries.size)
        var cabWritten = 0L
        var cabFilesDone = 0
        for (entry in gameEntries) {
            if (isCancelled()) error("instalação cancelada")
            val dest = File(targetDir, entry.installPath)
            dest.parentFile?.mkdirs()
            FileOutputStream(dest).use { out ->
                cabReader.extract(
                    entry, out,
                    onProgress = { w -> tracker.reportPhase(cabWritten + w, entry.installPath) },
                    isCancelled = isCancelled,
                )
            }
            cabWritten += entry.expandedSize
            cabFilesDone++
            tracker.reportPhase(cabWritten, null, cabFilesDone)
        }
        tracker.commitPhase(cabTotal, gameEntries.size)
    }

    /**
     * Antz: garante um `controller.ini` de topo com Video=1.
     *
     * Só age quando o jogo instalado é o Antz (algum `.exe` com "antz"
     * no nome). Se não houver `controller.ini` no topo, grava o
     * conteúdo correto embutido ([ANTZ_CONTROLLER_INI_BASE64]) — a
     * cópia de `Graphics/antztexdic/` NÃO serve: além de Video=6, a
     * seção Mouse dela faz o jogo falhar em `0x00000008`. Se já houver
     * um no topo, só força o modo de vídeo para 1.
     */
    private fun fixAntzControllerIni(targetDir: File) {
        val isAntz = targetDir.walkTopDown().any {
            it.isFile && it.name.endsWith(".exe", ignoreCase = true) &&
                "antz" in it.name.lowercase()
        }
        if (!isAntz) return
        val top = File(targetDir, "controller.ini")
        if (!top.isFile) {
            top.writeBytes(decodeBase64(ANTZ_CONTROLLER_INI_BASE64))
            return
        }
        patchControllerVideoMode1(top.readBytes())?.let { top.writeBytes(it) }
    }

    // ---- Descoberta ----

    /** Par BIN/CUE entre nomes (caminhos relativos): (bin, cue). */
    private fun findBinCueInNames(names: List<String>): Pair<String, String>? {
        val cuesByBase = HashMap<String, String>()
        for (name in names) {
            if (name.endsWith(".cue", ignoreCase = true)) {
                cuesByBase[binCueBase(name)] = name
            }
        }
        for (name in names) {
            if (name.endsWith(".bin", ignoreCase = true)) {
                val cue = cuesByBase[binCueBase(name)] ?: continue
                return name to cue
            }
        }
        return null
    }

    /** Chave de casamento BIN/CUE: pasta + nome base, sem extensão. */
    private fun binCueBase(path: String): String {
        val parent = path.substringBeforeLast('/', "")
        val base = path.substringAfterLast('/').substringBeforeLast('.')
        return "$parent/$base".lowercase()
    }

    /** HDR + CABs no ISO (nomes 8.3 maiúsculos): (hdr, cab1, cab2, ...). */
    private data class CabPair(val hdrPath: String, val cabPaths: List<String>) {
        val allPaths: Set<String> get() = (listOf(hdrPath) + cabPaths).toSet()
    }

    private fun findCabFiles(isoPaths: List<String>): CabPair? {
        val hdr = isoPaths.firstOrNull { it.endsWith(".hdr", ignoreCase = true) } ?: return null
        val cabs = isoPaths.filter { it.endsWith(".cab", ignoreCase = true) }
        if (cabs.isEmpty()) return null
        return CabPair(hdr, cabs)
    }

    /** Número do volume pelo nome ("DATA2.CAB" -> 2; sem número -> 1). */
    private fun cabVolumeNumber(name: String): Int {
        val base = name.substringBeforeLast('.')
        val digits = base.filter { it.isDigit() }
        return digits.toIntOrNull() ?: 1
    }

    /** Abre um ISO (BIN/CUE ou .iso solto) como leitor ISO9660. */
    private fun openIso(imageFile: File, cueFile: File?): Iso9660Reader =
        if (cueFile != null) IsoImage.openBinCue(imageFile, cueFile) else IsoImage.openIso(imageFile)

    // ---- Caminhos ----

    private fun sourceFile(item: InstallableGame): File =
        File(libraryRoot, item.relativePath.replace('/', File.separatorChar))

    /** O `.cue` do `.bin` (mesmo nome base, mesma pasta). */
    private fun cueFileFor(binFile: File): File {
        val cueName = binFile.nameWithoutExtension + ".cue"
        val cue = File(binFile.parentFile, cueName)
        // O .cue pode ter caixa diferente (ex.: CFN-ANTZ.CUE).
        if (cue.isFile) return cue
        binFile.parentFile?.listFiles()
            ?.firstOrNull { it.name.equals(cueName, ignoreCase = true) }
            ?.let { return it }
        error("o .cue de ${binFile.name} não foi encontrado")
    }

    /** Pasta de destino livre (`<Nome>`, `<Nome> (2)`, ...). */
    private fun uniqueTargetDir(dirName: String): File {
        var candidate = File(libraryRoot, dirName)
        var n = 2
        while (candidate.exists()) {
            candidate = File(libraryRoot, "$dirName ($n)")
            n++
        }
        return candidate
    }

    /**
     * Acumula o progresso através das fases: cada fase reporta seus bytes
     * escritos (0..fase) e o tracker soma o que as fases anteriores já
     * escreveram, mantendo um único 0..total. O total é refinado quando os
     * números reais aparecem (depois de abrir o BIN/CAB): cada fase guarda
     * sua estimativa até ser medida, e o total global é sempre a soma das
     * fases (real para as concluídas/atual, estimada para as futuras).
     */
    private class ProgressTracker(
        phaseBytes: Map<InstallPhase, Long>,
        filesTotal: Int,
        private val onProgress: (InstallProgress) -> Unit,
    ) {
        /** Estimativa (depois real) de bytes por fase. */
        private val phaseEstimates = phaseBytes.toMutableMap()
        private var files = filesTotal
        private var committedBytes = 0L
        private var committedFiles = 0
        private var phase = InstallPhase.ZIP

        /** Total global = soma das fases (real/estimada conforme o estado). */
        private val total: Long get() = phaseEstimates.values.sum()

        fun phase(next: InstallPhase, currentFile: String?) {
            phase = next
            emit(currentFile)
        }

        /** Uma fase prevista na estimativa não vai acontecer — tira do total. */
        fun dropPhase(drop: InstallPhase) {
            phaseEstimates.remove(drop)
            emit(null)
        }

        /** Define o total real da fase atual (quando ele aparece). */
        fun setPhaseTotal(bytes: Long, fileCount: Int) {
            phaseEstimates[phase] = bytes
            files = maxOf(files, committedFiles + fileCount)
            emit(null)
        }

        /** Bytes escritos nesta fase (0..fase) + arquivos desta fase. */
        fun reportPhase(writtenInPhase: Long, currentFile: String?, filesInPhase: Int = 0) {
            val written = committedBytes + writtenInPhase
            val done = committedFiles + filesInPhase
            onProgress(
                InstallProgress(
                    phase = phase,
                    writtenBytes = written,
                    totalBytes = total,
                    currentFile = currentFile,
                    filesDone = done,
                    filesTotal = files,
                ),
            )
        }

        /** Fase concluída: soma seus bytes/arquivos ao acumulado. */
        fun commitPhase(bytes: Long, fileCount: Int) {
            phaseEstimates[phase] = bytes
            committedBytes += bytes
            committedFiles += fileCount
            emit(null)
        }

        private fun emit(currentFile: String?) {
            onProgress(
                InstallProgress(
                    phase = phase,
                    writtenBytes = committedBytes,
                    totalBytes = total,
                    currentFile = currentFile,
                    filesDone = committedFiles,
                    filesTotal = files,
                ),
            )
        }
    }
}
