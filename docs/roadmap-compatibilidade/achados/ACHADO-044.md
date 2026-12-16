# ACHADO-044: DirectInput — semântica fina (poll não cobre devices não lidos, leniência de Acquire, re-parse de env e DIJOYSTATE2 incompleto)

**Categoria:** Entrada
**Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** P
**Áreas de impacto:** compatibilidade / performance
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

O HLE de DirectInput (`idirect_input_device8` em `crates/emu-core/src/d3d8.rs`, handler em `d3d8.rs:3631`) é leniente de propósito: entende o estado por **tamanho** (256 B teclado DIK, 20 B `DIMOUSESTATE2`, 272 B `DIJOYSTATE2`), não pelo GUID — os slots do manager estão cruzados nos jogos reais. A infraestrutura de entrada (`emu-input`, 1016 linhas) é completa para o que os jogos-alvo usam: fila de bordas de mouse (teto 4096), ponte gamepad→teclado (`PAD_TO_KEY`), analógico esquerdo→setas com histerese, `EMU_KEYS`/`EMU_PAD`/`EMU_MOUSE`/`EMU_AUTOENTER`. A questão aqui não é funcionalidade ausente nos três jogos validados, mas desvios finos de semântica que mordem a próxima leva de jogos.

## Estado atual no código

- **Poll proativo só cobre devices "armados" (INP-01):** `di_poll_buffered_devices` itera apenas as chaves já presentes em `DI_BUFFERS` (`d3d8.rs:2961-2972`); a entrada de um device nasce por `or_insert_with` em `di_collect_buffered_from_state` (`d3d8.rs:2730`), e `di_collect_buffered` retorna cedo sem formato armado (`d3d8.rs:2844-2863`). O poll roda no loop principal a cada 65536 insn (`emu-core/src/lib.rs:5123-5125`). Um jogo que faz `Acquire` + `SetEventNotification` + `WaitForSingleObject` **antes de qualquer leitura** nunca tem seu evento sinalizado (o evento só sinaliza após a 1ª coleta). Nota honesta dos relatórios: o problema documentado do Batman é o INVERSO (o jogo nunca chama nada — gate interno `[global+8]+0x84`, não é lacuna do HLE).
- **GetDeviceState/GetDeviceData/Acquire lenientes (INP-02):** `Acquire`/`Unacquire` só mantêm `ACQUIRED_DEVS` (`d3d8.rs:3697-3707`); `GetDeviceState` entrega sem `Acquire` — comentário explícito "NÃO exige o flag — é leniente" (`d3d8.rs:3708-3777`); `GetDeviceData` idem, com a justificativa "engines leem antes de adquirir" (`d3d8.rs:3778-3785`). No Wine/Windows real, ler sem `Acquire` devolve `DIERR_NOTACQUIRED`. É desvio deliberado e documentado (Madagascar lê antes de adquirir), não bug.
- **EMU_PAD/EMU_MOUSE re-parseados por leitura (INP-03):** `emu_pad()` lê/parseia `EMU_PAD` a cada `joy_state_bytes()` ("sem cache…", `crates/emu-input/src/lib.rs:244-246`); `emu_mouse()` idem (`lib.rs:309-311`); só `emu_keys` é cacheado com `OnceLock` (`lib.rs:168-178`). Cada `GetDeviceState` (até ~400 leituras/s no Madagascar) faz 1-2 `std::env::var` + parse no desktop.
- **DIJOYSTATE2 sem gatilhos analógicos/Z/Rz/sliders (INP-04):** `joy_state_bytes` entrega lZ/lRz=0, sliders=0, lVX..=0 (`crates/emu-input/src/lib.rs:590-638`); no Android, `AXIS_LTRIGGER/RTRIGGER` físicos viram SHOULDER digital com limiar >0.5 (`MainActivity.kt:283-286`).

## O que está errado / faltando e por quê

No DirectInput real, o evento de notificação é sinalizado pela infraestrutura do sistema independentemente de o jogo ler o estado — aqui a coleta é lazy (chaveada por `GetDeviceState`/`GetDeviceData`) e o poll proativo não atravessa device que ainda não foi lido uma vez; padrões notification-driven de primeira leitura (threads de input dedicadas, comuns em engines da época) ficam esperando para sempre. A leniência de `Acquire` é uma escolha provada e deve ser mantida por padrão, mas jogos que usam o retorno de leitura como gate de fluxo se comportam diferente do Windows. O custo do re-parse de env é pequeno mas vive no caminho quente de cada poll (headless/validação). E jogos que mapeiam acelerador/freio em lZ/lRz recebem zero nos eixos.

