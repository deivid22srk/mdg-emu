package com.mdgemu

import android.content.Context
import android.net.Uri
import com.mdgemu.data.LogStore
import java.io.File
import java.io.FileOutputStream
import java.util.zip.ZipInputStream
import org.json.JSONObject

/**
 * Driver Vulkan personalizado (Turnip/Mesa) no formato de pacote AdrenoTools.
 *
 * Um pacote AdrenoTools é um zip com um `meta.json` e um `.so` (o driver HAL,
 * ex. `vulkan.ad07xx.so`). O `.so` é um HAL Vulkan puro: exporta só o símbolo
 * `HMI`, então o núcleo o carrega pela interface HAL (`dlopen` → `HMI` →
 * `open("vk0")` → `GetInstanceProcAddr`) — ver `emu-gpu/src/android_driver.rs`.
 *
 * O zip NÃO pode ser carregado direto: o SAF entrega uma URI de conteúdo, e
 * `dlopen` precisa de um caminho POSIX. Por isso o `.so` é extraído para o
 * armazenamento interno do app (`filesDir/turnip-driver/`), que é o único
 * lugar de onde um driver personalizado pode ser carregado (nunca do
 * cartão/SD — o mesmo requisito do libadrenotools).
 *
 * Validação do zip: precisa conter um `.so`; se houver `meta.json`, o campo
 * `libraryName` diz qual `.so` usar (sem ele, o zip precisa ter exatamente
 * um `.so`). O `.so` escolhido precisa ser um ELF aarch64 (rejeita zip de
 * outro ABI/arquitetura). Limites: 64 entradas, 64 MiB por `.so`.
 */
data class InstalledDriver(
    /** Caminho absoluto do `.so` extraído (passado ao núcleo). */
    val soPath: String,
    /** Nome de exibição (`meta.json` → `name`, ou o nome do arquivo zip). */
    val displayName: String,
)

object TurnipDriver {

    private const val DIR_NAME = "turnip-driver"
    private const val MAX_ENTRIES = 64
    private const val MAX_SO_BYTES = 64L * 1024 * 1024
    private const val MAX_META_BYTES = 64 * 1024

    /** Pasta onde o `.so` extraído vive. */
    fun driverDir(context: Context): File = File(context.filesDir, DIR_NAME)

    /**
     * Valida o zip em [zipUri] e extrai o `.so` do driver para o
     * armazenamento interno. Substitui qualquer driver instalado antes.
     * Falha com uma mensagem em pt-BR (para a UI) em vez de lançar.
     */
    fun install(context: Context, zipUri: Uri): Result<InstalledDriver> = runCatching {
        val zipName = zipUri.lastPathSegment?.substringAfterLast('/') ?: "driver.zip"
        val input = context.contentResolver.openInputStream(zipUri)
            ?: error("não consegui abrir o arquivo")
        var metaJson: JSONObject? = null
        val soFiles = mutableListOf<SoCandidate>()
        try {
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
                        if (name.contains("..") || name.startsWith("/")) {
                            error("zip com caminho inválido: $name")
                        }
                        val base = name.substringAfterLast('/')
                        when {
                            base == "meta.json" -> {
                                val bytes = zip.readBytes(MAX_META_BYTES)
                                metaJson = runCatching { JSONObject(String(bytes, Charsets.UTF_8)) }
                                    .getOrNull()
                            }
                            base.endsWith(".so", ignoreCase = true) -> {
                                val tmp = File.createTempFile("turnip-", ".so", context.cacheDir)
                                try {
                                    val size = zip.copyToCapped(tmp, MAX_SO_BYTES)
                                    soFiles += SoCandidate(base, tmp, size)
                                } catch (e: Throwable) {
                                    tmp.delete()
                                    throw e
                                }
                            }
                            else -> {
                                // Ignora o resto (README, etc.).
                            }
                        }
                        zip.closeEntry()
                    }
                }
            }
            val libraryName = metaJson?.optString("libraryName")?.takeIf { it.isNotBlank() }
            val chosen = when {
                libraryName != null -> soFiles.firstOrNull {
                    it.name.equals(libraryName, ignoreCase = true)
                } ?: error("meta.json pede $libraryName, que não está no zip")
                soFiles.size == 1 -> soFiles.single()
                soFiles.isEmpty() -> error("o zip não contém nenhum driver (.so)")
                else -> error("o zip tem ${soFiles.size} arquivos .so e nenhum meta.json")
            }
            checkElfAarch64(chosen.file)
            val displayName = metaJson?.optString("name")?.takeIf { it.isNotBlank() }
                ?: zipName.removeSuffix(".zip")
            val dir = driverDir(context)
            dir.deleteRecursively()
            dir.mkdirs()
            val dest = File(dir, chosen.name)
            if (!chosen.file.renameTo(dest)) {
                chosen.file.copyTo(dest, overwrite = true)
                chosen.file.delete()
            }
            LogStore.log("driver", "Turnip instalado: $displayName (${dest.absolutePath})")
            InstalledDriver(soPath = dest.absolutePath, displayName = displayName)
        } finally {
            // Temporários: os não escolhidos, ou todos se algo falhou antes
            // da escolha. O escolhido já foi movido (o caminho temporário
            // não existe mais), então o delete é um no-op para ele.
            soFiles.forEach { it.file.delete() }
        }
    }

    /** Remove o driver extraído (volta ao driver do sistema). */
    fun clear(context: Context) {
        driverDir(context).deleteRecursively()
    }

    private data class SoCandidate(val name: String, val file: File, val size: Long)

    /** Copia o stream para [dest] com teto de [cap] bytes; falha se passar. */
    private fun ZipInputStream.copyToCapped(dest: File, cap: Long): Long {
        var total = 0L
        val buf = ByteArray(32 * 1024)
        FileOutputStream(dest).use { out ->
            while (true) {
                val read = read(buf)
                if (read < 0) break
                total += read
                if (total > cap) error("driver .so maior que ${cap / 1024 / 1024} MiB")
                out.write(buf, 0, read)
            }
        }
        return total
    }

    /** Lê no máximo [cap] bytes do stream atual. */
    private fun ZipInputStream.readBytes(cap: Int): ByteArray {
        val out = java.io.ByteArrayOutputStream()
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
