# Inventário — interface atual → interface Flutter

Marcação: 🟢 funciona e testado · 🟡 implementado sem teste no aparelho · 🔴 pendente ·
⚪ removido com justificativa (ver coluna "Notas").
Fonte = arquivo Kotlin/Compose atual (`android/app/src/main/java/com/mdgemu/…`, abreviado `…/`).
Equivalente = caminho novo (`lib/…` Dart ou `android/app/src/main/kotlin/com/mdgemu/…` Kotlin).
Este documento é a régua de prontidão: nada é "pronto" sem a linha marcada.

## 1. Navegação e casca

| Item | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| Tela de boot (logo + progresso) | `ui/App.kt` BootScreen | `lib/features/shell/boot_screen.dart` | golden | 🔴 |
| Roteamento 16 rotas (library, details, settings+N categorias, game_settings, convert, controls, controlProfiles, physical_gamepad, folders, saves, about, game, controlEditor, controlElement) | `ui/App.kt` Routes | `lib/core/router.dart` (Navigator 2 leve por rotas nomeadas) | widget | 🔴 |
| Barra inferior Biblioteca/Configurações (telefones) + rail largo ≥600dp | `ui/App.kt` MainShell | `lib/features/shell/app_shell.dart` (sem NavigationBar — componente próprio) | widget + golden | 🔴 |
| Transições de rota (fade+deslize curto, simétricas na volta; scale no jogo/detalhes) | `ui/App.kt` | `core/router.dart` (tween próprio, respeita reduce-motion) | widget | 🔴 |
| Onboarding antes do shell quando `!onboardingDone` | `ui/App.kt` MdgApp | `features/onboarding/` | widget | 🔴 |
| Blocos de largura: retrato em telefone, adaptativo ≥600/840dp | `ui/App.kt`, `MainActivity` | `core/design/layout.dart` (breakpoints próprios) | widget | 🔴 |

## 2. Onboarding

| Item | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| Página boas-vindas (3 destaques) | `ui/screens/OnboardingScreen.kt` | `features/onboarding/onboarding_screen.dart` | golden | 🔴 |
| Página pasta: botão escolher pasta (SAF), rótulo da pasta escolhida, dica de permissão durável | OnboardingScreen | idem + `FolderPicker` via ponte | widget | 🔴 |
| Página tema (sistema/claro/escuro/AMOLED) | OnboardingScreen | idem (tema próprio, sem cor dinâmica) | widget | 🔴 |
| "Concluir" grava `onboardingDone` | OnboardingScreen → AppViewModel | controller → ponte `setOnboardingDone` | unidade | 🔴 |
| Indicador de página %d de %d | OnboardingScreen | idem | widget | 🔴 |

## 3. Biblioteca

