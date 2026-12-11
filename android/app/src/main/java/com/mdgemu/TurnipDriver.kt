package com.mdgemu

import android.content.Context
import android.net.Uri
import android.os.Build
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
 *
 * Campos extras do `meta.json` (formato AdrenoTools/ADPKG) respeitados
 * quando presentes: `schemaVersion` (só `1` é aceito), `minApi` (Android
 * API mínima do driver; maior que o do aparelho = instalação rejeitada),
 * `library_name` (grafia alternativa de `libraryName` em pacotes antigos).
 * Todos os `.so` do pacote são extraídos (pacotes Qualcomm trazem libs de
 * suporte ao lado do driver principal) e marcados SOMENTE-LEITURA: desde o
 * Android 14 o linker rejeita `dlopen` de `.so` gravável em apps com
 * targetSdk ≥ 34 (este app mira 36) — sem isso o núcleo falhava o `dlopen`
 * e o jogo seguia no driver do sistema.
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
            // Campos extras do ADPKG: schemaVersion/minApi só valem quando
            // presentes (pacotes antigos omitem ambos).
            metaJson?.let { meta ->
                if (meta.has("schemaVersion") && meta.optInt("schemaVersion", 0) != 1) {
                    error("meta.json com schemaVersion ${meta.optInt("schemaVersion")} não suportado (esperado 1)")
                }
                val minApi = listOf("minApi", "min_android", "minAndroid")
                    .firstNotNullOfOrNull { key ->
                        meta.optInt(key, 0).takeIf { it > 0 }
                    } ?: 0
                if (minApi > Build.VERSION.SDK_INT) {
                    error("o driver exige Android API $minApi (este aparelho: API ${Build.VERSION.SDK_INT})")
                }
            }
            val libraryName = metaJson?.let { meta ->
                listOf("libraryName", "library_name", "library")
                    .firstNotNullOfOrNull { meta.optString(it).takeIf { s -> s.isNotBlank() } }
            }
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
            // Extrai TODOS os `.so` do pacote (o principal e as libs de
            // suporte de pacotes Qualcomm), todos somente-leitura (ver o
            // KDoc da classe: dlopen de arquivo gravável é rejeitado).
            var dest: File? = null
            for (candidate in soFiles) {
                val target = File(dir, candidate.name)
                if (!candidate.file.renameTo(target)) {
                    candidate.file.copyTo(target, overwrite = true)
                    candidate.file.delete()
                }
                target.setReadOnly()
                if (candidate === chosen) dest = target
            }
            val chosenDest = dest ?: error("falha ao mover o .so do driver")
            LogStore.log(
                "driver",
                "driver instalado: $displayName (${chosenDest.absolutePath}, " +
                    "${soFiles.size} .so(s) no pacote)",
            )
            InstalledDriver(soPath = chosenDest.absolutePath, displayName = displayName)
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
