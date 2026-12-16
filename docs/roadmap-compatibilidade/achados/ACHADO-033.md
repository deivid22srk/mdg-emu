# ACHADO-033: Primitivas de sincronização incompletas — CriticalSection no-op (TryEnter inexistente), sem PulseEvent, semáforo ignora lMaximumCount, mutex sem dono, sem WAIT_ABANDONED, APCs inexistentes, SleepEx sempre WAIT_TIMEOUT, CancelIo no-op, anti-deadlock acorda thread em espera INFINITE sem satisfazer o objeto

**Categoria:** Win32
**Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** G
**Áreas de impacto:** compatibilidade / robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

- `CRITICAL_SECTION` (MSDN): `EnterCriticalSection` bloqueia até o dono liberar; é recursiva (mesma thread reentra); `TryEnterCriticalSection` testa sem bloquear.
- `PulseEvent` (MSDN): acorda todos os waiters e reseta o evento na mesma operação (não deixa sinal).
- `ReleaseSemaphore` (MSDN): falha (`FALSE`) se exceder `lMaximumCount`; `ReleaseMutex` só pode ser chamado pelo dono; mutex abandonado pela morte do dono devolve `WAIT_ABANDONED` (0x80) ao próximo waiter.
- APCs (MSDN): `QueueUserAPC` enfileira callback entregue em waits alertáveis (`SleepEx`/`WaitForSingleObjectEx`); `SleepEx` devolve `WAIT_IO_COMPLETION` quando um APC roda; `CancelIo` cancela o I/O pendente do handle; `GetOverlappedResult(bWait=TRUE)` espera a conclusão.
- `WaitForSingleObject` com `INFINITE` (MSDN): só retorna quando o objeto sinaliza (ou erro).

## Estado atual no código

- **CriticalSection no-op:** `crates/emu-win32-core/src/lib.rs:1645-1664` — `InitializeCriticalSection` zera 24 bytes; `EnterCriticalSection`/`LeaveCriticalSection` são `Ok(0)` sem qualquer estado. `rg TryEnterCriticalSection crates/**` → **0 ocorrências** (aborto `UnimplementedImport` na 1ª chamada via `call_hle`, `crates/emu-core/src/lib.rs:6275-6282`).
- **Sem PulseEvent:** `rg PulseEvent` → 0 no repo. **Sem WAIT_ABANDONED:** `rg WAIT_ABANDONED` → 0; `wait_for_single_object` (`crates/emu-win32-core/src/lib.rs:3043-3104`) não distingue 0x80.
- **Semáforo sem teto:** `create_sync` (`crates/emu-core/src/lib.rs:7976-7988`) descarta `_max`; `release_sync` (`lib.rs:8056-8103`, path genérico em 8083) faz `count.saturating_add(n.max(1))` sem teto nem verificação de dono.
- **Mutex sem dono:** `try_acquire_sync` para kind 2 (`lib.rs:8013-8020`) só testa `count > 0` — a mesma thread adquire 2× e qualquer thread libera; `ReleaseMutex` (`crates/emu-win32-core/src/lib.rs:7061-7066`) não checa dono.
- **APCs inexistentes:** `rg QueueUserAPC` → 0. `read_file_ex`/`write_file_ex` (`crates/emu-win32-core/src/lib.rs:3440-3482` com `call_guest(routine, …)` em 3478-3480; `3506-3521`) chamam a rotina de conclusão **imediatamente**; `sleep_ex` (`3198-3211`) devolve sempre 258 (`WAIT_TIMEOUT`) com comentário "nunca há APC pendente"; `cancel_io` (`3497-3503`) é no-op TRUE; `get_overlapped_result` (`3484-3495`) lê `InternalHigh` sem esperar (`bWait` lido e ignorado). `ReadFile` overlapped devolve FALSE+ERROR_IO_PENDING (997) mesmo completando (`3297-3306`) — decisão documentada para o Madagascar.
- **Anti-deadlock sem satisfazer o objeto:** `crates/emu-core/src/lib.rs:4765-4769` — "A atual está bloqueada e ninguém a pode satisfazer agora: acorda-a (evita deadlock em kernels onde a espera não é atendida)" — `state=0; wait_handle=0; wait_deadline=0` sem tocar `regs.eax`; como o handler bloqueante devolve `Ok(0)` (`WAIT_OBJECT_0`) **antes** de bloquear (`crates/emu-win32-core/src/lib.rs:3088-3100`), o guest lê um `WAIT_OBJECT_0` falso.

