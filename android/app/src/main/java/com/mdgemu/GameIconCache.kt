package com.mdgemu

import android.content.Context
import android.graphics.Bitmap
import android.net.Uri
import java.io.ByteArrayOutputStream
import java.io.File
import java.security.MessageDigest

/**
 * Cache persistido dos metadados extraídos do PE de cada jogo (nome + ícone).
 *
 * O `.exe` é lido e parseado uma única vez por jogo: a chave é a identidade
 * do arquivo (URI da pasta + caminho relativo + tamanho + data de modificação),
 * então um jogo inalterado nunca é relido — nem no próximo scan, nem depois
 * de reiniciar o app. O nome resolvido e o ícone (PNG) ficam em arquivos
 * pequenos sob `cacheDir/pe_icons/`; a lista em memória (StateFlow) já carrega
 * o resultado, então a UI nunca re-parseia nada.
 *
 * Versão do cache ([CACHE_VERSION]): quando a regra de extração muda (ex.:
 * passar a escolher o MAIOR ícone em vez do de maior profundidade de cor),
 * a versão sobe e o diretório é limpo uma vez — os ícones são re-extraídos
 * no próximo scan com a regra nova, em vez de ficarem presos ao ícone
 * antigo e pequeno.
 *
 * Tudo é best-effort: qualquer falha de leitura/escrita só desabilita o cache
 * daquele jogo (o scan continua com o nome do arquivo e as iniciais).
 */
class GameIconCache(context: Context) {

    private val dir = File(context.cacheDir, "pe_icons").apply { mkdirs() }

    init {
        // Versão do cache: mudou a regra de extração, limpa tudo uma vez.
        runCatching {
            val marker = File(dir, VERSION_FILE)
            val current = marker.takeIf { it.exists() }
                ?.readText(Charsets.UTF_8)?.trim()
            if (current != CACHE_VERSION.toString()) {
                dir.listFiles()?.forEach { it.delete() }
                marker.writeText(CACHE_VERSION.toString(), Charsets.UTF_8)
            }
        }
    }

    data class CachedArt(val displayName: String?, val iconUri: Uri?)

    /** Chave estável da identidade do `.exe` (hex SHA-256). */
    fun keyFor(treeUri: Uri, relativeExe: String, size: Long, lastModified: Long): String {
        val identity = "$treeUri|$relativeExe|$size|$lastModified"
        val digest = MessageDigest.getInstance("SHA-256")
            .digest(identity.toByteArray(Charsets.UTF_8))
        return digest.joinToString("") {
            (it.toInt() and 0xFF).toString(16).padStart(2, '0')
        }
    }

    /** Devolve o que já está cacheado, ou `null` se nunca foi extraído. */
    fun lookup(key: String): CachedArt? {
        return try {
            val pngFile = File(dir, "$key.png")
            val nameFile = File(dir, "$key.name")
            if (!pngFile.exists() && !nameFile.exists()) return null
            val name = nameFile.takeIf { it.exists() }
                ?.readText(Charsets.UTF_8)?.trim()?.takeIf { it.isNotEmpty() }
            val iconUri = pngFile.takeIf { it.exists() }?.let { Uri.fromFile(it) }
            CachedArt(name, iconUri)
        } catch (_: Exception) {
            null
        }
    }

    /**
     * Guarda o nome resolvido e o PNG do ícone. Devolve a URI do ícone
     * guardado, ou `null` se não houver ícone.
     */
    fun store(key: String, displayName: String?, iconPng: ByteArray?): Uri? {
        var iconUri: Uri? = null
        try {
            if (displayName != null) {
                writeAtomically(File(dir, "$key.name"), displayName.toByteArray(Charsets.UTF_8))
            }
            if (iconPng != null) {
                val pngFile = File(dir, "$key.png")
                writeAtomically(pngFile, iconPng)
                iconUri = Uri.fromFile(pngFile)
            }
            prune()
        } catch (_: Exception) {
            // Cache é opcional: falhar aqui não pode quebrar o scan.
        }
        return iconUri
    }

    /** Converte o ícone extraído para bytes PNG (para guardar e exibir). */
    fun iconPngBytes(icon: PeMetadata.PeIconImage): ByteArray? {
        return try {
            when (icon) {
                is PeMetadata.PeIconImage.Png -> icon.bytes
                is PeMetadata.PeIconImage.Argb -> {
                    val bitmap = Bitmap.createBitmap(
                        icon.argb, icon.width, icon.height, Bitmap.Config.ARGB_8888,
                    )
                    try {
                        val out = ByteArrayOutputStream()
                        if (!bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)) {
                            return null
                        }
                        out.toByteArray()
                    } finally {
                        bitmap.recycle()
                    }
                }
            }
        } catch (_: Exception) {
            null
        }
    }

    private fun writeAtomically(target: File, bytes: ByteArray) {
        val tmp = File(dir, "${target.name}.tmp")
        try {
            tmp.writeBytes(bytes)
            if (!tmp.renameTo(target)) {
                tmp.delete()
                target.writeBytes(bytes)
            }
        } finally {
            tmp.delete()
        }
    }

    /** Limita o cache a 64 ícones (os mais recentes); o resto é re-extraído. */
    private fun prune() {
        val pngs = dir.listFiles { file -> file.name.endsWith(".png") }
            ?.sortedByDescending { it.lastModified() }
            ?: return
        if (pngs.size <= MAX_ICONS) return
        for (stale in pngs.drop(MAX_ICONS)) {
            stale.delete()
            File(dir, stale.nameWithoutExtension + ".name").delete()
        }
    }

    companion object {
        private const val MAX_ICONS = 64

        /**
         * Versão da regra de extração do ícone. Subir quando a escolha do
         * ícone mudar (v1 = maior profundidade de cor; v2 = maior área) —
         * o cache é limpo uma vez e os ícones são re-extraídos.
         */
        private const val CACHE_VERSION = 2
        private const val VERSION_FILE = "version.txt"
    }
}
