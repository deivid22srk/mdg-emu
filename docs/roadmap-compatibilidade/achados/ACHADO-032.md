# ACHADO-032: Ciclo de vida de thread quebrado — ExitThread encerra o PROCESSO, TerminateThread não existe, CreateThread ignora CREATE_SUSPENDED e dwStackSize, GetCurrentThreadId constante 0x1238, SetThreadPriority só guarda

**Categoria:** Win32
**Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** M
**Áreas de impacto:** compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

- `ExitThread` (MSDN): termina **a thread chamadora**; o processo e as demais threads continuam. `TerminateThread` mata a thread alvo abruptamente (sem sincronizar; APIs obsoletas mas ainda importadas por engines da era). `GetExitCodeThread` devolve `STILL_ACTIVE` ou o código passado na saída.
- `CreateThread` (MSDN): `dwStackSize` define a reserva da pilha; `dwCreationFlags` com `CREATE_SUSPENDED` cria a thread **parada** até `ResumeThread` (padrão dos loaders VC6/VC7). `lpThreadId` recebe um TID único por processo.
- `GetCurrentThreadId` (MSDN): TID único por thread; código guest mapeia TID→contexto (slots de áudio/input indexados por TID).
- `SetThreadPriority` (MSDN): afeta o escalonador (faixa -15..15, ex.: `THREAD_PRIORITY_TIME_CRITICAL` para áudio, `THREAD_PRIORITY_IDLE` para decode).

## Estado atual no código

- `ExitThread` mata o processo — `crates/emu-win32-core/src/lib.rs:52-56`:
  ```rust
  fn exit_thread(ctx: &mut dyn HleContext) -> EmuResult<u32> {
      let code = ctx.arg32(0)?;
      ctx.request_exit(code);
  ```
  `request_exit` (`crates/emu-core/src/lib.rs:7660-7662`) grava `exit_code` e o loop `run()` (`lib.rs:4996-4998`) retorna `StepResult::Exit(code)` — fim de toda a execução.
- `GetExitCodeThread` está em `crates/emu-win32-core/src/lib.rs:3956-3980` (não em emu-core): para thread terminada escreve **0 fixo**, porque `thread_terminated` (`crates/emu-core/src/lib.rs:7912-7931`) não registra o código de saída.
- `TerminateThread`: `rg '"TerminateThread"' crates/**` → **0 ocorrências** — primeira chamada aborta com `UnimplementedImport` (`call_hle`, `crates/emu-core/src/lib.rs:6275-6282`).
- `CreateThread` ignora `dwStackSize` (arg 1) e `dwCreationFlags` (arg 4): o handler `create_thread` (`crates/emu-win32-core/src/lib.rs:3017-3031`) lê só args 2, 3 e 5; `spawn_thread` (`crates/emu-core/src/lib.rs:7765-7802`) nasce sempre `state=0` (pronta) com pilha fixa `THREAD_STACK_SIZE`.
- `GetCurrentThreadId` constante: `crates/emu-win32-core/src/lib.rs:80-82` devolve `Ok(0x1238)`; `create_thread` escreve `0x1238` fixo em `*lpThreadId` (`3026-3028`); `alloc_thread_teb` grava `[TEB+0x24]=0x1238` para **todo** TEB (`crates/emu-core/src/lib.rs:4438`).
- `SetThreadPriority` só guarda: prioridade em static global `THREAD_PRIORITY` fora do `Machine` (`crates/emu-win32-core/src/lib.rs:3107-3108`), handler com comentário explícito "O escalonador cooperativo não reordena por prioridade — o valor é guardado e lido de volta" (`3135-3154`), único consumidor é `get_thread_priority` (`3164`). `schedule_threads` (`crates/emu-core/src/lib.rs:4722-4734`) escolhe a próxima pronta por ordem circular, sem peso; quantum fixo `THREAD_SLICE=20_000` (`crates/emu-core/src/lib.rs:82`).

## O que está errado / faltando e por quê

1. `ExitThread` é idêntico a `ExitProcess` aqui: a saída **normal** de qualquer worker derruba o jogo inteiro. O Bob Esponja só sobrevive porque a worker dele retorna por `ret` ao sentinela (`crates/emu-core/src/lib.rs:4696-4709` marca `state=2`) — o caminho API não passa por aí.
2. O exit code da thread nunca fica disponível (`GetExitCodeThread` devolve 0 fixo para terminada), pois `thread_terminated` não o registra.
3. `TerminateThread` ausente → aborto na 1ª chamada; além disso nem existe o problema clássico de não-sincronização, porque a API nem chega a existir.
4. `CREATE_SUSPENDED` não respeitado: thread criada suspensa **executa antes da hora** → race de boot em loaders que criam suspensa e fazem init antes de `ResumeThread`. `dwStackSize` ignorado: engines que dimensionam pilha por trabalho recebem a pilha fixa.
5. TID único para todas as threads (0x1238): tabelas do guest indexadas por TID colidem na mesma célula.
6. Prioridade sem efeito: thread de áudio `TIME_CRITICAL` e thread de carga `IDLE` disputam a fatia igualmente (round-robin de 20k insns) — jitter de entrega de dados de streaming/áudio.

## Passo a passo de implementação

