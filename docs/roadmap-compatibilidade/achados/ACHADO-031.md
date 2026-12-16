# ACHADO-031: WaitForMultipleObjects não existe no master e MsgWaitForMultipleObjects é stub Ok(0) — o padrão wait+pump de mensagens de jogos 2000-2006 quebra

**Categoria:** Win32
**Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** M
**Áreas de impacto:** compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

- `WaitForMultipleObjects` (MSDN): bloqueia a thread até que **um** (`bWaitAll=FALSE`) ou **todos** (`bWaitAll=TRUE`) os handles do array sinalizem, ou até o timeout vencer. Retornos: `WAIT_OBJECT_0+i`, `WAIT_TIMEOUT`, `WAIT_FAILED`, `WAIT_ABANDONED_0+i`. É a API canônica do padrão "esperar worker thread OU stop_event" dos engines da era 2000-2006 (MSS/RenderWare, loaders de streaming de áudio).
- `MsgWaitForMultipleObjects` (MSDN): mesmo contrato, acrescentando o retorno `WAIT_OBJECT_0+nCount` quando chega à fila do thread uma mensagem que casa com `dwWakeMask` (ex.: `QS_ALLINPUT`). É a base do padrão "wait + pump messages": a thread de loading espera o worker e, enquanto isso, bombeia mensagens para não congelar a UI.

## Estado atual no código

- Busca global em `crates/**` no master (`3e57071`): **nenhum** handler HLE `WaitForMultipleObjects`. As únicas ocorrências da string são o array de diagnóstico de needles em `crates/emu-core/src/lib.rs:6614` (dentro do bloco de contagem de waits para o trace de perfil) e o stub `msg_wait_for_multiple_objects` em `crates/emu-win32-ui/src/lib.rs:4084-4087`.
- `crates/emu-win32-ui/src/lib.rs:4084-4087`:
  ```rust
  fn msg_wait_for_multiple_objects(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
      // MsgWaitForMultipleObjects: sinaliza objeto + mensagem prontos.
      Ok(0) // WAIT_OBJECT_0
  }
  ```
  Ignora os 5 argumentos (`nCount`, `pHandles`, `fWaitAll`, `dwMilliseconds`, `dwWakeMask`).
- A implementação de WFMO existe **apenas** na branch remota não mergeada `origin/fix/madagascar-audio-wfmo`, commit `3b97238` ("fix(hle): WaitForMultipleObjects + cap do buffer de audio (Madagascar)"), cuja mensagem diz que sem ela o Madagascar parava no boot com "import não implementado". `git branch --contains 3b97238` → somente `remotes/origin/fix/madagascar-audio-wfmo`; `git merge-base --is-ancestor 3b97238 master` → **não** contém.
- Caminho de falha no master: `call_hle` (`crates/emu-core/src/lib.rs:6275-6282`) → `EmuError::UnimplementedImport` na primeira chamada.

## O que está errado / faltando e por quê

1. `WaitForMultipleObjects` ausente no master: qualquer jogo que a importe aborta o run no boot (caso Madagascar). Jogos que esperam múltiplos handles (thread + evento de parada) têm o mesmo destino.
2. `MsgWaitForMultipleObjects` devolve sempre `WAIT_OBJECT_0` sem consumir mensagem nem testar objetos: um jogo que faz `MsgWaitForMultipleObjects(... QS_ALLINPUT ...)` + `PeekMessageA` nunca bloqueia (spin quente) e, pior, lê `WAIT_OBJECT_0` como "objeto 0 sinalizado" sem que o objeto tenha sinalizado — estado de sincronização falso.
3. O fix existe e está pronto numa branch, mas não está no master — o master continua quebrado para o cenário que motivou a branch.

## Passo a passo de implementação

1. Merge de `origin/fix/madagascar-audio-wfmo` (commit `3b97238`) ou reimplementação equivalente no master: handler `wait_for_multiple_objects` em `emu-win32-core` com `bWaitAll`, mapeamento `WAIT_OBJECT_0..n-1` / `WAIT_TIMEOUT` / `WAIT_FAILED`, e deadline única para o conjunto de handles (reusar `block_current_thread_timeout` e `expire_due_deadlines` de `emu-core`).
2. Reusar os primitivos que já existem: `thread_state` (espera por thread terminada), `try_acquire_sync`/`sync_count` (semáforo/mutex/evento) — o mesmo caminho de `wait_for_single_object` (`crates/emu-win32-core/src/lib.rs:3043-3104`).
3. Implementar `msg_wait_for_multiple_objects` com semântica real: se `dwWakeMask` inclui input e a fila do thread não está vazia → `WAIT_OBJECT_0+nCount` (sem consumir a mensagem — quem consome é o `Peek`/`Get`); senão testar handles como no item 1 e bloquear com deadline composta (fila + objetos). Enquanto a fila for global única (ACHADO-034), monitorar `msg_queue` não vazia como aproximação.
4. Suportar `WAIT_ABANDONED_0+i` quando o dono do mutex morreu (depende de ACHADO-033).
5. Registrar ambos os handlers nos módulos kernel32 (WFMO) e user32 (MWMO) com contagem correta de argumentos.

