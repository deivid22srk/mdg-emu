package com.mdgemu

import android.content.Context
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import com.mdgemu.data.LogStore
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.util.zip.ZipInputStream
import org.json.JSONObject

/**
 * Driver Vulkan personalizado (Turnip/Mesa) no formato de pacote AdrenoTools.
 *
 * Um pacote AdrenoTools é um zip com `meta.json` e um `.so` principal (HAL
 * Vulkan, ex. `vulkan.ad07xx.so`/`vulkan.purple.so`) + eventuais `.so` de
 * suporte ao lado. Também aceita zips Winlator/WN-Turnip sem `meta.json`
 * (detecta o principal por nome) e um `.so` avulso.
 *
 * Cada driver importado vira uma pasta própria em
 * `filesDir/turnip-drivers/<id>/` com todos os `.so` do pacote (somente
 * leitura) e um `.mdg-driver.json` com nome/versão/metadados. Assim o
 * usuário pode manter vários drivers instalados e escolher um — ou voltar
 * ao driver do sistema — na tela Vídeo.
 *
 * O carregamento no jogo é feito pelo `libadrenotools` (Rust/JNI chama
 * `adrenotools_open_libvulkan`), que resolve o namespace do Android e as
 * bibliotecas privadas do sistema (`libhardware.so`, etc.). Ver
 * `crates/emu-gpu/src/android_driver.rs`.
 */
data class InstalledDriver(
    /** Id estável (nome da pasta em `filesDir/turnip-drivers/`). */
    val id: String,
    /** Nome de exibição (`meta.json` → `name`, ou o nome do arquivo). */
    val displayName: String,
    /** Caminho absoluto do `.so` principal extraído (passado ao núcleo). */
    val soPath: String,
    /** Nome do arquivo do `.so` principal dentro da pasta do driver. */
    val libraryName: String,
    /** Pasta do pacote (todos os `.so` de suporte ficam aqui ao lado). */
    val dirPath: String,
    val installedAt: Long,
    val sizeBytes: Long,
    val version: String? = null,
    val vendor: String? = null,
    val author: String? = null,
    val description: String? = null,
    val packageVersion: String? = null,
    val sourceName: String? = null,
) {
    /** Linha curta de metadados para a lista de drivers. */
    fun metadataLine(): String {
        val parts = mutableListOf<String>()
        version?.let { parts += "v$it" }
        vendor?.let { parts += it }
        packageVersion?.let { parts += "pkg $it" }
        if (sizeBytes > 0) parts += formatSize(sizeBytes)
        return parts.joinToString(" • ")
    }

    private fun formatSize(bytes: Long): String = when {
        bytes >= 1024L * 1024L -> String.format(
            java.util.Locale.US,
            "%.1f MB",
            bytes / (1024.0 * 1024.0),
        )
        bytes >= 1024L -> "${bytes / 1024} KB"
        else -> "$bytes B"
    }
}

object TurnipDriver {

    private const val DIR_NAME = "turnip-drivers"
    private const val LEGACY_DIR_NAME = "turnip-driver"
    private const val META_FILE = ".mdg-driver.json"
    private const val MAX_ENTRIES = 128
    private const val MAX_SO_BYTES = 64L * 1024 * 1024
    private const val MAX_TOTAL_SO_BYTES = 256L * 1024 * 1024
    private const val MAX_META_BYTES = 64 * 1024

    /** Pasta onde ficam todos os drivers importados. */
    fun driversDir(context: Context): File =
        File(context.filesDir, DIR_NAME).apply { mkdirs() }

    /** Pasta antiga (driver único) — usada só para migração. */
    private fun legacyDir(context: Context): File = File(context.filesDir, LEGACY_DIR_NAME)

    /**
     * Lista os drivers instalados (mais recentes primeiro). Entradas sem
     * `.so` principal ou com metadados inválidos ficam de fora.
     */
    fun list(context: Context): List<InstalledDriver> {
        val root = driversDir(context)
        val dirs = root.listFiles { f -> f.isDirectory } ?: return emptyList()
        return dirs.mapNotNull { dir -> readInstalled(dir) }
            .sortedByDescending { it.installedAt }
    }