| Item | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| Varredura da pasta (exe, ISO/BIN+CUE jogáveis, instaláveis; até 2 níveis) | `GameScanner.kt` | Kotlin mantido; exposto via ponte `scanLibrary` | JVM tests existentes + unidade Dart do presenter | 🔴 |
| Nome + ícone extraídos do `Game.exe` (RT_VERSION/RT_GROUP_ICON), cache persistente | `PeMetadata.kt`, `GameIconCache.kt` | Kotlin mantido; ícone vira arquivo PNG lido por `Image.file` | JVM `PeMetadataTest` | 🔴 |
| Capa: imagem irmã do exe / `cover|folder|boxart` / primeira imagem da pasta / metadados do ISO | `GameScanner.kt resolveGameArt` | Kotlin mantido; URI→caminho de arquivo via ponte | JVM | 🔴 |
| Fallback de capa gerada (iniciais + tom por hash do nome) | `GameEntry.initials`, `GameCover.kt` | `features/library/game_cover.dart` (cor sólida do hash — design novo sem gradiente) | unidade (hash→cor estável) | 🔴 |
| Capa do ISO convertida (`IsoCoverCache`) | `IsoCoverCache.kt` | Kotlin mantido | JVM | 🔴 |
| Grid adaptativo + carrossel de recentes | `ui/screens/LibraryScreen.kt` | `features/library/library_screen.dart` (grid próprio, sem Material) | widget + golden | 🔴 |
| Busca por nome/caminho | LibraryScreen | idem | widget + unidade do filtro | 🔴 |
| Filtros: Todos / Favoritos; ordenação Nome/Recentes | LibraryScreen | idem | unidade | 🔴 |
| Favoritar (coração) | LibraryScreen + `toggleFavorite` | idem via ponte | unidade | 🔴 |
| Recentes (ordenar por recentes) | `addRecentGame` | Kotlin mantido | JVM `data/SettingsTest` | 🔴 |
| FAB menu: adicionar pasta / reanalisar | LibraryScreen FloatingActionButtonMenu | botão de ações próprio (sem FAB) | widget | 🔴 |
| Estados vazios/erro/no-results com texto e ação | strings `library_empty*`, `library_error*` | `features/library/…` idem | golden | 🔴 |
| Seção "Para instalar": ZIP/BIN+CUE/ISO, diálogo de confirmação com tamanhos, progresso, cancelar, manter original | `install/*`, AppViewModel install* | Kotlin mantido (InstallController) + `features/library/install_*.dart` | JVM + widget | 🔴 |
| Conversão CUE/BIN→ISO (nome, capa ≤512px JPEG q85, saída única, progresso, cancelar, retry) | `install/IsoConverter*`, AppViewModel convert* | Kotlin mantido + `features/convert/convert_screen.dart` | JVM + widget | 🔴 |
| Contagem de jogos (plural) | plurals `library_count` | l10n plurais Dart | unidade | 🔴 |

## 4. Detalhes

| Item | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| Cabeçalho com capa/nome/infos do jogo | `ui/screens/DetailsScreen.kt` | `features/details/details_screen.dart` | golden | 🔴 |
| Botão Jogar (prepare → rota game) | DetailsScreen | idem | widget | 🔴 |
| Favoritar, Configurações do jogo, Estados salvos, Pastas | DetailsScreen | idem | widget | 🔴 |
| "Configuração efetiva" (CPU/fps/resolução resolvendo override) | `AppSettings.effectiveFor` | Dart espelha via ponte `getEffective` | unidade (Dart) + JVM (fonte) | 🔴 |
| Executável alternativo (trocar `.exe` do jogo) | `setGameExecutable` | ponte `setGameExecutable` | JVM | 🔴 |
| Aviso "CPU e resolução valem no próximo início" | strings `details_apply_hint` | idem | — | 🔴 |

## 5. Configurações (global)

| Item | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| Hub com 6 categorias | `ui/screens/SettingsScreen.kt` | `features/settings/settings_screen.dart` | golden | 🔴 |
| Aparência: tema sistema/claro/escuro/AMOLED; cor dinâmica | SettingsScreen + ThemeModeButtonGroup | tema próprio; cor dinâmica ⚪ (banida pelo novo design — decidida em DECISIONS.md) | widget | 🔴 |
| Desempenho: modo CPU (JIT/Interp), limite do laço (30/45/60/90/120/0), notas de aplicação | SettingsScreen | idem via ponte | widget + unidade | 🔴 |
| Diagnóstico da ponte JNI (nativeGetConfig etc.) | SettingsScreen diagnostic | `settings/diagnostic_card.dart` via ponte | widget | 🔴 |
| Vídeo: resolução interna (Nativa/720p/540p/480p) | SettingsScreen | idem | widget | 🔴 |
| Vídeo: driver Turnip — escolher zip SAF, validar (ELF aarch64, meta.json), remover, avisos | `TurnipDriver.kt` | Kotlin mantido + `settings/driver_card.dart` | JVM (validação) + widget | 🔴 |
| Controles: ligar/desligar, opacidade, escala, canhoto, vibração, analógicos, mostrar FPS | SettingsScreen | idem | widget + unidade | 🔴 |
| Sistema: idioma (sistema/pt/en), pastas, sobre | SettingsScreen | idem (l10n própria) | widget | 🔴 |
| Avançado: restaurar preferências (mantém pasta/favoritos/recentes) com confirmação | `resetBehaviorToDefaults` | idem via ponte | JVM | 🔴 |
| Aplicação de idioma por app (Android 13+) | `setLanguageTag` + localeConfig | mesma chava via ponte; `locales_config` mantido | widget | 🔴 |

