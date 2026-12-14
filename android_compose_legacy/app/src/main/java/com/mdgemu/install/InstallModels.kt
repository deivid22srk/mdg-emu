package com.mdgemu.install

import android.net.Uri
import java.io.File

/**
 * Um arquivo de jogo que precisa ser instalado (extraído) antes de jogar.
 *
 * @param name         nome amigável (do nome do arquivo, sem extensão).
 * @param relativePath caminho relativo à raiz da pasta da biblioteca
 *                     (ex.: "Antz_Extreme_Racing_Win_ROM_EN.zip").
 * @param kind         o que é preciso extrair.
 * @param sizeBytes    tamanho do arquivo de origem (para mostrar na UI).
 */
data class InstallableGame(
    val name: String,
    val relativePath: String,
    val kind: InstallKind,
    val sizeBytes: Long,
) {
    /** Chave estável (o caminho relativo). */
    val key: String get() = relativePath
}

enum class InstallKind {
    /** `.zip` — pode conter o jogo direto, ou um BIN/CUE / ISO dentro. */
    ZIP,

    /** `.bin` + `.cue` correspondente (imagem de CD). */
    BIN_CUE,

    /** `.iso` solto (imagem de CD). */
    ISO,
}

/** Fase da instalação (para a barra de progresso). */
enum class InstallPhase {
    /** Extraindo o `.zip` (quando a origem é um ZIP). */
    ZIP,

    /** Extraindo os arquivos da imagem de CD (ISO9660). */
    CD,

    /** Extraindo os arquivos do jogo do CAB InstallShield. */
    CAB,

    /** Limpando os intermediários e finalizando. */
    FINISHING,
}

/** Progresso da instalação (um único 0..[totalBytes] através das fases). */
data class InstallProgress(
    val phase: InstallPhase,
    /** Bytes já escritos (todas as fases somadas). */
    val writtenBytes: Long,
    /** Bytes totais a escrever (todas as fases somadas). */
    val totalBytes: Long,
    /** Arquivo sendo extraído no momento (caminho relativo), ou null. */
    val currentFile: String? = null,
    /** Arquivos já extraídos (todas as fases somadas). */
    val filesDone: Int = 0,
    /** Arquivos totais a extrair (todas as fases somadas). */
    val filesTotal: Int = 0,
) {
    /** 0..1 (1 quando [totalBytes] é 0, para não dividir por zero). */
    val fraction: Float
        get() = if (totalBytes <= 0) 1f else (writtenBytes.toFloat() / totalBytes).coerceIn(0f, 1f)
}

/** Estimativa calculada antes de instalar (para o diálogo de confirmação). */
data class InstallEstimate(
    /** Tamanho final do jogo instalado. */
    val gameBytes: Long,
    /** Pico de espaço novo necessário (intermediários + jogo). */
    val needsBytes: Long,
    /** Espaço livre no destino no momento do cálculo. */
    val freeBytes: Long,
    /** Nome da pasta de destino (`<pasta-da-biblioteca>/<dirName>/`). */
    val dirName: String,
    /** Bytes por fase (para a barra de progresso única). */
    val phaseBytes: Map<InstallPhase, Long> = emptyMap(),
    /** Arquivos totais a extrair (todas as fases somadas). */
    val filesTotal: Int = 0,
) {
    /** Total de bytes a escrever (soma das fases). */
    val totalBytes: Long get() = phaseBytes.values.sum()
}

/** Estado da instalação observado pela UI. */
sealed interface InstallState {
    data object Idle : InstallState

    /** Calculando a estimativa (o usuário tocou em "Instalar"). */
    data class Estimating(val item: InstallableGame) : InstallState

    /** Diálogo de confirmação (com a estimativa e a opção de manter a origem). */
    data class Confirming(
        val item: InstallableGame,
        val estimate: InstallEstimate,
        val keepSource: Boolean = true,
    ) : InstallState

    /** Instalação em andamento. */
    data class Running(val item: InstallableGame, val progress: InstallProgress) : InstallState

    /** Instalação concluída (o jogo já aparece na biblioteca). */
    data class Done(val item: InstallableGame, val gameDirName: String) : InstallState

    /** Instalação falhou (ou foi cancelada) — a mensagem é para mostrar. */
    data class Failed(val item: InstallableGame?, val message: String) : InstallState
}

/** Estado da conversão CUE/BIN → ISO observado pela UI. */
sealed interface ConvertState {
    data object Idle : ConvertState

    /**
     * Editando nome/capa antes de converter. A origem já foi resolvida
     * (os arquivos existem); a conversão ainda não começou.
     */
    data class Editing(
        val item: InstallableGame,
        /** Arquivo de origem (`.bin` ou `.iso` solto). */
        val sourceFile: File,
        /** Arquivo `.cue` (null quando a origem é um `.iso`). */
        val cueFile: File?,
        /** Nome detectado da origem (referência, não editável). */
        val detectedName: String,
        /** Nome do jogo (editável; vai para o MDG-EMU.JSON). */
        val gameName: String,
        /** URI da capa escolhida (galeria), ou null. */
        val coverUri: Uri?,
        /** Arquivo `.iso` de saída (pasta da origem, nome único). */
        val outputIso: File,
        /** Erro ao preparar (ex.: capa inválida), ou null. */
        val error: String?,
    ) : ConvertState