    private fun readInstalled(dir: File): InstalledDriver? {
        val metaFile = File(dir, META_FILE)
        if (!metaFile.isFile) return null
        val obj = runCatching { JSONObject(metaFile.readText(Charsets.UTF_8)) }.getOrNull()
            ?: return null
        val libraryName = obj.optString("libraryName").takeIf { it.isNotBlank() } ?: return null
        val so = File(dir, libraryName)
        if (!so.isFile) return null
        fun clean(key: String): String? = obj.optString(key).takeIf { it.isNotBlank() }
        return InstalledDriver(
            id = obj.optString("id").takeIf { it.isNotBlank() } ?: dir.name,
            displayName = clean("displayName") ?: libraryName,
            soPath = so.absolutePath,
            libraryName = libraryName,
            dirPath = dir.absolutePath,
            installedAt = obj.optLong("installedAt", dir.lastModified()),
            sizeBytes = obj.optLong("sizeBytes", so.length()),
            version = clean("version"),
            vendor = clean("vendor"),
            author = clean("author"),
            description = clean("description"),
            packageVersion = clean("packageVersion"),
            sourceName = clean("sourceName"),
        )
    }

    /**
     * Valida o pacote/arquivo em [uri] e instala como um NOVO driver (não
     * apaga os já instalados). Aceita zip AdrenoTools, zip Winlator sem
     * `meta.json` e `.so` avulso. Falha com mensagem em pt-BR (para a UI)
     * em vez de lançar.
     */
    fun install(context: Context, uri: Uri): Result<InstalledDriver> = runCatching {
        val sourceName = queryDisplayName(context, uri) ?: "driver.zip"
        val magic = readMagic(context, uri)
        val isZip = magic.size >= 4 &&
            magic[0] == 0x50.toByte() && magic[1] == 0x4B.toByte() &&
            magic[2] == 0x03.toByte() && magic[3] == 0x04.toByte()
        val isElf = magic.size >= 4 && magic[0] == 0x7f.toByte() &&
            magic[1] == 'E'.code.toByte() && magic[2] == 'L'.code.toByte() &&
            magic[3] == 'F'.code.toByte()
        if (!isZip && !isElf) error("o arquivo não é um .zip de driver nem um .so")
        val soFiles = mutableListOf<SoCandidate>()
        var metaJson: JSONObject? = null
        try {
            if (isZip) {
                metaJson = readZip(context, uri, soFiles)
            } else {
                val tmp = File.createTempFile("turnip-", ".so", context.cacheDir)
                val input = context.contentResolver.openInputStream(uri)
                    ?: error("não consegui abrir o arquivo")
                try {
                    val size = input.use { stream ->
                        FileOutputStream(tmp).use { out ->
                            copyStreamToFile(stream, out, MAX_SO_BYTES)
                        }
                    }
                    val name = sourceName.takeIf { it.endsWith(".so", ignoreCase = true) }
                        ?: "libvulkan_freedreno.so"
                    soFiles += SoCandidate(name, tmp, size)
                } catch (e: Throwable) {
                    tmp.delete()
                    throw e
                }
            }
            // Campos extras do ADPKG: schemaVersion/minApi só valem quando
            // presentes (pacotes antigos omitem ambos).
            metaJson?.let { meta ->
                if (meta.has("schemaVersion") && meta.optInt("schemaVersion", 0) != 1) {
                    error(
                        "meta.json com schemaVersion ${meta.optInt("schemaVersion")} " +
                            "não suportado (esperado 1)",
                    )
                }
                val minApi = listOf("minApi", "min_android", "minAndroid")
                    .firstNotNullOfOrNull { key ->
                        meta.optInt(key, 0).takeIf { it > 0 }
                    } ?: 0
                if (minApi > Build.VERSION.SDK_INT) {
                    error(
                        "o driver exige Android API $minApi " +
                            "(este aparelho: API ${Build.VERSION.SDK_INT})",
                    )
                }
            }
            val libraryName = metaJson?.let { meta ->
                listOf("libraryName", "library_name", "library", "driverName")
                    .firstNotNullOfOrNull { meta.optString(it).takeIf { s -> s.isNotBlank() } }
            }
            val chosen = when {
                libraryName != null -> soFiles.firstOrNull {
                    it.name.equals(libraryName, ignoreCase = true)
                } ?: error("meta.json pede $libraryName, que não está no pacote")
                soFiles.isEmpty() -> error("o pacote não contém nenhum driver (.so)")
                soFiles.size == 1 -> soFiles.single()
                else -> {
                    val best = soFiles.maxByOrNull { driverNameScore(it.name) }
                    if (best == null || driverNameScore(best.name) <= 0) {
                        error("não identifiquei o .so principal do driver no pacote")
                    }
                    best
                }
            }
            checkElfAarch64(chosen.file)
            val dir = driversDir(context)
            val staging = File(
                context.cacheDir,
                "driver-stage-${System.currentTimeMillis()}-${System.nanoTime()}",
            )
            try {
                if (!staging.mkdirs()) error("não consegui criar a pasta temporária do driver")
                var totalSize = 0L
                for (candidate in soFiles) {
                    val target = File(staging, candidate.name)
                    if (!candidate.file.renameTo(target)) {
                        candidate.file.copyTo(target, overwrite = true)
                        candidate.file.delete()
                    }
                    target.setReadOnly()
                    totalSize += target.length()
                }
                val chosenTarget = File(staging, chosen.name)
                if (!chosenTarget.isFile) error("falha ao mover o .so do driver")
                val displayName = metaJson?.let { meta ->
                    listOf("name", "displayName", "driverName")
                        .firstNotNullOfOrNull { key ->
                            meta.optString(key).takeIf { s -> s.isNotBlank() }
                        }
                } ?: sourceName.removeSuffix(".zip").removeSuffix(".so")
                fun metaStr(vararg keys: String): String? = metaJson?.let { meta ->
                    keys.firstNotNullOfOrNull { key ->
                        meta.optString(key).takeIf { s -> s.isNotBlank() }
                    }
                }
                val now = System.currentTimeMillis()
                val id = uniqueDriverId(dir, displayName, now)
                val installed = InstalledDriver(
                    id = id,
                    displayName = displayName,
                    soPath = File(dir, "$id/${chosen.name}").absolutePath,
                    libraryName = chosen.name,
                    dirPath = File(dir, id).absolutePath,
                    installedAt = now,
                    sizeBytes = totalSize,
                    version = metaStr("driverVersion", "version"),
                    vendor = metaStr("vendor"),
                    author = metaStr("author"),
                    description = metaStr("description"),
                    packageVersion = metaStr("packageVersion"),
                    sourceName = sourceName,
                )
                writeMeta(staging, installed)
                val finalDir = File(dir, id)
                if (!staging.renameTo(finalDir)) {
                    staging.copyRecursively(finalDir, overwrite = true)
                    staging.deleteRecursively()
                }
                LogStore.log(
                    "driver",
                    "driver instalado: ${installed.displayName} " +
                        "(${installed.libraryName}, ${soFiles.size} .so(s), ${installed.sizeBytes} B)",
                )
                installed
            } finally {
                if (staging.exists()) staging.deleteRecursively()
            }
        } finally {
            soFiles.forEach { it.file.delete() }
        }
    }

