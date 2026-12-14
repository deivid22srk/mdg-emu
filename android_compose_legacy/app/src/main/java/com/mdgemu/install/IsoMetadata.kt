package com.mdgemu.install

/**
 * Metadados do jogo embutidos DENTRO do arquivo `.iso` — nome e capa.
 *
 * Formato (v1, documentado para o leitor Rust `emu-vfs` também ler):
 * - `MDG-EMU.JSON` na raiz do ISO (UTF-8, JSON):
 *   `{"version":1,"name":"Antz Extreme Racing","cover":"COVER.JPG"}`
 *   - `name`: nome de exibição do jogo (obrigatório).
 *   - `cover`: nome do arquivo da capa na raiz do ISO (opcional; se
 *     ausente ou o arquivo não existir, o jogo fica sem capa).
 *   - `version`: 1 (para o formato evoluir sem quebrar ISOs antigos).
 * - `COVER.JPG` na raiz do ISO (JPEG, lado maior ≤ 512 px, qualidade ~85).
 *
 * Por que dentro do ISO e não no banco do app: o usuário pediu que, mesmo
 * apagando os dados do app, ao carregar o ISO o nome e a capa já apareçam.
 * O ISO é o arquivo do jogo — os metadados viajam com ele.
 *
 * Nomes no ISO9660: no Joliet o JSON é `MDG-EMU.JSON`; no PVD (8.3) a
 * extensão é truncada para 3 letras e o '-' vira '_' (`MDG_EMU.JSO`) —
 * o leitor procura o Joliet e as duas variantes do PVD ([JSON_NAME],
 * [JSON_NAME_PVD], [JSON_NAME_PVD_ALT]). A capa `COVER.JPG` cabe no 8.3,
 * então é igual nos dois. O JSON é lido de preferência pelo Joliet.
 *
 * Sem os metadados, o app usa o nome do arquivo (fallback, como hoje).
 *
 * O JSON é mínimo e parseado à mão (sem dependência): só os campos acima,
 * com strings JSON escapadas (`\"`, `\\`, `\n`, `\uXXXX`). Campos
 * desconhecidos são ignorados.
 */
object IsoMetadata {

    /** Nome do JSON no Joliet (e o canônico). */
    const val JSON_NAME = "MDG-EMU.JSON"

    /**
     * Nome do JSON no PVD 8.3: extensão truncada para 3 letras e o '-'
     * vira '_' (o ISO9660 nível 1 só aceita A-Z, 0-9 e '_').
     */
    const val JSON_NAME_PVD = "MDG_EMU.JSO"

    /** Variante PVD com '-' (aceita por alguns gravadores relaxados). */
    const val JSON_NAME_PVD_ALT = "MDG-EMU.JSO"

    /** Nome padrão da capa (cabe no 8.3). */
    const val DEFAULT_COVER_NAME = "COVER.JPG"

    /** Versão do formato (para evoluir sem quebrar ISOs antigos). */
    const val FORMAT_VERSION = 1

    /** Número JSON (inteiro ou decimal, para o campo "version"). */
    private val NUMBER_REGEX = Regex("-?\\d+(\\.\\d+)?([eE][+-]?\\d+)?")

    data class GameMetadata(
        val name: String,
        /** Arquivo da capa dentro do ISO (ex.: "COVER.JPG"), ou null. */
        val cover: String?,
        val version: Int = FORMAT_VERSION,
    )

    /** Resultado da leitura: metadados + bytes da capa (se houver). */
    data class ReadResult(
        val metadata: GameMetadata,
        /** Bytes do JPEG da capa (já como está no ISO), ou null. */
        val coverBytes: ByteArray?,
    )

    /**
     * Gera o conteúdo do `MDG-EMU.JSON` para [name] e [coverName].
     * [coverName] é o nome do arquivo da capa no ISO (ou null, sem capa).
     */
    fun buildJson(name: String, coverName: String?): ByteArray {
        val sb = StringBuilder()
        sb.append("{\"version\":").append(FORMAT_VERSION)
        sb.append(",\"name\":").append(jsonString(name))
        if (coverName != null) {
            sb.append(",\"cover\":").append(jsonString(coverName))
        }
        sb.append("}")
        return sb.toString().toByteArray(Charsets.UTF_8)
    }

    /** Escapa uma string para JSON (com aspas). */
    fun jsonString(s: String): String {
        val sb = StringBuilder()
        sb.append('"')
        for (c in s) {
            when (c) {
                '"' -> sb.append("\\\"")
                '\\' -> sb.append("\\\\")
                '\n' -> sb.append("\\n")
                '\r' -> sb.append("\\r")
                '\t' -> sb.append("\\t")
                '\b' -> sb.append("\\b")
                '' -> sb.append("\\f")
                else -> {
                    if (c.code < 0x20) {
                        sb.append(String.format("\\u%04x", c.code))
                    } else {
                        sb.append(c)
                    }
                }
            }
        }
        sb.append('"')
        return sb.toString()
    }

