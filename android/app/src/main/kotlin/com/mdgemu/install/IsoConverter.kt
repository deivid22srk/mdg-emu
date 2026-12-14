package com.mdgemu.install

import java.io.File
import java.io.FileOutputStream

/**
 * Converte um jogo em `.cue`/`.bin` (imagem de CD) para um `.iso` jogável
 * — o jogo pronto para rodar direto do ISO, sem instalar/extrair nada.
 *
 * O problema que resolve: o instalador atual extrai o jogo para uma pasta
 * e às vezes não extrai todos os arquivos (além de ser lento e gastar o
 * dobro de espaço). Convertido uma vez, o ISO vira o jogo: o núcleo monta
 * o ISO e roda o `.exe` de dentro dele.
 *
 * Cadeia por tipo de origem:
 * - BIN/CUE com InstallShield CAB (o caso do Antz): lê o ISO9660 do CD,
 *   extrai os arquivos do jogo do CAB (componente `<Data>`) e gera um ISO
 *   novo com esses arquivos — o `.exe` fica na raiz do ISO, pronto para
 *   rodar. As trilhas de áudio (CD-DA) são descartadas (o jogo não as usa
 *   para rodar; o som do jogo vem dos `.wav` dentro do CAB).
 * - BIN/CUE sem CAB (arquivos direto no ISO, como o Batman): os arquivos
 *   do ISO viram o conteúdo do ISO novo (nomes longos preservados via
 *   Joliet).
 * - `.iso` solto: igual ao caso sem CAB (só reempacota + metadados).
 *
 * Em todos os casos o ISO gerado ganha os metadados do MDG Emu
 * ([IsoMetadata]): `MDG-EMU.JSON` (nome) + `COVER.JPG` (capa) na raiz —
 * então, mesmo apagando os dados do app, ao carregar o ISO a biblioteca
 * já mostra o nome e a capa.
 *
 * Antz: o CAB não traz `controller.ini` no topo (só em
 * `Graphics/antztexdic/`, com Video=6 e Mouse que falha ao carregar). O
 * conversor grava o `controller.ini` de topo correto (Video=1, o mesmo
 * embutido no [GameInstaller]) — igual ao instalador faz. Se já houver um
 * no topo, só força o modo de vídeo para 1.
 *
 * Tudo roda fora da main thread (o chamador usa `Dispatchers.IO`).
 * Os erros são `IllegalStateException` com mensagem em pt-BR.
 */