    /** Remove um driver instalado pelo [id]. */
    fun delete(context: Context, id: String) {
        if (id.isBlank() || id.contains('/') || id.contains("..")) return
        val root = driversDir(context)
        val target = File(root, id)
        val rootPath = root.canonicalPath + File.separator
        if (!target.canonicalPath.startsWith(rootPath)) return
        target.deleteRecursively()
    }

    /**
     * Migra o driver único antigo (`filesDir/turnip-driver/`) para a nova
     * biblioteca (`filesDir/turnip-drivers/<id>/`) sem o usuário reinstalar.
     * Devolve o driver migrado, ou null se não havia nada antigo válido.
     */
    fun migrateLegacy(context: Context, legacyPath: String?, legacyName: String?): InstalledDriver? {
        if (legacyPath.isNullOrBlank()) return null
        val so = File(legacyPath)
        val oldRoot = legacyDir(context)
        if (!so.isFile || !oldRoot.isDirectory) return null
        val oldRootPath = oldRoot.canonicalPath + File.separator
        val soCanonical = runCatching { so.canonicalPath }.getOrNull() ?: return null
        if (!soCanonical.startsWith(oldRootPath)) return null
        val dir = driversDir(context)
        val id = uniqueDriverId(dir, legacyName ?: so.nameWithoutExtension, System.currentTimeMillis())
        val targetDir = File(dir, id)
        val moved = oldRoot.renameTo(targetDir)
        val finalRoot = if (moved) {
            targetDir
        } else {
            oldRoot.copyRecursively(targetDir, overwrite = true)
            oldRoot.deleteRecursively()
            targetDir
        }
        val finalSo = File(finalRoot, so.name)
        if (!finalSo.isFile) return null
        finalSo.setReadOnly()
        finalRoot.listFiles { f -> f.isFile && f.name.endsWith(".so", true) }
            ?.forEach { it.setReadOnly() }
        val totalSize = finalRoot.listFiles { f -> f.isFile && f.name.endsWith(".so", true) }
            ?.sumOf { it.length() } ?: finalSo.length()
        val installed = InstalledDriver(
            id = id,
            displayName = legacyName?.takeIf { it.isNotBlank() } ?: so.nameWithoutExtension,
            soPath = finalSo.absolutePath,
            libraryName = so.name,
            dirPath = finalRoot.absolutePath,
            installedAt = System.currentTimeMillis(),
            sizeBytes = totalSize,
            sourceName = "legacy",
        )
        writeMeta(finalRoot, installed)
        LogStore.log("driver", "driver antigo migrado para a biblioteca: ${installed.displayName}")
        return installed
    }