1. `ExitThread` (`crates/emu-win32-core/src/lib.rs:52-56`): trocar `ctx.request_exit(code)` por terminação da thread corrente — `thread_terminated(handle_corrente)` + guardar `code` em `ThreadCtx` + `request_yield()`. Manter `request_exit` só para `ExitProcess`/`TerminateProcess`.
2. `ThreadCtx`: campo `exit_code: Option<u32>`; `thread_terminated` recebe o código; `get_exit_code_thread` (`3956-3980`) lê esse campo (0 se saiu por `ret`, valor de `ExitThread`/`TerminateThread` quando houver).
3. Implementar `TerminateThread` HLE: chamar `thread_terminated(handle)` (acorda waiters — já implementado em `7912-7931`), liberar a pilha e devolver 1; documentar que não replica a violência da API real (sem estado "alertable abort"), que é aceitável para o escalonador cooperativo.
4. `create_thread` (`3017-3031`): ler arg 1 (`dwStackSize`) e arg 4 (`dwCreationFlags`); passar stack size a `spawn_thread` (respeitar mínimo e alinhamento); `CREATE_SUSPENDED` → nascer com `suspend_count=1` (o mecanismo de `SuspendThread/ResumeThread` já existe em `crates/emu-core/src/lib.rs:7933-7980`).
5. TID único: campo `tid` em `ThreadCtx` (pode derivar do handle); `get_current_thread_id` lê da thread corrente; `create_thread` escreve o TID real em `*lpThreadId`; `alloc_thread_teb` grava `[TEB+0x24]=tid`.
6. Prioridade: mover `THREAD_PRIORITY` para `ThreadCtx.priority` (não-static); dar peso ao escalonador — quantum proporcional à prioridade ou fila de pronto ordenada com starvation guard; manter `THREAD_SLICE=20_000` como base.

## Dependências

- ACHADO-033 (`WAIT_ABANDONED` depende de saber quem era dono quando a thread morre via `TerminateThread`/`ExitThread`).
- ACHADO-031 (WFMO espera por handles de thread — o retorno da terminação precisa do estado correto).

## Critérios de aceite

- `cargo test -p emu-core` com novo teste em `crates/emu-core/tests/win32_threads.rs`: worker que chama `ExitThread(42)` → o `run()` **não** retorna `StepResult::Exit`; `GetExitCodeThread` devolve 42; o processo segue rodando (a main continua contando instruções).
- `CreateThread` com `CREATE_SUSPENDED` → thread não executa nenhuma instrução antes de `ResumeThread` (contador de instruções da thread = 0 na verificação); com `dwStackSize=0x100000` → pilha alocada ≥ pedido.
- `GetCurrentThreadId` devolve valores distintos para main e worker; `[TEB+0x24]` de cada TEB carrega o TID próprio.
- `SetThreadPriority(TIME_CRITICAL)` → a thread prioritária recebe fatia efetivamente maior (medida por `sched_switches`/contagem de fatias em N switches).
- `TerminateThread` presente no módulo kernel32 e não aborta mais com `UnimplementedImport`.

## Como testar

- Suite existente: `cargo test -p emu-core` (estende `win32_threads.rs`).
- Cenário sintético: PE de teste com main que cria worker suspensa, faz init, `ResumeThread`, worker roda `ExitThread(42)`, main faz `WaitForSingleObject` (ACHADO-031) e lê o exit code.
- `EMU_TRACE=1` para logar criação/terminação (o handler já loga `[CreateThread]` sob `EMU_TRACE`, `3017-3031` — estender para Exit/Terminate).
- Regressão de jogos: Bob Esponja (worker que retorna por `ret`) e Antz/Madagascar (threads de áudio/streaming) não podem regredir — rodar boot de 3 bi de instruções com `EMU_TRACE`.

## Riscos e armadilhas

- `ExitThread` com fila de espera: `thread_terminated` já acorda quem esperava o handle; garantir que o despertado não leia `WAIT_OBJECT_0` falso (interação com anti-deadlock, ACHADO-033).
- TID != handle: alguns jogos usam o TID em `OpenThread`-like lookups; documentar a derivação escolhida (ex.: `tid = handle` simplifica, mas colide com 0x1238 histórico em saves/traces antigos).
- Quantum proporcional pode starvar `IDLE` no modo determinístico; manter starvation guard explícito e registrar a política no trace.
- Não confundir `TerminateThread` com `TerminateProcess` (este último já existe registrado como `exit_process`, `crates/emu-win32-core/src/lib.rs:4066, 4286`).

## Referências

- MSDN `ExitThread`, `TerminateThread`, `GetExitCodeThread`, `CreateThread`, `GetCurrentThreadId`, `SetThreadPriority` (Scheduling Priorities).

## Fontes internas

- `analysis/investigador-win32.md` — ACHADO-W32-02, W32-11, W32-12.
- `analysis/critico-win32.md` — vereditos W32-02/11/12 (CONFIRMADO) + Omissões 1 e 2 (`TerminateThread`, `CREATE_SUSPENDED`/`dwStackSize`).
- `analysis/rodada-02-investigador.md` — W32-28 (TerminateThread), W32-29 (CreateThread flags), correção da citação de `GetExitCodeThread` (Parte A).
- Código: `crates/emu-win32-core/src/lib.rs:52-56, 80-82, 3017-3031, 3107-3108, 3135-3154, 3164, 3956-3980`; `crates/emu-core/src/lib.rs:82, 4438, 4696-4709, 4722-4734, 7660-7662, 7765-7802, 7912-7931, 7933-7980, 4996-4998, 6275-6282`.
