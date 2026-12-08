package com.mdgemu.install

import java.io.File
import java.io.FileOutputStream
import java.util.zip.ZipFile

/**
 * Extração de `.zip` com `java.util.zip.ZipFile`.
 *
 * O `ZipFile` lê o diretório central — os tamanhos descomprimidos estão
 * disponíveis antes de extrair, então o progresso (bytes escritos/total) e
 * a checagem de espaço são exatos, sem varrer o arquivo duas vezes.
 *
 * Proteções: rejeita entradas com caminho absoluto ou `..` (Zip Slip) e
 * remove a pasta de nível superior comum (ex.: o ZIP do Antz tem tudo
 * dentro de `Antz_Extreme_Racing_Win_ROM_EN/` — o jogo vai direto para
 * `<biblioteca>/<Nome do Jogo>/`, sem uma pasta extra no meio).
 */
object ZipExtractor {

    data class ZipEntryInfo(
        val name: String,
        val sizeBytes: Long,
        val isDirectory: Boolean,
    )

    private const val BUFFER_SIZE = 64 * 1024

    /** Lista as entradas do ZIP (diretório central; não extrai nada). */
    fun list(zipFile: File): List<ZipEntryInfo> {
        ZipFile(zipFile).use { zip ->
            return zip.entries().asSequence().map { entry ->
                ZipEntryInfo(entry.name, entry.size.coerceAtLeast(0), entry.isDirectory)
            }.toList()
        }
    }

    /** Soma dos tamanhos descomprimidos (para espaço e progresso). */
    fun totalUncompressedBytes(zipFile: File): Long =
        list(zipFile).filter { !it.isDirectory }.sumOf { it.sizeBytes }

    /**
     * Extrai o ZIP para [destDir] (criado se não existir).
     *
     * [onProgress] recebe os bytes já escritos (0..total); [isCancelled]
     * aborta a extração. Devolve os arquivos extraídos, relativos a
     * [destDir] (com a pasta de nível superior comum removida).
     * Falha se alguma entrada tiver caminho inválido (Zip Slip).
     */
    fun extract(
        zipFile: File,
        destDir: File,
        onProgress: (Long) -> Unit = {},
        isCancelled: () -> Boolean = { false },
    ): List<String> {
        val entries = list(zipFile)
        val stripPrefix = commonTopLevelDir(entries.map { it.name })
        val total = entries.filter { !it.isDirectory }.sumOf { it.sizeBytes }
        val extracted = ArrayList<String>()
        var written = 0L
        val destCanonical = destDir.canonicalPath
        ZipFile(zipFile).use { zip ->
            for (info in entries) {
                if (isCancelled()) error("instalação cancelada")
                val rel = strip(info.name, stripPrefix)
                if (rel.isEmpty()) continue // a própria pasta de nível superior
                val target = File(destDir, rel)
                // Zip Slip: o caminho resolvido precisa ficar dentro do destino.
                if (!target.canonicalPath.startsWith("$destCanonical${File.separator}")) {
                    error("caminho inválido no zip: ${info.name}")
                }
                if (info.isDirectory || info.name.endsWith("/")) {
                    target.mkdirs()
                    continue
                }
                target.parentFile?.mkdirs()
                zip.getInputStream(zip.getEntry(info.name)).use { input ->
                    FileOutputStream(target).use { out ->
                        val buf = ByteArray(BUFFER_SIZE)
                        while (true) {
                            if (isCancelled()) error("instalação cancelada")
                            val read = input.read(buf)
                            if (read < 0) break
                            out.write(buf, 0, read)
                            written += read
                            onProgress(written)
                        }
                    }
                }
                extracted.add(rel)
            }
        }
        if (total > 0) onProgress(total)
        return extracted
    }

    /** Remove o prefixo de nível superior de [name] ("" se for a pasta em si). */
    private fun strip(name: String, prefix: String?): String {
        if (prefix == null) return name.trimStart('/')
        val clean = name.trimStart('/')
        if (clean == prefix) return ""
        return if (clean.startsWith("$prefix/")) clean.substring(prefix.length + 1) else clean
    }

    /**
     * A pasta de nível superior comum, quando TODAS as entradas estão dentro
     * de uma única pasta (ex.: "Antz_Extreme_Racing_Win_ROM_EN"). `null` se
     * houver arquivos na raiz ou mais de uma pasta de nível superior.
     */
    fun commonTopLevelDir(names: List<String>): String? {
        val tops = HashSet<String>()
        for (raw in names) {
            val name = raw.trimStart('/')
            if (name.isEmpty()) continue
            val first = name.substringBefore('/')
            if (first == ".." || first == ".") {
                // ".." não é pasta: não há prefixo comum seguro (e o
                // Zip Slip seria mascarado se o ".." fosse removido).
                return null
            }
            if (!name.contains('/')) {
                // Arquivo na raiz: não há pasta comum.
                return null
            }
            tops.add(first)
            if (tops.size > 1) return null
        }
        return tops.singleOrNull()
    }
}
