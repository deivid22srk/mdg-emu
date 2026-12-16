package com.mdgemu.data

import java.net.HttpURLConnection
import java.net.URL
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

/** Uma versão publicada no GitHub mais nova que a instalada. */
data class UpdateInfo(
    /** Versão sem o `v` da tag, ex.: "0.0.2". */
    val version: String,
    /** Notas da release (corpo em Markdown, como publicado). */
    val notes: String,
    /** URL direta do APK da release (ou da página da release, sem asset). */
    val downloadUrl: String,
)

/**
 * Verificação de atualização contra as releases do GitHub.
 *
 * Só releases com tag `vX.Y.Z` contam como versão — a release rolante
 * `apk-latest` (build mais recente do master) fica fora de propósito:
 * o app só avisa quando uma versão de verdade é publicada. A maior
 * versão entre as releases é comparada com a instalada; qualquer falha
 * de rede ou de formato devolve `null` (sem atualização / sem aviso),
 * nunca um erro para o usuário na verificação automática.
 */
object UpdateChecker {

    private const val RELEASES_URL =
        "https://api.github.com/repos/deivid22srk/mdg-emu/releases?per_page=20"
    private const val APK_ASSET = "app-release.apk"
    private val TAG_PATTERN = Regex("""^v(\d+)\.(\d+)\.(\d+)$""")

    /** "0.0.2" / "v0.0.2" → [0, 0, 2]; formato inválido → null. */
    fun parseVersion(raw: String): List<Int>? {
        val match = TAG_PATTERN.matchEntire(raw.trim())
            ?: Regex("""^(\d+)\.(\d+)\.(\d+)$""").matchEntire(raw.trim())
            ?: return null
        return match.groupValues.drop(1).map { it.toInt() }
    }

    /** Negativo se a < b, zero se iguais, positivo se a > b. */
    fun compareVersions(a: List<Int>, b: List<Int>): Int {
        for (i in 0 until maxOf(a.size, b.size)) {
            val diff = a.getOrElse(i) { 0 } - b.getOrElse(i) { 0 }
            if (diff != 0) return diff
        }
        return 0
    }

    /**
     * Da lista de releases (JSON da API do GitHub), a atualização
     * disponível para [currentVersion], ou null se já está na mais nova.
     * Rascunhos e tags fora do formato `vX.Y.Z` são ignorados.
     */
    fun pickUpdate(releasesJson: String, currentVersion: String): UpdateInfo? {
        val current = parseVersion(currentVersion) ?: return null
        val releases = runCatching { JSONArray(releasesJson) }.getOrNull() ?: return null
        var best: Pair<List<Int>, JSONObject>? = null
        for (i in 0 until releases.length()) {
            val release = releases.optJSONObject(i) ?: continue
            if (release.optBoolean("draft")) continue
            val version = parseVersion(release.optString("tag_name")) ?: continue
            if (best == null || compareVersions(version, best.first) > 0) {
                best = version to release
            }
        }
        val (latest, release) = best ?: return null
        if (compareVersions(latest, current) <= 0) return null
        return UpdateInfo(
            version = latest.joinToString("."),
            notes = release.optString("body").trim(),
            downloadUrl = apkUrl(release) ?: release.optString("html_url"),
        )
    }

    private fun apkUrl(release: JSONObject): String? {
        val assets = release.optJSONArray("assets") ?: return null
        for (i in 0 until assets.length()) {
            val asset = assets.optJSONObject(i) ?: continue
            if (asset.optString("name") == APK_ASSET) {
                return asset.optString("browser_download_url").ifBlank { null }
            }
        }
        return null
    }

    /**
     * Busca as releases e devolve a atualização, se houver. `null` tanto
     * para "já está na mais nova" quanto para qualquer falha — quem chama
     * na verificação manual distingue pelo retorno de [fetchReleasesJson].
     */
    suspend fun check(currentVersion: String): UpdateInfo? {
        val json = fetchReleasesJson() ?: return null
        return pickUpdate(json, currentVersion)
    }

    /** JSON cru das releases, ou null em qualquer falha de rede/HTTP. */
    suspend fun fetchReleasesJson(): String? = withContext(Dispatchers.IO) {
        runCatching {
            val connection = URL(RELEASES_URL).openConnection() as HttpURLConnection
            try {
                connection.connectTimeout = 5_000
                connection.readTimeout = 5_000
                connection.setRequestProperty("Accept", "application/vnd.github+json")
                // A API do GitHub exige User-Agent.
                connection.setRequestProperty("User-Agent", "mdg-emu")
                if (connection.responseCode != HttpURLConnection.HTTP_OK) {
                    return@runCatching null
                }
                connection.inputStream.bufferedReader().use { it.readText() }
            } finally {
                connection.disconnect()
            }
        }.getOrNull()
    }
}