    /**
     * Faz o parse do `MDG-EMU.JSON`. Devolve null se inválido (sem "name").
     * Campos desconhecidos são ignorados; "cover" ausente = sem capa.
     */
    fun parseJson(bytes: ByteArray): GameMetadata? {
        val text = String(bytes, Charsets.UTF_8)
        val name = jsonField(text, "name") ?: return null
        val cover = jsonField(text, "cover")
        val version = jsonField(text, "version")?.toIntOrNull() ?: FORMAT_VERSION
        return GameMetadata(name = name, cover = cover, version = version)
    }

    /** Extrai um campo string (ou número) de um JSON plano. */
    private fun jsonField(text: String, field: String): String? {
        val key = "\"$field\""
        var i = text.indexOf(key)
        while (i >= 0) {
            var j = i + key.length
            while (j < text.length && text[j].isWhitespace()) j++
            if (j < text.length && text[j] == ':') {
                j++
                while (j < text.length && text[j].isWhitespace()) j++
                if (j >= text.length) return null
                return if (text[j] == '"') {
                    readJsonString(text, j)
                } else {
                    // Número (version): lê até ',' ou '}'. Um token vazio
                    // ou não-numérico (ex.: {"name":}) é JSON inválido.
                    val end = text.indexOfFirst(j) { it == ',' || it == '}' }
                    val token = text.substring(j, if (end < 0) text.length else end).trim()
                    if (token.isEmpty() || !NUMBER_REGEX.matches(token)) return null
                    token
                }
            }
            i = text.indexOf(key, i + 1)
        }
        return null
    }

    /** Lê uma string JSON a partir da aspa em [start]; devolve o conteúdo. */
    private fun readJsonString(text: String, start: Int): String? {
        val sb = StringBuilder()
        var i = start + 1
        while (i < text.length) {
            val c = text[i]
            when {
                c == '"' -> return sb.toString()
                c == '\\' && i + 1 < text.length -> {
                    when (val e = text[i + 1]) {
                        '"' -> sb.append('"')
                        '\\' -> sb.append('\\')
                        '/' -> sb.append('/')
                        'n' -> sb.append('\n')
                        'r' -> sb.append('\r')
                        't' -> sb.append('\t')
                        'b' -> sb.append('\b')
                        'f' -> sb.append('')
                        'u' -> {
                            if (i + 5 < text.length) {
                                val hex = text.substring(i + 2, i + 6)
                                hex.toIntOrNull(16)?.let { sb.append(it.toChar()) }
                                i += 4
                            }
                        }
                        else -> sb.append(e)
                    }
                    i += 2
                }
                else -> {
                    sb.append(c)
                    i++
                }
            }
        }
        return null
    }

    /**
     * Lê os metadados de um ISO aberto ([reader]). Procura o JSON no
     * Joliet (`MDG-EMU.JSON`) e no PVD (`MDG_EMU.JSO`, `MDG-EMU.JSO`); se
     * achar, lê a capa indicada (se existir no ISO). Devolve null se não
     * houver metadados (o chamador usa o nome do arquivo).
     */
    fun read(reader: Iso9660Reader): ReadResult? {
        val jsonFile = reader.findFile(JSON_NAME, joliet = true)
            ?: reader.findFile(JSON_NAME_PVD, joliet = false)
            ?: reader.findFile(JSON_NAME_PVD_ALT, joliet = false)
            ?: return null
        // O JSON é pequeno (algumas centenas de bytes no máximo).
        if (jsonFile.size > 64 * 1024) return null
        val metadata = parseJson(reader.readBytes(jsonFile)) ?: return null
        val coverBytes = metadata.cover?.let { coverName ->
            val coverFile = reader.findFile(coverName, joliet = true)
                ?: reader.findFile(coverName, joliet = false)
            // Capa: no máximo 2 MB (um JPEG 512px tem ~50-150 KB).
            if (coverFile != null && coverFile.size in 1..(2 * 1024 * 1024)) {
                runCatching { reader.readBytes(coverFile) }.getOrNull()
            } else {
                null
            }
        }
        return ReadResult(metadata, coverBytes)
    }

    /** Extensão de String.indexOfFirst com início (Kotlin não tem). */
    private fun String.indexOfFirst(from: Int, pred: (Char) -> Boolean): Int {
        for (i in from until length) if (pred(this[i])) return i
        return -1
    }
}