## 6. Configurações por jogo

| Item | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| CPU/fps/resolução com "Global" e override | `ui/screens/GameSettingsScreen.kt`, `GameOverrideSections.kt` | `features/game_settings/` | widget + unidade de `effectiveFor` espelhado | 🔴 |
| Escala de toque só do jogo | GameOverrideSections | idem | unidade | 🔴 |
| Linha de comando por jogo (ex. `-C2` do Antz) | `GameOverrides.cmdlineArgs` | idem | unidade (defaultArgs Antz) | 🔴 |
| Executável do jogo (troca + re-scan) | GameSettingsScreen | idem | widget | 🔴 |
| "Usar só o global" (limpa override) com confirmação | GameSettingsScreen | idem | widget | 🔴 |

## 7. Pastas

| Item | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| Pasta atual (rótulo SAF) + trocar pasta (ACTION_OPEN_DOCUMENT_TREE) | `ui/screens/FoldersScreen.kt`, `GameFolder.kt` | Kotlin mantido + `features/folders/folders_screen.dart` | widget | 🔴 |
| Pastas recentes (usar de novo) | `recentFolders` | idem | unidade | 🔴 |
| Explicação SAF + nota de permissão revogada | FoldersScreen | idem | golden | 🔴 |
| Confirmação "Acesso à pasta perdido" → reescolher | strings `folders_permission_*` | idem | widget | 🔴 |

## 8. Controles (tela global)

| Item | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| Prévia interativa do overlay (usa o engine real) | `ui/screens/ControlsScreen.kt` | `features/controls/controls_screen.dart` reutilizando os widgets do overlay | widget | 🔴 |
| Liga/desliga controles, opacidade, escala, canhoto, vibração, analógicos | ControlsScreen | idem | widget | 🔴 |
| Modo de controle (gamepad/teclado/teclado→pad/mouse) | ControlsScreen | idem | widget | 🔴 |
| Mouse por toque: modo trackpad/absoluto, sensibilidade, aceleração, botões na tela | `TouchSettingsSections.kt` | idem | widget | 🔴 |
| Analógico esquerdo → teclas (off/WASD/setas) | `AnalogKeyMapper.kt` | port Dart `features/game/input/analog_key_mapper.dart` | unidade Dart (casos do JVM) | 🔴 |
| Lista de gamepads conectados + abrir controle físico | ControlsScreen | idem via ponte (lista de dispositivos) | widget | 🔴 |
| Nota de limitação (entrada do guest) | strings `controls_input_limitation` | idem | — | 🔴 |

## 9. Perfis de controles + editor

| Item | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| Lista de perfis por modo, ativo por jogo/global, badge Padrão | `data/ControlProfiles.kt`, `ui/screens/ControlProfilesScreen.kt` | modelo Kotlin via ponte; tela `features/profiles/profiles_screen.dart` | JVM `ControlProfilesTest` + widget | 🔴 |
| Criar (nome/modo/a partir de), duplicar, renomear, apagar (protege Padrão) | ControlProfilesScreen | idem | JVM + widget | 🔴 |
| Importar/exportar JSON | `encodeControlProfile` | Kotlin mantido; arquivo via SAF/ponte | JVM | 🔴 |
| Editor: arraste com encaixe em grade, adicionar, restaurar padrão, grade on/off, paisagem travada | `ui/screens/ControlEditorScreen.kt`, `ControlEditorLogic.kt` | `features/profiles/editor_screen.dart` (CustomScrollView+GestureDetector, sem Compose) | unidade (lógica de encaixe) + widget | 🔴 |
| Tela do elemento: tipo travo, forma, escala, opacidade, rótulo, alternar, visível, posição, ligações (capturar tecla/botão), excluir | `ui/screens/ControlElementScreen.kt`, `ControlBindingCapture.kt` | `features/profiles/element_screen.dart`; captura via ponte de eventos | widget + unidade | 🔴 |
| Persistência a cada mudança discreta (não a cada frame de arraste) | AppViewModel.saveControlProfile | idem (throttle no controller) | unidade | 🔴 |

## 10. Controle físico

