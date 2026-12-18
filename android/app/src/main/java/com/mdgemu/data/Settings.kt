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
/**
 * Modo de saída do gamepad virtual (DirectInput real — docs/directinput/).
 * GAMEPAD é o PADRÃO: o gamepad alimenta SÓ o dispositivo DirectInput
 * (zero teclas — A7). KEYBOARD_MOUSE é o modo legado EXPLÍCITO para jogos
 * dirigidos a teclado (menu do Antz): além do DirectInput, os botões/eixos
 * acendem as teclas mapeadas (pontes PAD_TO_KEY/setas no núcleo).
 */
enum class PadOutputMode(val id: String, val wire: Int) {
    GAMEPAD("gamepad", 0),
    KEYBOARD_MOUSE("keyboard_mouse", 1),
    ;

    companion object {
        fun fromId(id: String?): PadOutputMode =
            entries.find { it.id == id } ?: GAMEPAD
    }
}

data class AppSettings(
    val loaded: Boolean = false,
    val onboardingDone: Boolean = false,
    val themeMode: ThemeMode = ThemeMode.SYSTEM,
    val dynamicColor: Boolean = true,
    val languageTag: String? = null,
    val cpuMode: CpuMode = CpuMode.JIT,
    val fpsLimit: Int = DEFAULT_FPS,
    val resolution: Resolution = Resolution.NATIVE,
    /** Proporção da área de jogo na tela (Preencher/16:9/4:3/21:9). */
    val aspectRatio: AspectRatioMode = AspectRatioMode.FILL,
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
    /** Id do driver selecionado na biblioteca (`filesDir/turnip-drivers/<id>`). */
    val customDriverId: String? = null,
    val favorites: Set<String> = emptySet(),
    val recentGames: List<String> = emptyList(),
    val recentFolders: List<String> = emptyList(),
    /** Modo do overlay de controles (gamepad, teclado virtual, teclado como gamepad ou mouse por toque). */
    val controlMode: ControlMode = ControlMode.GAMEPAD,
    /**
     * Modo de saída do gamepad virtual (DirectInput real): GAMEPAD é o
     * padrão (zero teclado — A7); KEYBOARD_MOUSE é o legado explícito.
     */
    val padOutputMode: PadOutputMode = PadOutputMode.GAMEPAD,
    /** Como o toque move o cursor no modo mouse por toque. */
    val touchMouseMode: TouchMouseMode = TouchMouseMode.TRACKPAD,
    /**
     * Sensibilidade do mouse por toque (multiplier do delta de tela →
     * delta do guest). 1.0 = 1 px de dedo percorre o mesmo fração da tela
     * do jogo; valores maiores aceleram o cursor.
     */
    val touchMouseSensitivity: Float = DEFAULT_TOUCH_MOUSE_SENSITIVITY,
    /** Aceleração do mouse por toque (0 = desligada; ganho por velocidade). */
    val touchMouseAcceleration: Float = DEFAULT_TOUCH_MOUSE_ACCELERATION,
    /** Botões esquerdo/direito opcionais na tela no modo mouse por toque. */
    val touchMouseButtons: Boolean = false,
    /** Como o analógico esquerdo do gamepad dispara teclas (off = eixo normal). */
    val leftStickKeys: StickKeyMap = StickKeyMap.OFF,
    /** Layout editado do teclado virtual; `null` = padrão ([defaultKeyboardLayout]). */
    val keyboardLayout: KeyboardLayout? = null,
    /** Layout editado do gamepad; `null` = overlay como hoje ([GamepadLayout.isDefault]). */
    val gamepadLayout: GamepadLayout? = null,
    /**
     * Perfis de controles ([ControlProfile]); vazio = ainda não migrado
     * (ver [SettingsRepository.migrateControlProfilesIfNeeded]). Os
     * layouts antigos acima continuam guardados até a migração ser
     * validada — os perfis são a fonte nova, os layouts a origem.
     */
    val controlProfiles: List<ControlProfile> = emptyList(),
    /** Perfil ativo global por modo (modo → id do perfil). */
    val activeControlProfileByMode: Map<ControlMode, String> = emptyMap(),
    /** Perfil ativo por jogo (chave do jogo → id do perfil). */
    val controlProfileByGame: Map<String, String> = emptyMap(),
    /**
     * Mapeamento do controle físico (botões/eixos → ações do guest).
     * O padrão é o mapeamento de hoje; editar não muda o overlay virtual.
     */
    val physicalGamepadMapping: PhysicalGamepadMapping = PhysicalGamepadMapping.default(),
    /**
     * Controle físico ativo (id do [InputDevice]) quando há mais de um;
     * -1 = automático (qualquer controle conectado vale).
     */
    val physicalGamepadActiveId: Int = -1,
    /** Overrides por jogo (cpu/fps/resolução/tamanho do touch/args/modo/layouts). */
    val gameOverrides: Map<String, GameOverrides> = emptyMap(),
    /**
     * Executável escolhido por jogo: chave = pasta do jogo ([GameEntry.groupKey]),
     * valor = caminho relativo do `.exe` selecionado. Sem entrada = o padrão
     * do scanner (o `.exe` principal da pasta).
     */
    val exeOverrides: Map<String, String> = emptyMap(),
) {
    /** Configuração efetiva de um jogo: global + override. */
    fun effectiveFor(gameKey: String?): EffectiveSettings {
        val gameOverride = gameKey?.let { gameOverrides[it] }
        return EffectiveSettings(
            cpuMode = gameOverride?.cpuMode ?: cpuMode,
            fpsLimit = gameOverride?.fpsLimit ?: fpsLimit,
            resolution = gameOverride?.resolution ?: resolution,
            aspectRatio = aspectRatio,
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
            controlMode = gameOverride?.controlMode ?: controlMode,
            padOutputMode = padOutputMode,
            touchMouseMode = touchMouseMode,
            touchMouseSensitivity = touchMouseSensitivity,
            touchMouseAcceleration = touchMouseAcceleration,
            touchMouseButtons = touchMouseButtons,
            leftStickKeys = gameOverride?.leftStickKeys ?: leftStickKeys,
            keyboardLayout = gameOverride?.keyboardLayout ?: keyboardLayout
                ?: KeyboardLayout(),
            gamepadLayout = gameOverride?.gamepadLayout ?: gamepadLayout
                ?: GamepadLayout(),
            controlProfile = activeControlProfile(
                gameOverride?.controlMode ?: controlMode,
                gameKey,
            ),
        )
    }

    /** Perfil de controles efetivo de um jogo (por jogo → global → padrão). */
    fun activeControlProfile(mode: ControlMode, gameKey: String?): ControlProfile =
        resolveActiveProfile(
            profiles = controlProfiles,
            activeByMode = activeControlProfileByMode,
            perGame = controlProfileByGame,
            mode = mode,
            gameKey = gameKey,
        )

    companion object {
        const val DEFAULT_FPS = 60
        const val DEFAULT_TOUCH_OPACITY = 0.55f
        val FPS_OPTIONS = listOf(30, 45, 60, 90, 120, 0)

        /** Sensibilidade padrão do mouse por toque (sem ganho). */
        const val DEFAULT_TOUCH_MOUSE_SENSITIVITY = 1f

        /** Aceleração padrão do mouse por toque (desligada). */
        const val DEFAULT_TOUCH_MOUSE_ACCELERATION = 0f

        /**
         * Args padrão para jogos conhecidos (quando o usuário não definiu
         * nada). Antz Extreme Racing precisa de -C2; sem ele sai sozinho
         * (código 123). A chave é o caminho do .exe (ex.:
         * "Cfn Antz/antzextremeracing.exe") ou a pasta do jogo
         * ("Cfn Antz") — ambas contêm "antz".
         */
        fun defaultCmdlineArgs(gameKey: String?): String {
            val key = gameKey?.lowercase() ?: return ""
            return if ("antz" in key) "-C2" else ""
        }

        /**
         * Migração das chaves por jogo: antes a chave era o caminho do
         * `.exe` ("Cfn Antz/antzextremeracing.exe"); agora é a pasta do jogo
         * ("Cfn Antz"), que não muda quando o usuário troca o executável.
         * Favoritos, recentes, overrides e último jogo são reescritos para
         * a pasta; colisões (dois `.exe` da mesma pasta) ficam com a primeira
         * entrada. Idempotente: rodar de novo não muda nada.
         */
        fun migrateToGroupKeys(settings: AppSettings): AppSettings {
            fun group(key: String): String = com.mdgemu.GameGrouping.groupKeyOf(key)
            val favorites = settings.favorites.map(::group).toSet()
            val recentGames = settings.recentGames.map(::group).distinct()
            val gameOverrides = buildMap {
                for ((key, value) in settings.gameOverrides) {
                    putIfAbsent(group(key), value)
                }
            }
            val exeOverrides = buildMap {
                for ((key, value) in settings.exeOverrides) {
                    putIfAbsent(group(key), value)
                }
            }
            val lastExe = settings.lastExe?.let(::group)
            return settings.copy(
                favorites = favorites,
                recentGames = recentGames,
                gameOverrides = gameOverrides,
                exeOverrides = exeOverrides,
                lastExe = lastExe,
            )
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
 * Proporção da área de jogo na tela. FILL estica/preenche a tela inteira
 * (comportamento histórico); as demais letras/pilares (letterbox) mantêm a
 * proporção escolhida com barras pretas nas sobras.
 */
enum class AspectRatioMode(val id: String, val ratio: Float?) {
    FILL("fill", null),
    RATIO_16_9("16_9", 16f / 9f),
    RATIO_4_3("4_3", 4f / 3f),
    RATIO_21_9("21_9", 21f / 9f),
    ;

    companion object {
        fun fromId(id: String?): AspectRatioMode =
            entries.firstOrNull { it.id == id } ?: FILL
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
    /** Modo de controles só deste jogo (`null` = usar o global). */
    val controlMode: ControlMode? = null,
    /** Mapeamento do analógico esquerdo para teclas (`null` = usar o global). */
    val leftStickKeys: StickKeyMap? = null,
    /** Layout do teclado virtual deste jogo (`null` = usar o global). */
    val keyboardLayout: KeyboardLayout? = null,
    /** Layout do gamepad deste jogo (`null` = usar o global). */
    val gamepadLayout: GamepadLayout? = null,
) {
    val isEmpty: Boolean
        get() = cpuMode == null && fpsLimit == null && resolution == null &&
            touchScale == null && cmdlineArgs.isNullOrBlank() &&
            controlMode == null && leftStickKeys == null &&
            keyboardLayout == null && gamepadLayout == null
}

/** Configuração já resolvida, usada pelo GameSession e pela UI. */
data class EffectiveSettings(
    val cpuMode: CpuMode,
    val fpsLimit: Int,
    val resolution: Resolution,
    /** Proporção da área de jogo na tela (Preencher/16:9/4:3/21:9). */
    val aspectRatio: AspectRatioMode = AspectRatioMode.FILL,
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
    /** Modo de controles efetivo (gamepad, teclado virtual, teclado como gamepad ou mouse por toque). */
    val controlMode: ControlMode = ControlMode.GAMEPAD,
    /** Modo de saída do gamepad virtual (DirectInput real — zero teclado no modo GAMEPAD). */
    val padOutputMode: PadOutputMode = PadOutputMode.GAMEPAD,
    /** Como o toque move o cursor (trackpad relativo ou absoluto). */
    val touchMouseMode: TouchMouseMode = TouchMouseMode.TRACKPAD,
    /** Sensibilidade do mouse por toque (multiplicador do delta). */
    val touchMouseSensitivity: Float = AppSettings.DEFAULT_TOUCH_MOUSE_SENSITIVITY,
    /** Aceleração do mouse por toque (0 = desligada). */
    val touchMouseAcceleration: Float = AppSettings.DEFAULT_TOUCH_MOUSE_ACCELERATION,
    /** Botões esquerdo/direito opcionais na tela. */
    val touchMouseButtons: Boolean = false,
    /** Mapeamento do analógico esquerdo para teclas (off = eixo normal). */
    val leftStickKeys: StickKeyMap = StickKeyMap.OFF,
    /** Layout efetivo do teclado virtual (o padrão se ninguém editou). */
    val keyboardLayout: KeyboardLayout = KeyboardLayout(),
    /** Layout efetivo do gamepad (vazio = overlay como hoje). */
    val gamepadLayout: GamepadLayout = GamepadLayout(),
    /** Perfil de controles efetivo (por jogo → global → padrão do modo). */
    val controlProfile: ControlProfile = defaultProfileFor(ControlMode.GAMEPAD),
)

/** Opções de resolução para exibição, com labels resolvidos na UI. */
fun Resolution.toPixelSize(surfaceWidth: Int, surfaceHeight: Int): Pair<Int, Int> =
    if (this == Resolution.NATIVE) {
        surfaceWidth.coerceAtLeast(1) to surfaceHeight.coerceAtLeast(1)
    } else {
        width to height
    }