    /** Conversão em andamento. */
    data class Running(val item: InstallableGame, val progress: IsoConverter.ConvertProgress) : ConvertState

    /** Conversão concluída (o jogo já aparece na biblioteca). */
    data class Done(val item: InstallableGame, val outputIso: File) : ConvertState

    /** Conversão falhou — a mensagem é para mostrar. */
    data class Failed(val item: InstallableGame?, val message: String) : ConvertState
}

/**
 * Detecta os arquivos instaláveis entre os arquivos varridos da biblioteca.
 * Função pura (sem Android), para ser testável.
 *
 * Regras:
 * - `.zip` → [InstallKind.ZIP] (qualquer zip; se não for um jogo, a
 *   estimativa/instalação falha com mensagem clara).
 * - `.iso` → [InstallKind.ISO].
 * - `.bin` com um `.cue` de mesmo nome base na mesma pasta →
 *   [InstallKind.BIN_CUE] (um único item, pelo `.bin`).
 * - `.bin` sem `.cue` e `.cue` sem `.bin` são ignorados (não dá para ler a
 *   imagem sem o par).
 */
object InstallableDetector {

    /** Um arquivo candidato visto durante a varredura. */
    data class ScannedFile(
        val name: String,
        val relativePath: String,
        val sizeBytes: Long,
    )

    fun detect(files: List<ScannedFile>): List<InstallableGame> {
        val out = ArrayList<InstallableGame>()
        // .cue por (pasta, nome base) — para casar com o .bin.
        val cuesByBase = HashMap<String, ScannedFile>()
        for (f in files) {
            if (f.name.endsWith(".cue", ignoreCase = true)) {
                cuesByBase[baseKey(f.relativePath)] = f
            }
        }
        for (f in files) {
            val lower = f.name.lowercase()
            when {
                lower.endsWith(".zip") -> {
                    out.add(InstallableGame(prettyName(f.name), f.relativePath, InstallKind.ZIP, f.sizeBytes))
                }
                lower.endsWith(".iso") -> {
                    out.add(InstallableGame(prettyName(f.name), f.relativePath, InstallKind.ISO, f.sizeBytes))
                }
                lower.endsWith(".bin") -> {
                    if (cuesByBase.containsKey(baseKey(f.relativePath))) {
                        out.add(InstallableGame(prettyName(f.name), f.relativePath, InstallKind.BIN_CUE, f.sizeBytes))
                    }
                }
                else -> {
                    // .cue e o resto não viram item próprio.
                }
            }
        }
        return out.sortedBy { it.name.lowercase() }
    }

    /**
     * Remove os instaláveis cujo jogo já está instalado.
     *
     * Um instalável é considerado já instalado quando a pasta de destino
     * que o instalador criaria para ele ([GameInstaller.sanitizeDirName]
     * do nome) já contém um jogo instalado — a pasta pode ter o sufixo
     * " (2)", " (3)", ... de reinstalações (ver `uniqueTargetDir`). A
     * comparação ignora caixa.
     *
     * Sem isto, o arquivo de origem (mantido por padrão após instalar)
     * continua sendo detectado como instalável a cada varredura e o jogo
     * aparece na seção "Para instalar" E na lista de instalados.
     *
     * Reinstalar continua possível: basta apagar a pasta do jogo instalado
     * (o instalável volta a aparecer na próxima varredura).
     *
     * @param installables     instaláveis detectados na varredura.
     * @param installedFolders pastas de topo dos jogos instalados
     *                         (primeiro segmento do `relativeExe` de
     *                         cada jogo).
     */
    fun filterInstalled(
        installables: List<InstallableGame>,
        installedFolders: List<String>,
    ): List<InstallableGame> {
        val installed = installedFolders.map { baseDirName(it).lowercase() }.toSet()
        return installables.filter { item ->
            GameInstaller.sanitizeDirName(item.name).lowercase() !in installed
        }
    }

    /** "Cfn Antz (2)" -> "Cfn Antz"; "Cfn Antz" -> "Cfn Antz". */
    fun baseDirName(folder: String): String =
        folder.trim().replace(Regex("""\s*\(\d+\)$"""), "")

    /** Chave de casamento BIN/CUE: pasta + nome base, sem extensão. */
    private fun baseKey(relativePath: String): String {
        val parent = relativePath.substringBeforeLast('/', "")
        val base = relativePath.substringAfterLast('/').substringBeforeLast('.')
        return "$parent/$base".lowercase()
    }

    /** "Antz_Extreme_Racing_Win_ROM_EN.zip" -> "Antz Extreme Racing Win ROM EN". */
    fun prettyName(fileName: String): String {
        val base = fileName.substringBeforeLast('.')
        return base
            .replace('_', ' ')
            .replace('-', ' ')
            .split(Regex("\\s+"))
            .filter { it.isNotBlank() }
            .joinToString(" ") { w -> w.replaceFirstChar { c -> c.uppercase() } }
            .ifBlank { base }
    }
}
