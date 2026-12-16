# ACHADO-034: Mensagens e timers — fila global única (não por thread), filtros de Peek/Get ignorados, GetMessage vazio devolve WM_NULL sintético, WM_TIMER nunca gerado (SetTimer só devolve id), DialogBoxParamA auto-pressiona IDOK sem parse de DLGTEMPLATE

**Categoria:** Win32
**Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** G
**Áreas de impacto:** compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

- About Messages and Message Queues (MSDN): **cada thread** tem sua própria fila; `PostMessage(hwnd)` entrega na fila da thread dona da janela; `GetMessage` **bloqueia** até chegar mensagem que passe no filtro `[wMsgFilterMin, wMsgFilterMax]`.
- `SetTimer`/`WM_TIMER` (MSDN): a cada `uElapse` o sistema posta/despacha `WM_TIMER` (baixa prioridade, coalesced) na fila da thread; `KillTimer` cancela.
- `DialogBoxParam` (MSDN): cria os controles do `DLGTEMPLATE`, roda loop modal e só termina com `EndDialog` — nunca "responde sozinho".

## Estado atual no código

- **Fila global única:** `Machine.msg_queue: VecDeque<(u32,u32,u32,u32)>` em `crates/emu-core/src/lib.rs:3073`; `post_msg`/`pop_msg` (`crates/emu-core/src/lib.rs:7704-7718`) sem noção de thread — não há roteamento hwnd→thread dona.
- **Filtros ignorados:** comentário em `crates/emu-win32-ui/src/lib.rs:3136-3137`: "Os filtros wMsgFilterMin/Max continuam ignorados, como antes" (aplicável a `peek_message_a` e `get_message_a`).
- **GetMessage vazio:** `get_message_a` (`crates/emu-win32-ui/src/lib.rs:3154-3177`) com fila vazia escreve `WM_NULL` sintético na struct do guest + `request_yield()` — o bloqueio real foi substituído por cedência de vez. `WM_QUIT` está tratado (devolve 0).
- **WM_TIMER nunca gerado:** `set_timer` (`crates/emu-win32-ui/src/lib.rs:2543-2553`) só devolve `nIDEvent` (ou id sintético via `NEXT_TIMER_ID`) — nada é agendado; `KillTimer` registrado como `ret_one` (`crates/emu-win32-ui/src/lib.rs:3372`). `rg WM_TIMER|0x0113` → única ocorrência é o comentário do pump em `crates/emu-core/src/lib.rs:2912-2917`: "O Madagascar depende de um pump de eventos do Windows (WM_TIMER) que o HLE não entrega". Não existe fila de timers do user32; o workaround de diagnóstico é `EMU_PUMP` (injeção de chamadas guest por contador de instruções).
- **DialogBoxParamA auto-IDOK:** `dialog_box_param_a` (`crates/emu-win32-ui/src/lib.rs:1808-1819`) chama o proc com `WM_INITDIALOG` e depois `WM_COMMAND/IDOK` simulado, devolvendo `dialog_result().unwrap_or(IDOK)`; `create_dialog_param_a` (`1821-1829+`) cria sem simular clique; `SendDlgItemMessageA` (`1856+`) tem estado real por (hDlg,id) para combo/botão/edit — mas os controles só "nascem" quando o proc consulta: **não há parse de DLGTEMPLATE**.

## O que está errado / faltando e por quê

1. Fila global: a thread de input do Batman (bombeia `PeekMessageA` — STATUS.md:277-298) pode consumir mensagens destinadas à main thread; Madagascar/Antz multi-thread com pump sofrem o mesmo cruzamento.
2. Filtros ignorados: jogos que filtram (ex.: só `WM_TIMER`, ou excluir input do drain de load) recebem tudo — loops especializados processam mensagens que nunca pediram.
3. `WM_NULL` sintético: um `GetMessage` que deveria bloquear devolve mensagem falsa; código que testa `msg != WM_NULL` como condição de continuidade se comporta errado (o `request_yield` mantém o loop vivo, mas a semântica é outra).
4. `WM_TIMER` inexistente: loops de jogo/animação driven por timer não recebem ticks (Madagascar — comentário do próprio código); `KillTimer` não tem nada para cancelar. O relógio virtual e `timeSetEvent` (winmm → `fire_due_timers`) funcionam, mas o caminho de mensagem do user32 está vazio.
5. Diálogo modal auto-respondido com IDOK: o caso Antz (diálogo 101) funciona **porque** o auto-OK é o desejado; um diálogo que espera escolha real (idioma, confirmação) é respondido automaticamente — erros fatais silenciados (mesma classe do `MessageBoxA` auto-responder apontado pelo Crítico).

## Passo a passo de implementação

