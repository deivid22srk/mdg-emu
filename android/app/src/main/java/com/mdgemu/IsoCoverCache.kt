package com.mdgemu

import android.content.Context
import android.net.Uri
import java.io.File
import java.security.MessageDigest

/**
 * Cache persistido das capas lidas de dentro dos `.iso` (metadados
 * MDG-EMU.JSON/COVER.JPG).
 *
 * A capa vem do ISO (não da pasta): o `GameScanner` lê os bytes da capa do
 * ISO uma vez e guarda o JPEG aqui, sob `cacheDir/iso_covers/`, com a chave
 * da identidade do arquivo (URI da pasta + caminho relativo + tamanho +
 * data de modificação) — um ISO inalterado nunca é relido, nem no próximo
 * scan, nem depois de reiniciar o app. Se o usuário apagar os dados do
 * app, o cache some, mas a capa volta no próximo scan (ela está dentro
 * do ISO — é esse o ponto dos metadados embutidos).
 *
 * Tudo é best-effort: qualquer falha de leitura/escrita só desabilita a
 * capa daquele ISO (o scan continua com a capa da pasta ou as iniciais).
 */
class IsoCoverCache(context: Context) {

    private val dir = File(context.cacheDir, "iso_covers").apply { mkdirs() }

    /** Chave estável da identidade do `.iso` (hex SHA-256). */
    fun keyFor(treeUri: Uri, relativePath: String, size: Long, lastModified: Long): String {
        val identity = "$treeUri|$relativePath|$size|$lastModified"
        val digest = MessageDigest.getInstance("SHA-256")
            .digest(identity.toByteArray(Charsets.UTF_8))
        return digest.joinToString("") {
            (it.toInt() and 0xFF).toString(16).padStart(2, '0')
        }
    }

    /** Devolve a URI da capa cacheada, ou `null` se nunca foi guardada. */
    fun lookup(key: String): Uri? {
        return try {
            File(dir, "$key.jpg").takeIf { it.exists() }?.let { Uri.fromFile(it) }
        } catch (_: Exception) {
            null
        }
    }

    /** Guarda os bytes JPEG da capa; devolve a URI guardada, ou `null`. */
    fun store(key: String, coverJpeg: ByteArray): Uri? {
        return try {
            val target = File(dir, "$key.jpg")
            writeAtomically(target, coverJpeg)
            prune()
            Uri.fromFile(target)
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

    /** Limita o cache a 64 capas (as mais recentes). */
    private fun prune() {
        val jpgs = dir.listFiles { file -> file.name.endsWith(".jpg") }
            ?.sortedByDescending { it.lastModified() }
            ?: return
        if (jpgs.size <= MAX_COVERS) return
        for (stale in jpgs.drop(MAX_COVERS)) {
            stale.delete()
        }
    }

    companion object {
        private const val MAX_COVERS = 64
    }
}
