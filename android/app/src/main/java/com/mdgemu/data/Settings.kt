package com.mdgemu.data

/**
 * Preferências do app. Tudo é persistido em DataStore (ver SettingsRepository).
 *
 * `onboardingDone`, tema e idioma são de UI. `cpuMode`, `fpsLimit`,
 * `resolution` e `cmdlineArgs` (por jogo) são as opções de emulação que o
 * núcleo atual expõe de verdade (ver docs/redesign/configuracoes-matriz.md).
 * O restante é UI real: tamanho/opacidade dos controles e vibração afetam o
 * overlay; favoritos e recentes afetam a biblioteca.
 */
data class AppSettings(
    val loaded: Boolean = false,
    val onboardingDone: Boolean = false,
    val themeMode: ThemeMode = ThemeMode.SYSTEM,
    val dynamicColor: Boolean = true,
    val languageTag: String? = null,
    val cpuMode: CpuMode = CpuMode.JIT,
    val fpsLimit: Int = DEFAULT_FPS,
    val resolution: Resolution = Resolution.NATIVE,
    val showFps: Boolean = true,
    val touchControlsEnabled: Boolean = true,
    val touchOpacity: Float = DEFAULT_TOUCH_OPACITY,
    val touchScale: Float = 1f,
    val leftHanded: Boolean = false,
    val haptics: Boolean = true,
    val analogSticksEnabled: Boolean = true,
    val gamepadEnabled: Boolean = true,
    val gameFolderUri: String? = null,
    val lastExe: String? = null,
    /** Caminho do `.so` do driver Vulkan personalizado (Turnip/AdrenoTools). */
    val customDriverPath: String? = null,
    /** Nome de exibição do driver personalizado (do `meta.json` do pacote). */
    val customDriverName: String? = null,
    val favorites: Set<String> = emptySet(),
    val recentGames: List<String> = emptyList(),
    val recentFolders: List<String> = emptyList(),
    val gameOverrides: Map<String, GameOverrides> = emptyMap(),
) {
    /** Configuração efetiva de um jogo: global + override. */
    fun effectiveFor(gameKey: String?): EffectiveSettings {
        val gameOverride = gameKey?.let { gameOverrides[it] }
        return EffectiveSettings(
            cpuMode = gameOverride?.cpuMode ?: cpuMode,
            fpsLimit = gameOverride?.fpsLimit ?: fpsLimit,
            resolution = gameOverride?.resolution ?: resolution,
            touchScale = gameOverride?.touchScale ?: touchScale,
            touchOpacity = touchOpacity,
            leftHanded = leftHanded,
            haptics = haptics,
            analogSticks = analogSticksEnabled,
            showFps = showFps,
            gameFolderUri = gameFolderUri,
            // Driver Vulkan é global (não há override por jogo).
            customDriverPath = customDriverPath,
            // Args de linha de comando só existem por jogo (não há global);
            // vazio = nenhum (o Madagascar não precisa de args). Jogos
            // conhecidos têm args padrão quando o usuário não definiu nada:
            // o Antz precisa de -C2 (nível de detalhe) — sem ele o jogo
            // sai sozinho (código 123). O -C2 normalmente vem do launcher
            // (launch.exe), que não roda no emulador.
            cmdlineArgs = gameOverride?.cmdlineArgs?.takeIf { it.isNotBlank() }
                ?: defaultCmdlineArgs(gameKey),
        )
    }

    companion object {
        const val DEFAULT_FPS = 60
        const val DEFAULT_TOUCH_OPACITY = 0.55f
        val FPS_OPTIONS = listOf(30, 45, 60, 90, 120, 0)

        /**
         * Args padrão para jogos conhecidos (quando o usuário não definiu
         * nada). Antz Extreme Racing precisa de -C2; sem ele sai sozinho
         * (código 123). A chave é o caminho do .exe (ex.:
         * "Cfn Antz/antzextremeracing.exe").
         */
        fun defaultCmdlineArgs(gameKey: String?): String {
            val key = gameKey?.lowercase() ?: return ""
            return if ("antz" in key) "-C2" else ""
        }
    }
}

enum class ThemeMode(val id: String) {
    SYSTEM("system"),
    LIGHT("light"),
    DARK("dark"),
    AMOLED("amoled");

    companion object {
        fun fromId(id: String?): ThemeMode = entries.firstOrNull { it.id == id } ?: SYSTEM
    }
}

enum class CpuMode(val id: String, val wire: Int, val jit: Boolean) {
    INTERPRETER("interpreter", 0, false),
    JIT("jit", 1, true);

    companion object {
        fun fromId(id: String?): CpuMode = entries.firstOrNull { it.id == id } ?: JIT
        fun fromWire(wire: Int): CpuMode = if (wire == 1) JIT else INTERPRETER
    }
}

/**
 * Resolução interna entregue ao D3D8 (`Machine::display`). NATIVE usa o
 * tamanho real da SurfaceView; as demais fixam o backbuffer.
 */
enum class Resolution(val id: String, val width: Int, val height: Int) {
    NATIVE("native", 0, 0),
    P720("720p", 1280, 720),
    P540("540p", 960, 540),
    P480("480p", 854, 480);

    companion object {
        fun fromId(id: String?): Resolution = entries.firstOrNull { it.id == id } ?: NATIVE
    }
}

/** Override por jogo; `null` significa "herdar o global". */
data class GameOverrides(
    val cpuMode: CpuMode? = null,
    val fpsLimit: Int? = null,
    val resolution: Resolution? = null,
    val touchScale: Float? = null,
    /** Argumentos de linha de comando só deste jogo (ex.: `"-C2"`); `null` = nenhum. */
    val cmdlineArgs: String? = null,
) {
    val isEmpty: Boolean
        get() = cpuMode == null && fpsLimit == null && resolution == null &&
            touchScale == null && cmdlineArgs.isNullOrBlank()
}

/** Configuração já resolvida, usada pelo GameSession e pela UI. */
data class EffectiveSettings(
    val cpuMode: CpuMode,
    val fpsLimit: Int,
    val resolution: Resolution,
    val touchScale: Float,
    val touchOpacity: Float,
    val leftHanded: Boolean,
    val haptics: Boolean,
    val analogSticks: Boolean = true,
    val showFps: Boolean,
    /** Tree URI da pasta do jogo (SAF); usada para resolver o caminho real. */
    val gameFolderUri: String? = null,
    /** `.so` do driver Vulkan personalizado; `null` = driver do sistema. */
    val customDriverPath: String? = null,
    /** Argumentos de linha de comando do jogo (ex.: `"-C2"`); `""` = nenhum. */
    val cmdlineArgs: String = "",
)

/** Opções de resolução para exibição, com labels resolvidos na UI. */
fun Resolution.toPixelSize(surfaceWidth: Int, surfaceHeight: Int): Pair<Int, Int> =
    if (this == Resolution.NATIVE) {
        surfaceWidth.coerceAtLeast(1) to surfaceHeight.coerceAtLeast(1)
    } else {
        width to height
    }
