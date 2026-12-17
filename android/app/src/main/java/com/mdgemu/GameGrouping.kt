package com.mdgemu

/**
 * Agrupamento dos `.exe` por jogo — Kotlin puro (sem APIs Android) para
 * poder ser testado na JVM.
 *
 * Um jogo é a sua pasta: todos os `.exe` (não excluídos) de uma mesma pasta
 * de primeiro nível formam UM jogo na biblioteca, com um executável padrão
 * e os demais como alternativas que o usuário pode escolher (ver
 * [GameEntry.executables]).
 *
 * A pasta do jogo é o primeiro segmento do caminho relativo do `.exe`
 * (ex.: "BATMAN" em "BATMAN/DATA/batman.exe"); um `.exe` solto na raiz é
 * um jogo próprio (a chave é o próprio nome do arquivo).
 */
object GameGrouping {

    /** Um `.exe` candidato a jogo, com o mínimo necessário para agrupar. */
    data class ExeInfo(
        /** Caminho relativo à raiz da biblioteca (ex.: "BATMAN/batman.exe"). */
        val relativePath: String,
        /** Nome do arquivo (ex.: "batman.exe"). */
        val fileName: String,
        /** Tamanho em bytes (para desempatar: maior `.exe` vence). */
        val sizeBytes: Long,
    ) {
        /** Nome base sem extensão, em minúsculas (ex.: "batman"). */
        val baseName: String get() = fileName.substringBeforeLast('.').lowercase()
    }

    /** Tokens de nome de arquivo que denunciam instalador/desinstalador. */
    private val EXCLUDE_TOKENS = listOf(
        "setup", "install", "unins", "uninstall", "vcredist", "dxsetup",
        "dxweb", "directx", "redist", "autorun", "launcher", "launch", "config",
        "graphicsetup", "update",
        // Instaladores do DirectX que vêm dentro dos CABs InstallShield
        // (ex.: dx80eng.exe) e pacotes de redistribuição — não são jogos.
        "dx80", "dx81", "dx90", "dx8", "dx9", "dxnt", "dxdiag", "dsetup",
        "cabpack", "oalinst", "physx", "dotnet", "gfwlivesetup", "xna",
    )

    /** Pastas (segmento exato) que só contêm instaladores/utilitários. */
    private val INSTALLER_FOLDERS = setOf(
        "setup", "install", "installer", "redist", "vcredist", "dxsetup",
    )

    /**
     * Pastas que guardam dados/ativos, não o jogo: um `.exe` com o nome
     * delas (ex.: "data.exe" em "Data") NÃO conta como "nome casa com a
     * pasta". Sem isso, o `data.exe` de 50 MB venceria o `Game.exe` do
     * Madagascar só por ser maior. "game" não está aqui: "Game/Game.exe"
     * é a convenção do executável principal em jogos antigos.
     */
    private val DATA_FOLDERS = setOf(
        "data", "assets", "resources", "content", "bin", "binaries", "files",
        "common", "install", "installer", "setup", "build", "release", "debug",
        "temp", "tmp", "docs", "doc", "movies", "music", "sound", "audio",
        "textures", "models", "levels", "save", "saves", "config", "support",
        "extras", "bonus", "tools", "utils", "util", "editor", "sdk",
        "directx", "directx8", "directx9", "redist", "vcredist",
    )

    /**
     * Chave estável do jogo: a pasta do jogo (primeiro segmento do caminho).
     * Um `.exe` na raiz é um jogo próprio (a chave é o nome do arquivo).
     */
    fun groupKeyOf(relativeExe: String): String {
        val first = relativeExe.substringBefore('/')
        return first.ifBlank { relativeExe }
    }

    /**
     * Um `.exe` é instalador/utilitário (não é jogo) quando o nome contém um
     * token de instalador, ou quando está numa subpasta de instalador
     * (ex.: "BATMAN/DIRECTX8/dx8eng.exe"). A pasta do jogo em si (primeiro
     * segmento) nunca exclui — um jogo pode se chamar "Setup".
     */
    fun isExcludedExe(fileName: String, folderSegments: List<String>): Boolean {
        val base = fileName.substringBeforeLast('.').lowercase()
        if (EXCLUDE_TOKENS.any { base.contains(it) }) return true
        // Subpastas (depois da pasta do jogo): "directx" em qualquer parte
        // do nome, ou um dos nomes exatos de pasta de instalador.
        for (segment in folderSegments.drop(1)) {
            val seg = segment.lowercase()
            if ("directx" in seg) return true
            if (seg in INSTALLER_FOLDERS) return true
        }
        return false
    }

    /**
     * O executável padrão do grupo: prefere o `.exe` cujo nome casa com a
     * pasta do jogo (ou com a pasta imediata do `.exe` — ex.: "Game" em
     * "Game Files/Game/Game.exe", mas não "data.exe" em "Data", que é pasta
     * de dados); entre os que casam, o mais próximo da raiz do jogo,
     * depois o maior `.exe`; desempate alfabético (determinístico). Sem
     * nome igual, vale o maior `.exe`. Nunca um instalador — eles já foram
     * excluídos antes de chegar aqui.
     */
    fun selectDefaultExe(exes: List<ExeInfo>): ExeInfo {
        require(exes.isNotEmpty()) { "selectDefaultExe precisa de ao menos um .exe" }
        val groupFolder = groupKeyOf(exes.first().relativePath)
        fun normalized(name: String): String =
            name.lowercase().filter { it.isLetterOrDigit() }
        val groupNorm = normalized(groupFolder)
        val named = exes.filter { exe ->
            val base = normalized(exe.baseName)
            if (base.isEmpty()) return@filter false
            if (base == groupNorm) return@filter true
            val parent = exe.relativePath
                .substringBeforeLast('/', "")
                .substringAfterLast('/')
            base == normalized(parent) && parent.isNotBlank() &&
                normalized(parent) !in DATA_FOLDERS
        }
        val candidates = named.ifEmpty { exes }
        return candidates.sortedWith(
            compareBy<ExeInfo> { it.relativePath.count { c -> c == '/' } }
                .thenByDescending { it.sizeBytes }
                .thenBy { it.relativePath.lowercase() },
        ).first()
    }

    /**
     * Agrupa os `.exe` por jogo e devolve, por grupo, o padrão primeiro e
     * os demais em ordem alfabética. Grupos ordenados pelo nome do padrão.
     */
    fun groupExecutables(exes: List<ExeInfo>): List<List<ExeInfo>> {
        val byGroup = exes.groupBy { groupKeyOf(it.relativePath) }
        return byGroup.values.map { group ->
            val default = selectDefaultExe(group)
            listOf(default) + group
                .filterNot { it == default }
                .sortedBy { it.relativePath.lowercase() }
        }.sortedBy { it.first().relativePath.lowercase() }
    }
}