## Passo a passo de implementação

1. **Pré-armar o device no `SetEventNotification`:** criar a entrada em `DI_BUFFERS` (mesma via `or_insert_with`) e resolver o formato default pelo tipo do device, para o poll proativo cobri-lo desde a 1ª iteração do loop (`d3d8.rs:2961-2972` não precisa mudar).
2. **Estrita opcional:** flag por-jogo/ambiente `EMU_DI_STRICT=1` que faz `GetDeviceState`/`GetDeviceData` devolver `DIERR_NOTACQUIRED` quando o device não está em `ACQUIRED_DEVS`; default permanece leniente (não mudar o comportamento validado nos jogos-alvo).
3. **Cache com TTL curto para `EMU_PAD`/`EMU_MOUSE`:** parse uma vez por fatia de execução (ou invalidação por variável de controle), preservando a capacidade de ligar/desligar env em testes.
4. **Gatilhos analógicos:** mapear `AXIS_LTRIGGER/RTRIGGER` do Android para lZ/lRz do `DIJOYSTATE2` (escala ±1000 como os eixos existentes) e expor gatilhos no editor de layout; sliders continuam 0 até existir hardware que os produza.

## Dependências

- Item 1 depende apenas do estado COM existente (`DI_BUFFERS`, `DI_DATA_FORMATS`, `DI_ACTION_REMAP`).
- Item 2 deve ser coordenado com o ACHADO-048 (regressão de `emu-input` já aberta) para não misturar mudanças de semântica com correção da flake.
- Item 4 toca a UI Kotlin (editor de controles) — espaço do app, não do núcleo.

## Critérios de aceite

- Teste novo: `Acquire` + `SetEventNotification` + wait sem nenhuma leitura prévia → evento sinaliza no próximo poll (emulando o padrão notification-driven).
- `EMU_DI_STRICT=1` faz `GetDeviceState` sem `Acquire` devolver `DIERR_NOTACQUIRED`; sem a variável, comportamento atual inalterado.
- `rg "emu_pad" crates/emu-input/src/lib.rs` mostra leitura única de env por fatia (cache), com teste de invalidação.
- `DIJOYSTATE2` entregue a um guest reflete lZ/lRz do gatilho físico do Android (teto ±1000, POV em centésimos de grau preservado).

## Como testar

- `cargo test -p emu-core --test dinput_buffered -- --test-threads=1` e `--test dinput_delivery` (suítes exigem ordem serial, comentário no cabeçalho dos arquivos), `--test dinput_mouse_edges`, `--test dinput_action_map`, `--test directinput`, `--test directinput_state`.
- Novo teste `crates/emu-core/tests/dinput_notification_first_read.rs` para o item 1.
- Testes inline do `emu-input` (`cargo test -p emu-input --lib`) — nota: `mouse_state_bytes_is_dimousestate2_and_consumes_deltas` é flaky hoje (ACHADO-048).
- Run headless com `EMU_PAD="A,H1=9000" emu run ...` e conferir nos traços (`EMU_DI_STATS=1`) que o estado chega ao `GetDeviceState` sem re-parse por chamada.

## Riscos e armadilhas

- Pré-armar o device no `SetEventNotification` pode mudar contagens de eventos em suítes existentes (rodar as de DInput antes/depois).
- `EMU_DI_STRICT` mal implementado pode quebrar o Madagascar (que lê antes de adquirir) se virar default — a flag é explicitamente opt-in.
- Cache de env precisa de invalidação para os testes que setam `EMU_PAD` em runtime (decisão deliberada atual: sem corrida).
- Não prometer rumble/força: os stubs de force-feedback são honestos (`d3d8.rs:3956-4040`) e devem continuar.

## Referências

- MSDN `IDirectInputDevice8::SetEventNotification` ("the event is set when new data arrives").
- Wine `dlls/dinput/device.c` (DIERR_NOTACQUIRED em leitura sem acquire).
- Microsoft DirectInput `DIJOYSTATE2` (campos lZ/lRz/rglSlider).

## Fontes internas

- `/home/z/my-project/analysis/investigador-audio-input-state-android.md` — INP-01..INP-04.
- `/home/z/my-project/analysis/critico-video-audio.md` — veredito CONFIRMADO dos 4 itens.
- `/home/z/my-project/analysis/critico-rodada3-final.md` e `critico-rodada4-final.md` — veredito final do corpus.