## O que está errado / faltando e por quê

1. Sob o escalonador cooperativo (fatias de 20k), a CS no-op só diverge quando o guest **bloqueia dentro** dela (wait/`GetMessage` vazio com yield) — mas é exatamente o que engines fazem (jobs do Madagascar usam semáforo+CS; Antz usa CS em wrappers de áudio). E `TryEnterCriticalSection` importado aborta o run na 1ª chamada.
2. `PulseEvent` ausente e `WAIT_ABANDONED` ausente: padrões de sync que dependem dessas semânticas divergem silenciosamente (producer-consumer com pulse; mutex herdado de thread morta).
3. Semáforo sem `lMaximumCount`: pools que dimensionam concorrência pelo teto nunca recebem o sinal de saturação.
4. Mutex sem dono: recursão dupla da mesma thread e `ReleaseMutex` alheio são aceitos — corrompe a contagem e deixa a seção "protegida" liberada.
5. Modelo overlapped "síncrono disfarçado": funciona para os 4 jogos atuais (corrigiu o deadlock do Madagascar, commits 1fe8ba1/41636fc), mas loaders Bink/streaming com waits alertáveis (`SleepEx` esperando APC) não recebem o callback e `CancelIo` não cancela nada.
6. A ressurreição do anti-deadlock entrega `WAIT_OBJECT_0` sem sinalização: o jogo avança com estado não sincronizado onde o Windows travaria — determinismo não-Windows e difícil de diagnosticar (é silencioso).

## Passo a passo de implementação

1. **Estado real de CS:** estrutura por handle de CS (dono = `ThreadCtx.tid`/handle corrente, recursion count, fila de espera); `EnterCriticalSection` bloqueia via `block_current_thread_timeout` quando outra thread é dona; `TryEnterCriticalSection` testa sem bloquear (retorna 1/0).
2. **Mutex com dono:** `try_acquire_sync` (kind 2) registra dono e recursion count; `release_sync` para mutex só aceita do dono (senão `FALSE` + `SetLastError=ERROR_NOT_OWNER`); na morte do dono (`thread_terminated`), marcar o objeto abandonado e devolver `WAIT_ABANDONED` (0x80) ao próximo waiter.
3. **Semáforo com teto:** `create_sync` guarda `max`; `release_sync` falha quando `count + n > max` (sem saturar).
4. **PulseEvent:** handler que acorda **todos** os waiters do handle e reseta `count=0`.
5. **APCs:** fila de APC por `ThreadCtx`; entregue em waits alertáveis (`sleep_ex`/`WaitForSingleObjectEx`/`MsgWaitForMultipleObjectsEx` com flag alertable) → `WAIT_IO_COMPLETION` (0xC0); `ReadFileEx`/`WriteFileEx` enfileiram a conclusão em vez de chamar `call_guest` na hora; `CancelIo` marca a operação cancelada (STATUS_CANCELLED) e `GetOverlappedResult(bWait=TRUE)` aguarda o evento do OVERLAPPED.
6. **Anti-deadlock observável:** acordar a thread com `WAIT_FAILED` + `SetLastError` explícito (em vez de deixar `WAIT_OBJECT_0` residual em `eax`), e emitir log de telemetria quando a ressurreição dispara; a longo prazo, tornar o deadlock diagnóstico visível em vez de silencioso.

## Dependências

- ACHADO-032 (TID/identidade de thread para "dono"; terminação de thread dispara `WAIT_ABANDONED`).
- ACHADO-031 (WFMO/WMO sobre os mesmos primitivos `try_acquire_sync`/`block_current_thread_timeout`).
- Cuidado com regressão do Madagascar: o comportamento overlapped síncrono + ERROR_IO_PENDING 997 é contratado pelo engine (comentário `3297-3306`) — manter atrás de flag de compatibilidade se necessário.