| Item | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| Detecção (SOURCE_GAMEPAD/JOYSTICK) e lista com id | `PhysicalGamepad.kt` | Kotlin mantido; lista via ponte + eventos add/remove | JVM | 🔴 |
| Controle ativo (-1 automático) com troca e soltar botões | `AppViewModel.setActiveGamepad` | Kotlin mantido via ponte | JVM | 🔴 |
| Mapeamento botão→ação (D-pad, A/B/X/Y, L/R, Start/Select) | `data/PhysicalGamepadMapping.kt` | Kotlin mantido; tela Dart | JVM `PhysicalGamepadMappingTest` + widget | 🔴 |
| Captura de botão (tela escuta) e de eixo (X/Y/Z/RZ/RX/RY/hat) | `MainActivity` + `GamepadInput.dominantAxis` | Kotlin mantido (MotionEvent) → ponte completa captura | JVM `GamepadNavigationTest` | 🔴 |
| Sonda de entrada (última tecla/eixo com valor) | `GamepadProbeEvent` | eventos → tela Dart | widget | 🔴 |
| Teste de entrada na tela | PhysicalGamepadScreen | idem | widget | 🔴 |
| Roteamento guest×UI (só com jogo rodando e UI não capturando; A confirma, B volta, hat→D-pad) | `GamepadInput.routeToGuest`, MainActivity | Kotlin mantido (sem round-trip Dart) | JVM `GamepadNavigationTest` | 🔴 |
| Eixos: zona morta 12%, quantização 0,01, envio só quando muda | `EmuInput.axisWithDeadZone/quantizeAxis` | Kotlin mantido (caminho físico) + port Dart para o overlay virtual | unidade Dart + JVM | 🔴 |
| Botões do controle viram `nativeInput` / analógicos `nativeAxis` | MainActivity | idem | JVM | 🔴 |
| Desconexão solta tudo (release all) | `releaseGamepadInputs` | idem | JVM | 🔴 |

## 11. Estados salvos / Sobre

| Item | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| Saves: tela honesta "indisponível neste núcleo" + por quê | `ui/screens/SavesScreen.kt` | `features/saves/saves_screen.dart` | golden | 🔴 |
| Sobre: versão, núcleo nativo (versão JNI), ABIs, capacidades, limitações, licenças, logs (exportar/copiar), código-fonte, privacidade | `ui/screens/AboutScreen.kt`, `data/LogStore.kt` | `features/about/about_screen.dart` | widget | 🔴 |
| Logs da sessão (exportar SAF, copiar) | LogStore | Kotlin mantido; UI Dart | widget | 🔴 |

## 12. Tela do jogo

| Item | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| Superfície do jogo (SurfaceView própria) integrada à UI | `ui/screens/GameScreen.kt` GameSurface | PlatformView Kotlin `GameSurfaceView` (SurfaceView; não consome toque) + widget Dart | widget (host fake) + roteiro aparelho | 🔴 |
| attach/detach da superfície antes de destruir; resolução nativa vs fixada | `GameSession.kt` | Kotlin mantido (sem Compose) | JVM (estados) | 🔴 |
| Início atrasado ~350ms esperando surfaceChanged correta | `GameSession.maybeStart` | idem | JVM | 🔴 |
| Estados: Idle/Preparing/Running/Paused/Finished/Error(NATIVE_MISSING/FOLDER_LOST/START_FAILED) | `GameSession.kt` | estados espelhados no Dart via FlutterApi | unidade Dart + JVM | 🔴 |
| Erros com ação (conceder acesso, tentar de novo, voltar) | `GameErrorOverlay` | `features/game/game_error_overlay.dart` | golden | 🔴 |
| Pausar ao sair do app (onPause) e ao abrir menu; retomar só por botão | MainActivity/GameScreen | ciclo Flutter (AppLifecycleState) + Kotlin | widget | 🔴 |
| Rotação: paisagem sensorLandscape no jogo, retrato no resto; imersivo, tela ligada, cutout shortEdges | MainActivity setGameMode | ponte `setGameMode` → Activity | roteiro aparelho | 🔴 |
| Stats: FPS (janela 2s), instruções (formato 1,2M/B/k), modo JIT/Interp, pílula "Pausado" | `FpsEstimator`, `StatsPill` | port Dart do formatador + pílula própria; Kotlin emite stats a 500ms | unidade Dart | 🔴 |
| Menu do jogo (drawer): Retomar/Reiniciar/Sair + categorias (Desempenho fps, Controles modo+stick keys, Vídeo resolução, Jogo args, Sistema logs) | `ui/screens/GameDrawer.kt` | `features/game/game_drawer.dart` (sheet própria) | widget | 🔴 |
| Reiniciar jogo no drawer | `restartFromDrawer` | idem | widget | 🔴 |
| Digitar nome no jogo: diálogo, aviso de chars sem tecla, ENTER opcional, hold 180ms/gap 60ms, Shift | `nameTypeSteps`, `Dik` | port Dart `features/game/name_typing.dart` + `dik_codes.dart` | unidade Dart (casos do JVM `NameEntryUnsupportedCharsTest`) | 🔴 |
| Overlay some com gamepad físico conectado (e volta), exceto teclado/mouse | `gamepadOverlayVisible` | port Dart (mesma função pura) | unidade Dart | 🔴 |
| Botão teclado (digitar nome) e botão menu no topo | GameScreen | idem (área ≥48dp) | widget | 🔴 |
| Sair do jogo (stop + nativeStop + join threads) | `GameSession.stop` | Kotlin mantido | JVM | 🔴 |

