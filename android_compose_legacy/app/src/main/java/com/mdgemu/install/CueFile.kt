package com.mdgemu.install

/**
 * Arquivo `.cue` (descritor de imagem de CD): lista as trilhas, o arquivo
 * `.bin` de cada uma e o modo.
 *
 * Exemplo (Antz):
 * ```
 * FILE "cfn-ANTZ.BIN" BINARY
 *   TRACK 01 MODE2/2352
 *     INDEX 01 00:00:00
 * ```
 *
 * Só a trilha de dados interessa para instalar o jogo (as trilhas de áudio
 * CD-DA não têm filesystem). O modo diz como ler os setores do `.bin`
 * (ver [CdImage]).
 */
data class CueTrack(
    /** Número da trilha (1, 2, ...). */
    val number: Int,
    /** Modo da trilha: "MODE1/2352", "MODE2/2352", "MODE1/2048", "AUDIO", ... */
    val mode: String,
    /** Arquivo `.bin` da trilha (nome como está no .cue). */
    val file: String,
    /** Início da trilha em frames (1 frame = 1 setor = 1/75 s). */
    val startFrames: Long,
)

data class CueSheet(val tracks: List<CueTrack>) {
    /** Primeira trilha de dados (MODE1/MODE2), ou `null` se não houver. */
    val dataTrack: CueTrack?
        get() = tracks.firstOrNull { it.mode.startsWith("MODE") }
}

object CueFile {

    /**
     * Faz o parse do texto de um `.cue`. Falha se não houver nenhuma trilha.
     * Linhas que não são FILE/TRACK/INDEX são ignoradas (REM, CATALOG, ...).
     */
    fun parse(text: String): CueSheet {
        val tracks = ArrayList<CueTrack>()
        var currentFile = ""
        var currentNumber = 0
        var currentMode = ""
        var currentStart = 0L
        var haveTrack = false

        fun flush() {
            if (haveTrack) {
                tracks.add(CueTrack(currentNumber, currentMode, currentFile, currentStart))
                haveTrack = false
            }
        }

        for (raw in text.lineSequence()) {
            val line = raw.trim()
            if (line.isEmpty()) continue
            val upper = line.uppercase()
            when {
                upper.startsWith("FILE ") -> {
                    flush()
                    // FILE "nome" BINARY — o nome pode ter espaços, está entre aspas.
                    val firstQuote = line.indexOf('"')
                    val lastQuote = line.lastIndexOf('"')
                    currentFile = if (firstQuote >= 0 && lastQuote > firstQuote) {
                        line.substring(firstQuote + 1, lastQuote)
                    } else {
                        line.substringAfter("FILE ").substringBefore(' ').trim()
                    }
                }
                upper.startsWith("TRACK ") -> {
                    flush()
                    val parts = line.split(Regex("\\s+"))
                    currentNumber = parts.getOrNull(1)?.toIntOrNull() ?: 0
                    currentMode = parts.getOrNull(2)?.uppercase() ?: ""
                    currentStart = 0L
                    haveTrack = true
                }
                upper.startsWith("INDEX ") -> {
                    // INDEX 01 mm:ss:ff — só o INDEX 01 marca o início da trilha.
                    val parts = line.split(Regex("\\s+"))
                    if (parts.getOrNull(1) == "01") {
                        currentStart = parts.getOrNull(2)?.let { parseMsf(it) } ?: 0L
                    }
                }
                else -> {
                    // REM, CATALOG, ISRC, FLAGS, PREGAP, etc. — ignorados.
                }
            }
        }
        flush()
        if (tracks.isEmpty()) error("o .cue não tem nenhuma trilha")
        return CueSheet(tracks)
    }

    /** "mm:ss:ff" -> frames (75 frames por segundo). */
    fun parseMsf(msf: String): Long {
        val parts = msf.split(':')
        if (parts.size != 3) return 0L
        val m = parts[0].toLongOrNull() ?: 0L
        val s = parts[1].toLongOrNull() ?: 0L
        val f = parts[2].toLongOrNull() ?: 0L
        return ((m * 60) + s) * 75 + f
    }
}
