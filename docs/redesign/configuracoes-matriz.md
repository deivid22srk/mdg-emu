# Matriz de configurações — UI → DataStore → ponte → núcleo

> Regra: só entra aqui o que tem caminho real até o núcleo e uma forma de
> verificação. Opção sem caminho = não existe na UI.
>
> Atualizado na rodada 1 (04/12/2026).

| Opção | Tela | Chave (DataStore) | Parâmetro no núcleo | Quando aplica | Como foi verificado |
|---|---|---|---|---|---|
| Modo de tema (sistema/claro/escuro/AMOLED) | Configurações → Aparência; onboarding | `theme_mode` | — (UI) | Na hora | Composição do `ColorScheme` em `MdgTheme`; estado observável no `@Preview` e na tela. |
| Cor dinâmica (Material You) | Configurações → Aparência | `dynamic_color` | — (UI) | Na hora | `dynamicLightColorScheme`/`dynamicDarkColorScheme` em API ≥ 31; fallback estático em API < 31 (teste de unidade da seleção de esquema). |
| Idioma do app | Configurações → Sistema | `language_tag` | — (UI) | Na hora (recria a Activity via AppCompat locales? ver nota) | `LocaleManager.setApplicationLocales` em API 33+; recurso `values-en`. |
| Modo de CPU (interpretador/JIT) | Configurações → Desempenho; configurações por jogo; pausa | `cpu_mode` + override `game_overrides` | `Machine::enable_jit(bool)` via `NativeBridge.nativeSetCpuMode` | Ao iniciar o jogo (chip “Aplica ao reiniciar”); pausa permite trocar para a próxima execução | `nativeGetConfig()[0..1]` lê de volta o pedido e o efetivo; se o JIT não puder ser habilitado, o efetivo é 0 (fallback). Log `CPU: requested=… effective=…`. |
| Limite do laço de emulação | Configurações → Desempenho; por jogo; pausa | `fps_limit` | `STATE.fps_limit` + throttle no loop JNI | Na hora, se o jogo estiver rodando | `nativeGetConfig()[4]` lê o valor; o loop mede o tempo de cada fatia e dorme o restante. Log do valor aplicado. **Não é FPS de vídeo** (não há apresentação Android). |
| Resolução interna | Configurações → Vídeo; por jogo; pausa | `resolution` | `Machine::display = (w,h)` antes de `load_pe` | Ao iniciar o jogo | `nativeGetConfig()[2..3]` lê de volta; `machine.display` alimenta `CreateDevice`/backbuffer do D3D8. |
| Escala dos controles touch | Configurações → Controles; por jogo | `touch_scale` + override | — (UI) | Na hora | O overlay multiplica o tamanho dos botões; preview na tela de controles. |
| Opacidade dos controles touch | Configurações → Controles; por jogo | `touch_opacity` | — (UI) | Na hora | O overlay aplica alpha; preview na tela. |
| Layout canhoto (troca D-pad/A-B-X-Y) | Configurações → Controles | `left_handed` | — (UI) | Na hora | O overlay troca os lados; preview. |
| Vibração ao tocar | Configurações → Controles | `haptics` | — (UI) | Na hora | `LocalHapticFeedback.performHapticFeedback` condicionado ao switch. |
| Mostrar FPS/estatísticas | Configurações → Controles; pausa | `show_fps` | leitura de `NativeBridge.nativeStats()` | Na hora | Chip de estatísticas aparece/some; valores reais do JNI. |
| Controles touch ligados | Configurações → Controles; pausa | `touch_controls` | — (UI; o input ainda não chega ao guest) | Na hora | Overlay visível/some. **Limitação registrada**: `nativeInput` é no-op no núcleo atual. |
| Gamepad físico | Configurações → Controles | `gamepad_enabled` | `NativeBridge.nativeInput` | Na hora | `onKeyDown`/`onGenericMotionEvent` só encaminham se ligado; **limitação**: `nativeInput` no-op no núcleo atual. |
| Pasta do jogo | Onboarding; Biblioteca; Pastas | `game_folder_uri` (migra de `SharedPreferences`) | `GameScanner`/SAF (biblioteca) | Ao escolher | A lista é varrida de novo; URI persistida com permissão durável. |
| Pastas recentes | Pastas | `recent_folders` | — (UI) | Ao escolher | Lista atualizada e persistida. |
| Favoritos | Biblioteca; Detalhes | `favorites` | — (UI) | Na hora | Filtro “Favoritos” e coração no detalhe; persistido. |
| Jogos recentes | Biblioteca | `recent_games` | — (UI) | Ao iniciar | Carrossel “Recentes”; persistido. |
| Overrides por jogo | Detalhes → Configurações do jogo | `game_overrides` (JSON) | combina com globais antes de iniciar | Ao iniciar | `EffectiveSettings` testado em unidade; resumo na tela de detalhes. |
| Exportar logs | Sobre | — (memória + SAF CreateDocument) | logs do app + `nativeVersion`/`nativeGetConfig` | Na hora | Arquivo `.txt` criado pelo SAF; conteúdo inclui eventos reais da sessão. |
| Restaurar padrões | Configurações | limpa as chaves | — | Na hora | DataStore volta aos defaults; teste de unidade. |

## Notas de honestidade

1. **Renderização Android**: o núcleo ainda não cria swapchain Android nem
   apresenta quadros; a `SurfaceView` é entregue ao JNI, mas a imagem pode
   ficar preta. A UI mostra estado de erro/limitação e não finge que há vídeo.
2. **Input**: `nativeInput` no JNI é no-op; os controles touch e o gamepad são
   UI real, mas ainda não movem o guest. A tela “Controles” e a matriz
   registram isso; nenhuma opção promete input que não existe.
3. **Save states**: `emu-state` é esqueleto; a tela “Estados salvos” é um
   estado vazio honesto, sem botão que finge salvar.
4. **Áudio**: DirectSound HLE existe, mas os buffers são mudos; não há opção
   de volume/mudo.
5. **FPS**: o limitador controla o laço de emulação, não a apresentação de
   vídeo (que ainda não existe). O rótulo e o texto de apoio dizem isso.