## 13. Overlays de controle (Dart, multitoque)

| Item | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| Gamepad: 2 analógicos (raio/zona morta/quantização/envio na mudança), D-pad, A/B/X/Y, L/R, Start/Select | `ui/components/GamepadOverlay.kt` | `features/game/overlay/gamepad_overlay.dart` com `Listener` bruto (multitoque) | unidade de geometria + widget | 🔴 |
| Contornos finos, discretos parado, nítidos ao toque; opacidade/escala/canhoto | GamepadOverlay + settings | tokens do DESIGN.md aplicados | golden | 🔴 |
| Vibração (haptics) por toque | GamepadOverlay | ponte `hapticTick` (mantida no Kotlin) | widget | 🔴 |
| Layout editável do gamepad (elementos do perfil ativo) | `data/InputLayouts.kt` GamepadLayout | modelo via ponte (Pigeon structs) | JVM + unidade | 🔴 |
| Teclado virtual: layout padrão + editado, grupos, teclas→DIK | `InputLayouts.kt`, `VirtualKeyboardOverlay.kt` | `features/game/overlay/keyboard_overlay.dart` | unidade (layout→DIK) + widget | 🔴 |
| Teclado→gamepad: WASD=stick, setas=D-pad, IJKL=YXAB, Q/E=LR, Enter=Start, Esc=Select | `KeyboardAsGamepad.kt`, `KeyboardAsGamepadMapper.kt` | port Dart `keyboard_as_gamepad_mapper.dart` | unidade Dart (casos JVM) | 🔴 |
| Mouse por toque: trackpad/absoluto, sub-pixel, sensibilidade/aceleração, tap/duplo-toque arrasto, 2 dedos clique/scroll | `ui/components/TouchMouseEngine.kt`, `TouchMouseOverlay.kt` | port Dart `touch_mouse_engine.dart` (mesmos testes do JVM `TouchMouseEngineTest` — 14 casos) | unidade Dart + widget | 🔴 |
| Botões de mouse opcionais Esq/Dir | TouchMouseOverlay | idem | widget | 🔴 |
| Mouse via ponte: `nativeMouseMove/nativeMouse/nativeMouseButton/nativeMouseWheel` | AppViewModel send* | ponte `sendMouseMove/Abs/Button/Wheel` | unidade (chamadas registradas por ponte fake) | 🔴 |

## 14. Permissões, intents e sistema

