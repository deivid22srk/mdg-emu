# Matriz de configurações — UI → DataStore → ponte → núcleo

> Regra: só entra aqui o que tem caminho real até o núcleo e uma forma de
> verificação. Opção sem caminho = não existe na UI.
>
> Rodada 1 — commit `47d0d83` — CI verde `47405758532` (04/12/2026).

| Opção | Tela | Chave (DataStore) | Parâmetro no núcleo | Quando aplica | Como foi verificado |
|---|---|---|---|---|---|
| Modo de tema (sistema/claro/escuro/AMOLED) | Configurações → Aparência; onboarding | `theme_mode` | — (UI) | Na hora | `MdgTheme` escolhe `ColorScheme`; testado nas capturas de tela (claro/escuro/AMOLED) e no preview. |
| Cor dinâmica (Material You) | Configurações → Aparência; onboarding | `dynamic_color` | — (UI) | Na hora | `dynamicLight/DarkColorScheme` em API ≥ 31; switch desabilitado abaixo disso; fallback `SeedLight/SeedDark` + `expressiveLightColorScheme`. |
| Idioma do app | Configurações → Sistema | `language_tag` | — (UI) | Na hora (Activity recriada; estado no ViewModel) | `LocaleManager.setApplicationLocales` em API 33+; recursos `values` (pt-BR) e `values-en`. Abaixo de 33 a opção fica desabilitada. |
| Modo de CPU (interpretador/JIT) | Configurações → Desempenho; configurações por jogo; pausa | `cpu_mode` + `game_overrides` | `Machine::enable_jit(bool)` via `nativeSetCpuMode` | Ao iniciar o jogo (chip “Reiniciar”); a pausa agenda o próximo início | `nativeGetConfig()[0..1]` lê de volta pedido e efetivo. O JNI faz `machine.enable_jit(requested)` e publica `effective_cpu`; fallback automático se `machine.jit` for `None`. `LogStore` grava `requested=… effective=…`. |
| Limite do laço | Configurações → Desempenho; por jogo; pausa | `fps_limit` | `STATE.fps_limit` + throttle em `run_game` | Na hora | `nativeGetConfig()[4]` lê de volta. O loop mede cada fatia de 5M instruções e dorme o restante do orçamento (`1/fps`). **Não é FPS de vídeo**: a apresentação Android ainda não existe; a UI diz isso. |
| Resolução interna | Configurações → Vídeo; por jogo; pausa | `resolution` | `Machine::display = (w,h)` antes de `load_pe` | Ao iniciar o jogo | `nativeGetConfig()[2..3]` lê de volta; `Machine::display` é usado por `CreateDevice`/backbuffer do D3D8. NATIVE usa o tamanho real da SurfaceView. |
| Escala dos controles touch | Configurações → Controles; por jogo | `touch_scale` + override | — (UI) | Na hora | O overlay multiplica o tamanho dos botões; preview em `ControlsScreen`. |
| Opacidade dos controles touch | Configurações → Controles; por jogo | `touch_opacity` | — (UI) | Na hora | O overlay aplica alpha; preview em `ControlsScreen`. |
| Layout canhoto (troca D-pad/A-B-X-Y) | Configurações → Controles | `left_handed` | — (UI) | Na hora | O overlay troca os lados; preview em `ControlsScreen`. |
| Vibração ao tocar | Configurações → Controles | `haptics` | — (UI) | Na hora | `LocalHapticFeedback.performHapticFeedback` condicionado ao switch. |
| Mostrar FPS/estatísticas | Configurações → Controles; pausa | `show_fps` | leitura de `NativeBridge.nativeStats()` | Na hora | Chip de estatísticas aparece/some; valores reais do JNI (instruções/quadros/modo). |
| Controles touch ligados | Configurações → Controles; pausa | `touch_controls` | — (UI) | Na hora | Overlay visível/some. **Limitação**: `nativeInput` no JNI ainda é no-op; o mapeamento para o guest está em desenvolvimento. A opção é de UI e não promete chegar ao guest. |
| Modo de controle (gamepad/teclado/teclado→pad/mouse por toque) | Controles; drawer do jogo; por jogo | `control_mode` + override | — (UI escolhe o overlay) + `nativeMouse*` no modo mouse | Na hora (troca no drawer vale ao vivo, sem reiniciar) | O overlay troca com o jogo aberto; no modo mouse a tela inteira é a superfície (nenhuma view invisiva). Entrega ao guest provada por `emu-core/tests/touch_mouse.rs` e `EMU_MOUSE_TRACE`. |
| Mouse por toque: modo (trackpad/absoluto) | Controles; drawer | `touch_mouse_mode` | `nativeMouseMove` (relativo) / `nativeMouse` (absoluto) | Na hora | O engine troca o caminho; mapeamento letterbox testado em `TouchMouseEngineTest`. |
| Mouse por toque: sensibilidade | Controles; drawer | `touch_mouse_sensitivity` | multiplicador no Kotlin antes do `nativeMouseMove` | Na hora | `TouchMouseEngineTest.sensibilidade_multiplica_o_delta`. |
| Mouse por toque: aceleração | Controles; drawer | `touch_mouse_acceleration` | ganho por velocidade do próprio evento (sem suavização) | Na hora | `TouchMouseEngineTest.aceleracao_ganha_velocidade_sem_atraso`. |
| Mouse por toque: botões na tela | Controles; drawer | `touch_mouse_buttons` | `nativeMouseButton` (0/1) | Na hora | Botões 48dp aparecem/somem; segurar/soltar chega ao guest como botão DI + `GetKeyState`. |
| Pasta do jogo | Onboarding; Biblioteca; Pastas | `game_folder_uri` (migra de `SharedPreferences`) | `GameScanner`/SAF (biblioteca) | Ao escolher | Lista varrida; URI persistida com permissão durável. A pasta atual e as recentes aparecem em Pastas. |
| Pastas recentes | Pastas | `recent_folders` | — (UI) | Ao escolher | Lista atualizada e persistida; “Em uso” na pasta atual. |
| Favoritos | Biblioteca; Detalhes | `favorites` | — (UI) | Na hora | Filtro “Favoritos”, coração no detalhe e selo no card; persistido. |
| Jogos recentes | Biblioteca | `recent_games` | — (UI) | Ao iniciar | Carrossel “Jogados recentemente”; persistido (máx. 12). |
| Overrides por jogo | Detalhes → Configurações do jogo | `game_overrides` (JSON) | combina com globais antes de iniciar | Ao iniciar | `EffectiveSettings` testado em unidade (`SettingsTest`); resumo “Efetivo: CPU … · …” na tela. |
| Exportar/copiar logs | Sobre | — (memória + SAF CreateDocument) | logs do app + `nativeVersion`/`nativeGetConfig` | Na hora | Arquivo `.txt` criado pelo SAF; conteúdo inclui eventos reais da sessão (pasta, configuração, início/erro). |
| Restaurar padrões | Configurações → Avançado | limpa as chaves de comportamento | — | Na hora | `resetBehaviorToDefaults`; teste unitário cobre os defaults. Preserva pasta, favoritos e recentes. |