## Dependências

- ACHADO-033 (semântica de sync: dono de mutex, `WAIT_ABANDONED`, consumo de semáforo) para retornos corretos.
- ACHADO-034 (fila de mensagens por thread) para o `dwWakeMask`/`WAIT_OBJECT_0+nCount` sem falsos positivos.
- Decisão de merge da branch `fix/madagascar-audio-wfmo` (revisar o cap de buffer de áudio que vem junto no commit).

## Critérios de aceite

- Jogo (ou PE sintético) que importa `WaitForMultipleObjects` não recebe mais `UnimplementedImport`: `cargo test -p emu-core` com novo teste em `crates/emu-core/tests/win32_threads.rs` cobrindo `bWaitAll=FALSE` (um de dois eventos sinaliza → `WAIT_OBJECT_0+i`) e timeout finito → `WAIT_TIMEOUT`.
- `msg_wait_for_multiple_objects` com fila vazia e handles não sinalizados **bloqueia** (não devolve 0 imediato); com mensagem na fila devolve `WAIT_OBJECT_0+nCount` e **não** consome a mensagem.
- `EMU_TRACE` imprime o conjunto de handles e o índice do objeto que satisfez o wait.

## Como testar

- Suite existente: `cargo test -p emu-core` (estende `crates/emu-core/tests/win32_threads.rs` e `msg_queue.rs`).
- Cenário sintético: machine de teste com 2 eventos (`CreateEventA`), sinaliza só o segundo → WFMO deve devolver `WAIT_OBJECT_0+1`; com `bWaitAll=TRUE` e um pendente → bloqueio até sinalizar ou `WAIT_TIMEOUT`.
- MWMO: postar mensagem via `PostMessageA` e verificar retorno `WAIT_OBJECT_0+nCount` com `dwWakeMask=QS_ALLINPUT`; verificar que a fila ainda contém a mensagem para o `PeekMessageA` seguinte.
- Diagnóstico de boot: rodar o Madagascar com `EMU_TRACE=1` e confirmar que o boot não para mais em "import não implementado" para `WaitForMultipleObjects`.

## Riscos e armadilhas

- Não consumir a mensagem no caminho `WAIT_OBJECT_0+nCount` (consumir aqui quebra o par Peek/Get — é o mesmo bug já corrigido no `peek_message_a` PM_NOREMOVE, `crates/emu-win32-ui/src/lib.rs:3132-3137`).
- Semáforo/mutex: WFMO com `bWaitAll=TRUE` precisa adquirir **todos** ou nada (aquisição parcial destrói a contagem).
- O handler bloqueante não deve devolver `Ok(0)` antes de bloquear — hoje `wait_for_single_object` deixa `eax=WAIT_OBJECT_0` no registro ao bloquear; o anti-deadlock do escalonador (`emu-core:4765-4769`) acorda a thread com esse valor falso (ver ACHADO-033).
- O diff da branch inclui um cap de buffer de áudio não relacionado; não cherry-pickar às cegas sem revisar esse trecho.

## Referências

- MSDN `WaitForMultipleObjects`, `WaitForMultipleObjectsEx`.
- MSDN `MsgWaitForMultipleObjects`, `MsgWaitForMultipleObjectsEx` (códigos `WAIT_OBJECT_0+nCount`, `dwWakeMask`).

## Fontes internas

- `analysis/investigador-win32.md` — ACHADO-W32-01, ACHADO-W32-03.
- `analysis/critico-win32.md` — vereditos W32-01 e W32-03 (CONFIRMADO), checagens `git branch --contains 3b97238` e `merge-base --is-ancestor`.
- `analysis/rodada-02-investigador.md` — Parte A (contexto do despacho por `call_hle`).
- Código: `crates/emu-core/src/lib.rs:6614`, `6275-6282`, `4765-4769`; `crates/emu-win32-ui/src/lib.rs:4084-4087`, `3132-3137`; `crates/emu-win32-core/src/lib.rs:3043-3104`.