    private fun writeMeta(dir: File, driver: InstalledDriver) {
        val obj = JSONObject()
            .put("id", driver.id)
            .put("displayName", driver.displayName)
            .put("libraryName", driver.libraryName)
            .put("installedAt", driver.installedAt)
            .put("sizeBytes", driver.sizeBytes)
        driver.version?.let { obj.put("version", it) }
        driver.vendor?.let { obj.put("vendor", it) }
        driver.author?.let { obj.put("author", it) }
        driver.description?.let { obj.put("description", it) }
        driver.packageVersion?.let { obj.put("packageVersion", it) }
        driver.sourceName?.let { obj.put("sourceName", it) }
        File(dir, META_FILE).writeText(obj.toString(), Charsets.UTF_8)
    }

    private fun uniqueDriverId(root: File, displayName: String, now: Long): String {
        val slug = displayName.lowercase()
            .replace(Regex("[^a-z0-9]+"), "-")
            .trim('-')
            .take(28)
            .ifEmpty { "driver" }
        val base = "$slug-${now.toString(36)}"
        var id = base
        var n = 1
        while (File(root, id).exists()) {
            n += 1
            id = "$base-$n"
        }
        return id
    }

    private data class SoCandidate(val name: String, val file: File, val size: Long)

    private fun queryDisplayName(context: Context, uri: Uri): String? {
        runCatching {
            context.contentResolver.query(
                uri,
                arrayOf(OpenableColumns.DISPLAY_NAME),
                null,
                null,
                null,
            )?.use { cursor ->
                if (cursor.moveToFirst()) {
                    val idx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    if (idx >= 0) {
                        val value = cursor.getString(idx)
                        if (!value.isNullOrBlank()) return value
                    }
                }
            }
        }
        return uri.lastPathSegment?.substringAfterLast('/')?.takeIf { it.isNotBlank() }
    }

    private fun readMagic(context: Context, uri: Uri): ByteArray {
        return runCatching {
            context.contentResolver.openInputStream(uri)?.use { stream ->
                val buf = ByteArray(4)
                val n = stream.read(buf)
                if (n <= 0) ByteArray(0) else buf.copyOf(n)
            } ?: ByteArray(0)
        }.getOrDefault(ByteArray(0))
    }