## Critérios de aceite

- `cargo test -p emu-core` (novo arquivo de testes de sync ou estende `win32_threads.rs`): (a) CS com `TryEnterCriticalSection` → 0 quando outra thread é dona e 1 quando livre; (b) mutex: mesma thread adquire 2× e precisa liberar 2×; `ReleaseMutex` por não-dono devolve `FALSE`; (c) semáforo `lMaximumCount=2`: 3º `ReleaseSemaphore` falha; (d) `PulseEvent` acorda waiter e deixa `count=0`; (e) thread morta com mutex retido → próximo wait devolve `WAIT_ABANDONED` (0x80).
- `SleepEx(ms, TRUE)` com APC enfileirado por `QueueUserAPC` → roda o callback e devolve `WAIT_IO_COMPLETION`; sem APC → `WAIT_TIMEOUT`. `CancelIo` em handle pendente → `GetOverlappedResult` reporta erro cancelado.
- Anti-deadlock: a thread ressuscitada não lê mais `WAIT_OBJECT_0` residual (eax = `WAIT_FAILED`), e o evento de ressurreição aparece no trace (`EMU_TRACE`).

## Como testar

- `cargo test -p emu-core` com suite nova `win32_sync.rs` (estende `win32_threads.rs`).
- Cenário sintético 1 (CS): duas threads, A entra na CS e bloqueia em `Sleep(0)`/`GetMessage`; B faz `TryEnterCriticalSection` → deve devolver 0 e, com `Enter`, deve bloquear até A liberar.
- Cenário sintético 2 (APC): `ReadFileEx` em thread que depois chama `SleepEx(INFINITE, TRUE)` → conclusão entregue no `SleepEx` (não antes), retorno `WAIT_IO_COMPLETION`.
- Cenário sintético 3 (anti-deadlock): três threads bloqueadas em espera `INFINITE` cruzada → verificar no trace que a ressurreição marca `WAIT_FAILED` e telemetria conta o evento.
- Regressão: Antz (CS em wrappers de áudio), Madagascar (semáforo+jobs e overlapped 997) — boot de 3 bi de instruções com `EMU_TRACE`/`EMU_EV_TRACE`.

## Riscos e armadilhas

- A CS com bloqueio real pode **introduzir** deadlocks que o no-op escondia (o anti-deadlock do escalonador passa a acordar threads dentro de CS — manter a telemetria para diagnosticar).
- `WAIT_ABANDONED` só faz sentido para mutex; não vazar a semântica para semáforo/evento.
- Não quebrar o contrato do Madagascar: `ReadFile` overlapped FALSE+997 e conclusão fora do semáforo do job é comportamento que o engine espera; mudar a fila de APC sem flag pode reabrir o deadlock em `0x50e1d5` documentado no código.
- `saturating_add` hoje evita overflow; ao introduzir teto, cuidar de `ReleaseSemaphore(n)` com n≤0 (no Windows falha).

## Referências

- MSDN `EnterCriticalSection`, `TryEnterCriticalSection`, `CRITICAL_SECTION`.
- MSDN `PulseEvent`, `ReleaseSemaphore`, `ReleaseMutex`, `WaitForSingleObject` (`WAIT_ABANDONED`).
- MSDN `SleepEx`, `QueueUserAPC`, `ReadFileEx`, `GetOverlappedResult`, `CancelIo`.

## Fontes internas

- `analysis/investigador-win32.md` — ACHADO-W32-04, W32-13, W32-16, W32-18.
- `analysis/critico-win32.md` — vereditos W32-04/13/16/18 (CONFIRMADO) + nuance da CS no-op sob escalonador cooperativo.
- Código: `crates/emu-win32-core/src/lib.rs:1645-1664, 3043-3104, 3088-3100, 3198-3211, 3440-3482, 3484-3495, 3497-3503, 3506-3521, 7061-7066`; `crates/emu-core/src/lib.rs:4765-4769, 6275-6282, 7976-7988, 8013-8020, 8056-8103`.