1. **Fila por thread:** mover a fila para `ThreadCtx` (ou mapa hwnd→thread dona mantido em `Machine`); `post_msg` roteia pela dona da janela; `pop_msg`/`peek_message_a`/`get_message_a` só leem a fila da thread corrente.
2. **Filtros:** aplicar `[wMsgFilterMin, wMsgFilterMax]` em `PeekMessageA/W` e `GetMessageA/W` (inclusive `WM_QUIT`, que ignora filtros no Windows real — preservar esse detalhe).
3. **GetMessage bloqueante:** em vez de `WM_NULL`+yield, usar `block_current_thread_timeout` até a fila não ficar vazia (deadline INFINITE; o anti-deadlock do escalonador continua como rede de segurança).
4. **Fila de timers do user32:** registrar em `Machine` `(hwnd, id, elapse, next_deadline)`; drenar no loop `run()` analogamente a `fire_due_timers`, postando `WM_TIMER` na fila da thread dona do hwnd; `KillTimer` remove; coalescing (não acumular múltiplos `WM_TIMER` pendentes por (hwnd,id)).
5. **DLGTEMPLATE:** parsear `DLGTEMPLATE`/`DLGITEMTEMPLATE` do recurso do PE (o walk de recursos já existe — `crates/emu-win32-core/src/lib.rs:966-1160`), criar os controles com estado no `SendDlgItemMessageA`, entregar comandos por fila; mover o auto-IDOK para trás de env de teste (ex.: `EMU_DIALOG_AUTOOK`), mantendo o comportamento Antz via flag de compatibilidade.

## Dependências

- ACHADO-031 (`MsgWaitForMultipleObjects` monitora a fila — ganha precisão com fila por thread).
- ACHADO-032 (identidade de thread para rotear por dona).
- ACHADO-033 (bloqueio real de `GetMessage` usa o mesmo mecanismo de wait/anti-deadlock).

## Critérios de aceite

- `cargo test -p emu-core` + `cargo test -p emu-win32-ui`: (a) mensagem postada para hwnd de thread A não é consumida por `GetMessage` da thread B; (b) `GetMessage(msg, 0, WM_TIMER, WM_TIMER)` com fila `[WM_PAINT, WM_TIMER]` devolve só o `WM_TIMER` (e o `WM_PAINT` continua na fila); (c) fila vazia → `GetMessage` bloqueia (não devolve `WM_NULL`) até `PostMessageA` de outra thread.
- `SetTimer(hwnd, 1, 100, NULL)` → `WM_TIMER` chega à fila após ~100 ms do relógio virtual (coalesced: no máx. 1 pendente por (hwnd,id)); `KillTimer` para de entregar.
- `DialogBoxParamA` de um PE com `DLGTEMPLATE` real cria os controles e **não** devolve até `EndDialog`; com `EMU_DIALOG_AUTOOK` o comportamento Antz é preservado.
- Madagascar: o drain de load deixa de depender de `EMU_PUMP` (o comentário `emu-core:2912-2917` pode ser resolvido pelo caminho real de `WM_TIMER`).

## Como testar

- Suite existente: `cargo test -p emu-core` (estende `crates/emu-core/tests/msg_queue.rs`) e `cargo test -p emu-win32-ui` (estende `win32_ui.rs`).
- Cenário sintético 1 (roteamento): machine com 2 threads e 2 janelas; postar em hwnd da thread B; thread A roda `GetMessage` 10× sem receber.
- Cenário sintético 2 (timer): `SetTimer` com elapse curto, avançar relógio virtual, verificar chegada de `WM_TIMER` filtrado por `wMsgFilterMin/Max`.
- Cenário sintético 3 (dialog): PE de teste com recurso `DLGTEMPLATE` contendo um botão e um edit; `DialogBoxParamA` deve aguardar `EndDialog`.
- Regressão: Batman (thread de input que bombeia PeekMessage — STATUS.md:277-298) e Antz (menu por mensagens) — boot com `EMU_TRACE`.

## Riscos e armadilhas

- O `GetMessage` bloqueante + fila por thread pode revelar jogos que **dependem** da fila global (uma thread postando para si mesma); instrumentar com `EMU_TRACE` antes de trocar o roteamento.
- O auto-IDOK é hoje requisito do fluxo Antz; removê-lo sem flag quebra o boot — introduzir env de compatibilidade e migrar caso a caso.
- `WM_TIMER` coalescing: se acumular, loops de animação disparam atrás (storm de timers) — replicar o comportamento de baixa prioridade do Windows (só entrega quando a fila está vazia).
- Não perder o tratamento `WM_QUIT` do `get_message_a` atual (devolve 0 — sinal de fim do loop no Win32 real).

## Referências

- MSDN `GetMessage`, `PeekMessage`, `SetTimer`, `KillTimer`, `WM_TIMER`, `DialogBoxParam`, About Messages and Message Queues, About Dialog Boxes (DLGTEMPLATE).

## Fontes internas

- `analysis/investigador-win32.md` — ACHADO-W32-05, W32-10, W32-22.
- `analysis/critico-win32.md` — vereditos W32-05/10/22 (CONFIRMADO) + Omissão 9 (classe do auto-responder).
- Código: `crates/emu-core/src/lib.rs:2912-2917, 3073, 7704-7718`; `crates/emu-win32-ui/src/lib.rs:1808-1819, 1821-1829, 1856+, 2543-2553, 3136-3137, 3154-3177, 3372`.