    /** Lê o zip: lê meta.json e copia cada `.so` único para um temp. */
    private fun readZip(
        context: Context,
        uri: Uri,
        soFiles: MutableList<SoCandidate>,
    ): JSONObject? {
        val input = context.contentResolver.openInputStream(uri)
            ?: error("não consegui abrir o arquivo")
        var metaJson: JSONObject? = null
        var metaDepth = Int.MAX_VALUE
        val seenNames = HashSet<String>()
        var totalSoBytes = 0L
        input.use { stream ->
            ZipInputStream(stream).use { zip ->
                var entries = 0
                while (true) {
                    val entry = zip.nextEntry ?: break
                    if (++entries > MAX_ENTRIES) error("zip com entradas demais")
                    val name = entry.name
                    if (entry.isDirectory) {
                        zip.closeEntry()
                        continue
                    }
                    if (name.startsWith("/") || name.split('/').any { it == ".." } || name.contains('\\')) {
                        error("zip com caminho inválido: $name")
                    }
                    val base = name.substringAfterLast('/')
                    when {
                        base == "meta.json" -> {
                            val bytes = zip.readBytes(MAX_META_BYTES)
                            val parsed = runCatching {
                                JSONObject(String(bytes, Charsets.UTF_8))
                            }.getOrNull()
                            val depth = name.count { it == '/' }
                            if (parsed != null && depth < metaDepth) {
                                metaJson = parsed
                                metaDepth = depth
                            }
                        }
                        base.endsWith(".so", ignoreCase = true) -> {
                            val key = base.lowercase()
                            if (key !in seenNames) {
                                seenNames += key
                                val tmp = File.createTempFile("turnip-", ".so", context.cacheDir)
                                try {
                                    val size = zip.copyToCapped(tmp, MAX_SO_BYTES)
                                    totalSoBytes += size
                                    if (totalSoBytes > MAX_TOTAL_SO_BYTES) {
                                        tmp.delete()
                                        error("driver com .so demais no pacote")
                                    }
                                    soFiles += SoCandidate(base, tmp, size)
                                } catch (e: Throwable) {
                                    tmp.delete()
                                    throw e
                                }
                            }
                        }
                        else -> {
                            // Ignora o resto (README, libs não-.so, etc.).
                        }
                    }
                    zip.closeEntry()
                }
            }
        }
        return metaJson
    }

    /** Pontua um `.so` candidato a principal em pacotes sem meta.json. */
    private fun driverNameScore(name: String): Int {
        val n = name.lowercase()
        return when {
            n == "libvulkan_freedreno.so" || n == "libvulkan_turnip.so" -> 100
            n.startsWith("vulkan.") -> 90
            n.startsWith("libvulkan") -> 80
            n.contains("vulkan") -> 70
            n.contains("glnext") || n.contains("llvm") -> 0
            else -> 10
        }
    }

    /** Copia o stream para [dest] com teto de [cap] bytes; falha se passar. */
    private fun ZipInputStream.copyToCapped(dest: File, cap: Long): Long =
        FileOutputStream(dest).use { out -> copyStreamToFile(this, out, cap) }

    private fun copyStreamToFile(
        input: java.io.InputStream,
        out: java.io.OutputStream,
        cap: Long,
    ): Long {
        var total = 0L
        val buf = ByteArray(32 * 1024)
        while (true) {
            val read = input.read(buf)
            if (read < 0) break
            total += read
            if (total > cap) error("driver .so maior que ${cap / 1024 / 1024} MiB")
            out.write(buf, 0, read)
        }
        return total
    }

    /** Lê no máximo [cap] bytes do stream atual. */
    private fun ZipInputStream.readBytes(cap: Int): ByteArray {
        val out = ByteArrayOutputStream()
        val buf = ByteArray(8 * 1024)
        var total = 0
        while (true) {
            val read = read(buf)
            if (read < 0) break
            total += read
            if (total > cap) error("meta.json maior que $cap bytes")
            out.write(buf, 0, read)
        }
        return out.toByteArray()
    }

    /** Confere o cabeçalho ELF: magia, ELF64, little-endian, EM_AARCH64 (183). */
    private fun checkElfAarch64(file: File) {
        val header = ByteArray(20)
        file.inputStream().use { stream ->
            if (stream.read(header) < 20) error("driver .so curto demais")
        }
        val ok = header[0] == 0x7f.toByte() && header[1] == 'E'.code.toByte() &&
            header[2] == 'L'.code.toByte() && header[3] == 'F'.code.toByte() &&
            header[4] == 2.toByte() && // ELFCLASS64
            header[5] == 1.toByte() && // ELFDATA2LSB
            ((header[18].toInt() and 0xff) or ((header[19].toInt() and 0xff) shl 8)) == 183
        if (!ok) error("o .so não é um driver ELF aarch64 (64 bits)")
    }
}