| Item | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| MANAGE_EXTERNAL_STORAGE + pedido (`ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION`) com fallback detalhes | `GameFolder.ensureAllFilesAccess` | Kotlin mantido; chamado pela ponte | roteiro aparelho | 🔴 |
| Perguntar ao abrir quando pasta configurada sem acesso | AppViewModel init | init do host Kotlin | roteiro aparelho | 🔴 |
| SAF: escolher pasta (persistível), mapear URI→caminho POSIX, procurar exe fresco | `GameFolder.kt` | Kotlin mantido | JVM | 🔴 |
| VIBRATE (haptics) | manifest | mantido | — | 🔴 |
| Backup rules / data extraction / localeConfig / RTL | res/xml | mantidos no host novo | build | 🔴 |
| Ícone do launcher | mipmap | mantido (sem Compose) | build | 🔴 |

## 15. Preferências (DataStore `mdg_settings` — fonte única permanece no Kotlin)

| Chave | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| onboarding_done, theme_mode, dynamic_color, language_tag | SettingsRepository | leitura/escrita só via ponte | JVM `SettingsTest` | 🔴 |
| cpu_mode, fps_limit, resolution, show_fps | idem | idem | JVM | 🔴 |
| touch_controls, touch_opacity, touch_scale, left_handed, haptics, analog_sticks | idem | idem | JVM | 🔴 |
| control_mode, touch_mouse_*, left_stick_keys, keyboard_layout, gamepad_layout | idem | idem | JVM | 🔴 |
| game_folder_uri, last_exe, recent_folders, recent_games, favorites | idem | idem | JVM | 🔴 |
| custom_driver_path/name | idem | idem | JVM | 🔴 |
| control_profiles, active_control_profile_by_mode, control_profile_by_game | idem | idem | JVM | 🔴 |
| physical_gamepad_mapping, physical_gamepad_active_id | idem | idem | JVM | 🔴 |
| game_overrides, exe_overrides | idem | idem | JVM | 🔴 |
| Migração legado (SharedPreferences `mdg_emu_prefs`) e migração de chaves por jogo | `migrateLegacyIfNeeded`, `migrateGameKeysIfNeeded` | Kotlin mantido — usuário existente não perde nada | JVM | 🔴 |

## 16. Ponte JNI (contrato inalterado — símbolos dependem de pacote/classe)

| Função | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| nativeStart/Stop/Pause/Resume | `NativeBridge.kt` | mantido (Kotlin) | JVM smoke + aparelho | 🔴 |
| nativeSurfaceChanged/Destroyed | idem | mantido; chamado pelo PlatformView | roteiro aparelho | 🔴 |
| nativeSetFpsLimit/Resize/SetCpuMode/SetDriverPath/SetCmdlineArgs/SetAffinity/SetIsoWorkDir | idem | mantido via ponte | JVM | 🔴 |
| nativeGetConfig, nativeVersion, nativeLastError | idem | mantido | JVM | 🔴 |
| nativeInput/nativeAxis/nativeKey | idem | mantido; chamado pelo Dart via HostApi | unidade ponte | 🔴 |
| nativeMouse*/nativeMouseStatus | idem | mantido | unidade | 🔴 |
| nativeAudio* (start/stop/pause/resume/rate/needsPull/read/status) + dreno AudioTrack | idem, `GameSession` | mantido no Kotlin (fora do Flutter) | JVM | 🔴 |
| nativeGpuStatus/PresentStatus/CpuStatus/JitStatus/Stats/FrameTick | idem | mantido; loop 500ms → FlutterApi | unidade | 🔴 |

## 17. Erros e mensagens

| Item | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| Núcleo ausente / pasta perdida / falha ao iniciar / jogo encerrado | strings `game_*`, `error_*` | overlays Dart | golden | 🔴 |
| LogStore de diagnóstico (game/native/driver/settings/…) | LogStore | mantido; exportação About | widget | 🔴 |

## 18. Idioma e tema

| Item | Fonte | Equivalente | Teste | Status |
|---|---|---|---|---|
| pt-BR (padrão) + en | res/values, values-en | ARB `lib/l10n/app_pt.arb`, `app_en.arb` (gen_l10n) | unidade (delegação de plurais) | 🔴 |
| 4 modos de tema (sistema/claro/escuro/AMOLED) | ThemeMode | tokens Dart próprios com os 4 modos | golden claro/escuro | 🔴 |
| Cor dinâmica (Material You) | dynamicColor | ⚪ banida pelo design novo (DECISIONS.md ADR-100) | — | ⚪ |