## Notas de honestidade

1. **Renderização Android**: o núcleo ainda não cria swapchain Android nem
   apresenta quadros; a `SurfaceView` é entregue ao JNI, mas a imagem pode
   ficar preta. A UI mostra estado de erro/preparação e não finge que há
   vídeo. O backend de vídeo é Fase 2 (M14).
2. **Início a partir do SAF**: o JNI recebe o caminho relativo ao `.exe`, mas
   o núcleo ainda não abre a tree URI do SAF. Sem um caminho real acessível
   (ou backend de arquivos), o `nativeStart` retorna falha e a UI mostra o
   estado de erro — não é um crash. O backend Android de arquivos/GPU/input é
   trabalho do núcleo, registrado em `00-reconhecimento.md`.
3. **Input**: mouse por toque chega ao guest de verdade (mensagens de
   janela + DirectInput, provado por testes de integração do núcleo e por
   roteiro no `emu-cli`); botões/eixos de gamepad chegam ao estado
   compartilhado (`emu-input`) e são lidos pelo DirectInput do guest — o
   que ainda falta é o mapeamento joystick↔ação de cada jogo (M14).
   A entrega do mouse no aparelho depende da sessão de jogo estar viva;
   os testes cobrem o caminho até o guest, não a tela do celular.
4. **Save states**: `emu-state` é esqueleto; a tela “Estados salvos” é um
   estado vazio honesto, sem botão que finge salvar.
5. **Áudio**: DirectSound HLE existe, mas os buffers são mudos; não há opção
   de volume/mudo.
6. **FPS**: o limitador controla o laço de emulação, não a apresentação de
   vídeo. O rótulo e o texto de apoio dizem isso explicitamente.

## Evidências da rodada 1

- CI `47405758532` (commit `47d0d83`): `lintDebug`, `testDebugUnitTest`,
  `assembleDebug`, `assembleRelease` verdes; APK release assinado com 2,6 MB e
  `lib/arm64-v8a/libemu.so` de 625.656 bytes.
- Testes unitários: `SettingsTest` (defaults, merge global/override,
  resolução nativa/fixa, wire do CPU, round-trip de ids).
- Capturas de tela via `adb exec-out screencap` e uiautomator nas telas de
  onboarding, biblioteca, detalhes, configurações, controles, pastas e sobre;
  sem crash/ANR no `logcat` durante a navegação.
- Logs de configuração: `GameSession` grava
  `start path=… cpu=… fps=… display=…` e
  `readback requested=… effective=… display=… fps=… jitSupported=…`.