class IsoConverter(
    /** Pasta para os intermediários (CAB extraído) — mesmo filesystem do destino. */
    private val tmpRoot: File,
) {

    /** Fase da conversão (para a barra de progresso). */
    enum class ConvertPhase {
        /** Lendo a imagem de CD / extraindo o CAB. */
        READING,

        /** Escrevendo o `.iso` de saída. */
        WRITING,
    }

    /** Progresso da conversão (um único 0..[totalBytes] por fase). */
    data class ConvertProgress(
        val phase: ConvertPhase,
        val writtenBytes: Long,
        val totalBytes: Long,
        val currentFile: String? = null,
        val filesDone: Int = 0,
        val filesTotal: Int = 0,
    ) {
        val fraction: Float
            get() = if (totalBytes <= 0) 1f else (writtenBytes.toFloat() / totalBytes).coerceIn(0f, 1f)
    }

    /** O que converter (o chamador resolve os arquivos antes). */
    data class ConvertRequest(
        /** Arquivo `.bin` (ou `.iso` solto — aí [cueFile] é null). */
        val sourceFile: File,
        /** Arquivo `.cue` (null quando a origem é um `.iso`). */
        val cueFile: File?,
        /** Nome de exibição do jogo (vai para o `MDG-EMU.JSON`). */
        val gameName: String,
        /** JPEG da capa já redimensionado (≤512px), ou null (sem capa). */
        val coverJpeg: ByteArray?,
        /** Arquivo `.iso` de saída (o chamador escolhe o local). */
        val outputIso: File,
    )

    /** Resultado: o ISO gerado e quantos arquivos de jogo entraram nele. */
    data class ConvertResult(
        val outputIso: File,
        val gameFiles: Int,
        val gameBytes: Long,
    )

    companion object {
        /** Nome do controller.ini de topo do Antz (corrigido). */
        const val ANTZ_CONTROLLER_INI = "controller.ini"

        /** Resolve o `.cue` do `.bin` (mesmo nome base, mesma pasta). */
        fun cueFileFor(binFile: File): File {
            val cueName = binFile.nameWithoutExtension + ".cue"
            val cue = File(binFile.parentFile, cueName)
            if (cue.isFile) return cue
            binFile.parentFile?.listFiles()
                ?.firstOrNull { it.name.equals(cueName, ignoreCase = true) }
                ?.let { return it }
            error("o .cue de ${binFile.name} não foi encontrado")
        }

        /** Resolve o `.bin` do `.cue` (linha FILE, ou mesmo nome base). */
        fun binFileFor(cueFile: File): File {
            val cue = CueFile.parse(cueFile.readText(Charsets.UTF_8))
            val first = cue.tracks.firstOrNull()
                ?: error("o .cue não tem nenhuma trilha")
            val bin = File(cueFile.parentFile, first.file)
            if (bin.isFile) return bin
            // O nome no .cue pode ter caixa diferente.
            cueFile.parentFile?.listFiles()
                ?.firstOrNull { it.name.equals(first.file, ignoreCase = true) }
                ?.let { return it }
            error("o .bin de ${cueFile.name} não foi encontrado (${first.file})")
        }

        /** Nome de arquivo `.iso` válido a partir do nome do jogo. */
        fun isoFileName(gameName: String): String {
            val clean = GameInstaller.sanitizeDirName(gameName)
            return "$clean.iso"
        }

        /** Arquivo de saída livre (`<Nome>.iso`, `<Nome> (2).iso`, ...). */
        fun uniqueOutputFile(dir: File, gameName: String): File {
            val base = isoFileName(gameName).substringBeforeLast('.')
            var candidate = File(dir, "$base.iso")
            var n = 2
            while (candidate.exists()) {
                candidate = File(dir, "$base ($n).iso")
                n++
            }
            return candidate
        }
    }

    /**
     * Converte [request] e devolve o resultado. [onProgress] recebe o
     * progresso (fases READING e WRITING); [isCancelled] aborta (e apaga
     * o ISO parcial).
     */
    fun convert(
        request: ConvertRequest,
        onProgress: (ConvertProgress) -> Unit = {},
        isCancelled: () -> Boolean = { false },
    ): ConvertResult {
        val tmpDir = File(tmpRoot, ".iso-convert-tmp")
        try {
            tmpDir.deleteRecursively()
            tmpDir.mkdirs()
            // 1. Lê a imagem de origem (BIN/CUE ou ISO solto).
            val reader = openSource(request)
            val isoFiles = reader.listFilesJoliet()
            val cab = findCabFiles(isoFiles.map { it.path })
            // 2. Arquivos do jogo: do CAB (se houver) ou do ISO direto.
            val gameFiles: List<Iso9660Writer.SourceFile>
            val isAntz: Boolean
            if (cab != null) {
                val extracted = extractCabToTemp(reader, isoFiles, cab, tmpDir, onProgress, isCancelled)
                gameFiles = extracted.first
                isAntz = extracted.second
            } else {
                gameFiles = isoFiles.map { isoFile ->
                    Iso9660Writer.SourceFile(
                        path = isoFile.path,
                        size = isoFile.size,
                        writeTo = { out ->
                            reader.extractFile(isoFile, out, isCancelled = isCancelled)
                        },
                    )
                }
                isAntz = gameFiles.any {
                    it.path.endsWith(".exe", ignoreCase = true) &&
                        "antz" in it.path.lowercase()
                }
            }
            if (gameFiles.isEmpty()) error("a imagem não tem arquivos de jogo")
            // 3. Antz: garante o controller.ini de topo com Video=1.
            val withController = applyAntzControllerFix(gameFiles, isAntz)
            // 4. Metadados (nome + capa) na raiz do ISO.
            val withMetadata = withController + metadataFiles(request)
            // 5. Escreve o ISO.
            val totalBytes = withMetadata.sumOf { it.size }
            onProgress(
                ConvertProgress(
                    phase = ConvertPhase.WRITING,
                    writtenBytes = 0,
                    totalBytes = totalBytes,
                    filesTotal = withMetadata.size,
                ),
            )
            val written = FileOutputStream(request.outputIso).use { fileOut ->
                Iso9660Writer.write(
                    volumeLabel = request.gameName,
                    files = withMetadata,
                    out = fileOut,
                    onProgress = { w ->
                        onProgress(
                            ConvertProgress(
                                phase = ConvertPhase.WRITING,
                                writtenBytes = w,
                                totalBytes = totalBytes,
                                filesTotal = withMetadata.size,
                            ),
                        )
                    },
                )
            }
            onProgress(
                ConvertProgress(
                    phase = ConvertPhase.WRITING,
                    writtenBytes = written,
                    totalBytes = totalBytes,
                    filesTotal = withMetadata.size,
                    filesDone = withMetadata.size,
                ),
            )
            return ConvertResult(
                outputIso = request.outputIso,
                // Arquivos de jogo (sem os metadados MDG-EMU.JSON/COVER.JPG).
                gameFiles = withController.size,
                gameBytes = totalBytes,
            )
        } catch (e: Throwable) {
            request.outputIso.delete()
            throw e
        } finally {
            tmpDir.deleteRecursively()
        }
    }

    // ---- Origem ----

    private fun openSource(request: ConvertRequest): Iso9660Reader =
        if (request.cueFile != null) {
            IsoImage.openBinCue(request.sourceFile, request.cueFile)
        } else {
            IsoImage.openIso(request.sourceFile)
        }

    /** HDR + CABs no ISO (nomes como vieram — Joliet ou 8.3). */
    private data class CabPair(val hdrPath: String, val cabPaths: List<String>) {
        val allPaths: Set<String> get() = (listOf(hdrPath) + cabPaths).toSet()
    }

    private fun findCabFiles(isoPaths: List<String>): CabPair? {
        val hdr = isoPaths.firstOrNull { it.endsWith(".hdr", ignoreCase = true) } ?: return null
        val cabs = isoPaths.filter { it.endsWith(".cab", ignoreCase = true) }
        if (cabs.isEmpty()) return null
        return CabPair(hdr, cabs)
    }

    // ---- CAB ----

    /**
     * Extrai o HDR + CABs para o temporário, abre o CAB e devolve os
     * arquivos do jogo como [SourceFile] (lidos do CAB sob demanda) e se
     * o jogo é o Antz.
     */
    private fun extractCabToTemp(
        reader: Iso9660Reader,
        isoFiles: List<Iso9660Reader.IsoFile>,
        cab: CabPair,
        tmpDir: File,
        onProgress: (ConvertProgress) -> Unit,
        isCancelled: () -> Boolean,
    ): Pair<List<Iso9660Writer.SourceFile>, Boolean> {
        val cabIsoFiles = isoFiles.filter { it.path in cab.allPaths }
        val cabIsoTotal = cabIsoFiles.sumOf { it.size }
        val cabDir = File(tmpDir, "cab")
        var written = 0L
        for (isoFile in cabIsoFiles) {
            if (isCancelled()) error("conversão cancelada")
            // Caminho completo (com subdiretórios) para dois CABs de
            // subdiretórios diferentes não colidirem no temporário.
            val dest = File(cabDir, isoFile.path)
            dest.parentFile?.mkdirs()
            FileOutputStream(dest).use { out ->
                reader.extractFile(
                    isoFile, out,
                    onProgress = { w ->
                        onProgress(
                            ConvertProgress(
                                phase = ConvertPhase.READING,
                                writtenBytes = written + w,
                                totalBytes = cabIsoTotal,
                                currentFile = isoFile.path,
                            ),
                        )
                    },
                    isCancelled = isCancelled,
                )
            }
            written += isoFile.size
        }
        val allCabFiles = cabDir.walkTopDown().filter { it.isFile }.toList()
        val hdrFile = allCabFiles
            .firstOrNull { it.name.endsWith(".hdr", ignoreCase = true) }
            ?: error("o .hdr do instalador não foi encontrado")
        val volumes = HashMap<Int, File>()
        allCabFiles
            .filter { it.name.endsWith(".cab", ignoreCase = true) }
            .forEach { file -> volumes[cabVolumeNumber(file.name)] = file }
        if (volumes.isEmpty()) error("nenhum .cab do instalador encontrado")
        val cabReader = InstallShieldCab(hdrFile, volumes)
        val entries = cabReader.gameEntries()
        if (entries.isEmpty()) error("o instalador não tem arquivos do jogo")
        val isAntz = entries.any {
            it.name.endsWith(".exe", ignoreCase = true) && "antz" in it.name.lowercase()
        }
        val files = entries.map { entry ->
            Iso9660Writer.SourceFile(
                path = entry.installPath,
                size = entry.expandedSize,
                writeTo = { out ->
                    cabReader.extract(entry, out, isCancelled = isCancelled)
                },
            )
        }
        return files to isAntz
    }

    /** Número do volume pelo nome ("DATA2.CAB" -> 2; sem número -> 1). */
    private fun cabVolumeNumber(name: String): Int {
        val base = name.substringBeforeLast('.')
        val digits = base.filter { it.isDigit() }
        return digits.toIntOrNull() ?: 1
    }

    // ---- Antz: controller.ini ----

    /**
     * Antz: garante um `controller.ini` no topo com Video=1. Se já houver
     * um no topo, patcha o modo de vídeo; se não houver, adiciona o
     * conteúdo correto embutido. Jogos que não são o Antz passam direto.
     */
    private fun applyAntzControllerFix(
        files: List<Iso9660Writer.SourceFile>,
        isAntz: Boolean,
    ): List<Iso9660Writer.SourceFile> {
        if (!isAntz) return files
        val top = files.firstOrNull { it.path.equals(ANTZ_CONTROLLER_INI, ignoreCase = true) }
        if (top != null) {
            // Patcha o conteúdo (lê os bytes, troca o modo, reescreve).
            val buffer = java.io.ByteArrayOutputStream()
            top.writeTo(buffer)
            val original = buffer.toByteArray()
            val patched = GameInstaller.patchControllerVideoMode1(original)
                ?: return files // layout inválido: não toca no arquivo
            if (patched.contentEquals(original)) return files
            val patchedFile = Iso9660Writer.SourceFile(
                path = top.path,
                size = patched.size.toLong(),
                writeTo = { out -> out.write(patched) },
            )
            return files.map { if (it === top) patchedFile else it }
        }
        val embedded = GameInstaller.decodeBase64(GameInstaller.ANTZ_CONTROLLER_INI_BASE64)
        val added = Iso9660Writer.SourceFile(
            path = ANTZ_CONTROLLER_INI,
            size = embedded.size.toLong(),
            writeTo = { out -> out.write(embedded) },
        )
        return files + added
    }

    // ---- Metadados ----

    private fun metadataFiles(request: ConvertRequest): List<Iso9660Writer.SourceFile> {
        val json = IsoMetadata.buildJson(
            request.gameName,
            if (request.coverJpeg != null) IsoMetadata.DEFAULT_COVER_NAME else null,
        )
        val out = ArrayList<Iso9660Writer.SourceFile>()
        out.add(
            Iso9660Writer.SourceFile(
                path = IsoMetadata.JSON_NAME,
                size = json.size.toLong(),
                writeTo = { it.write(json) },
            ),
        )
        if (request.coverJpeg != null) {
            val cover = request.coverJpeg
            out.add(
                Iso9660Writer.SourceFile(
                    path = IsoMetadata.DEFAULT_COVER_NAME,
                    size = cover.size.toLong(),
                    writeTo = { it.write(cover) },
                ),
            )
        }
        return out
    }
}
