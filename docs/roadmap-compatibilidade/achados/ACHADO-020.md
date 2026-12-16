# ACHADO-020: FPU x87 é global e não é salva/restaurada por thread guest (ThreadCtx não a contém) + quantum do escalonador conta cadeias, não instruções

**Categoria:** CPU-JIT · **Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** M
**Áreas de impacto:** compatibilidade / robustez / performance (fairness de escalonamento)
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

- **Windows/x86:** o estado de FPU (ST0–ST7, top, control word, status word/tag e o alias MMX) pertence à **thread** — o SO salva/restaura no context switch (Intel SDM Vol. 3 §18.4, FPU state é parte do context switch por thread; o `CONTEXT` do Win32 inclui o campo `FloatSave`). Duas threads guest com float concorrente esperam pilhas x87 independentes.
- **Escalonamento:** um quantum baseado em instruções guest (`THREAD_SLICE`) só é justo se o contador medir instruções executadas, não iterações de despacho — sob JIT, uma iteração executa uma cadeia inteira (dezenas/centenas de instruções), o que distorce a fatia entre threads com blocos de tamanhos diferentes (vs Windows e vs o modo interpretador).

## Estado atual no código

**THR-1 — x87 global:**

- `ThreadCtx` (`emu-core/src/lib.rs:3403-3433`) contém `regs: emu_api::cpu::Registers`, state, stack_base, teb, wait_* — **nenhum campo de FPU**.
- `Registers` (`emu-api/src/cpu.rs:11-47`) contém GPRs/eflags/segs/fs_base/gs_base/**xmm/mxcsr/mm** — **sem x87**. Ou seja: XMM, MXCSR e MMX são per-thread; **o x87 que aliasa o MMX é global** (inconsistência adicional documentada na Rodada 2).
- O escalonador salva/restaura só `Registers`: `schedule_threads` faz `threads[cur].regs = self.regs` (`lib.rs:4699/4711`) e `self.regs = threads[idx].regs` (`4727/4757`) — `self.interp.fpu` **não é tocado**.
- Interpretador e JIT compartilham a mesma FPU global: `jit.try_run_fpu(&mut self.regs, …, &mut self.interp.fpu)` (`lib.rs:5455-5463`; idem `5662` e `8230`); o JIT sincroniza os slots 22..=44 do array a partir dessa FPU (`jit.rs:2837-2864`, `block.rs:883-896`), com sync lazy (`fpu_sync_lazy`, slots 16..17, `jit.rs:622-641`).

**THR-2 — quantum conta iterações:**

- `pub const THREAD_SLICE: u64 = 20_000;` (`lib.rs:82`) com comentário "troca de thread a cada `THREAD_SLICE` instruções" (quantum do Windows), mas o contador é `slice += 1` **por iteração do laço de despacho** (`lib.rs:5081-5086`).
- Cada iteração com JIT executa **um despacho inteiro = uma cadeia de blocos** (`jit.rs:2798-2801`: "Cada chamada aqui é UM despacho — e executa uma cadeia inteira"), que pode executar centenas de instruções guest (CHAIN_LIMIT 1024, `block.rs:517-525`).

## O que está errado / faltando e por quê

**THR-1 (Alta):** se a thread A faz `fld`/`fmul` e cede a vez, a thread B **herda** pilha x87/top/control word de A (e vice-versa); flags C0–C3 e o control word (incl. RC) vazam entre threads. Corrupção de estado FP em qualquer jogo com duas threads guest ativas usando x87 (thread de áudio/streaming FP + main — padrão comum em engines de 2000-2006). O bug é sutil: **metade do estado FP é consistente por thread** (XMM/MMX) e metade não (x87) — MMX per-thread aliasando x87 global é contradição interna do próprio modelo. Threads worker existem nos jogos de teste (testes win32_threads/msg_queue); uso FP concorrente NÃO VERIFICADO nos traces disponíveis — mas a divergência semântica com o Windows é fato de código.

**THR-2 (Baixa):** o quantum efetivo por thread vira "N cadeias" em vez de ~20k instruções — balanceamento distorcido vs Windows e vs o modo interpretador (onde 1 iteração = 1 instrução). Threads rodando cadeias longas monopolizam a fatia.

## Passo a passo de implementação

1. **Mover o estado x87 para por-thread:** acrescentar `fpu: emu_cpu::x87::Fpu` ao `ThreadCtx` (ou incluir dentro de `Registers` — decisão de layout: `Fpu` já é um tipo próprio consumido por interp e JIT; `ThreadCtx` é o lugar de menor atrito).
2. **Salvar/restaurar no switch:** em `schedule_threads`, copiar `threads[cur].fpu = self.interp.fpu.clone()` antes de salvar regs e restaurar `self.interp.fpu` junto com `self.regs` na troca (`lib.rs:4695-4727`).
3. **Caso inicial no `spawn_thread`:** definir a FPU inicial da thread nova (Windows: fninit-equivalente por thread nova — alinhar com o que o `Default` do interpretador faz hoje, `x87.rs:189`).
4. **Contar instruções no quantum (THR-2):** somar o `covered` retornado pelo despacho JIT ao `slice` em vez de incrementar por iteração (`lib.rs:5081-5086`); no caminho só-interpretador, `covered` = 1 por step (comportamento atual preservado).
5. **Instrumentar:** contador de switches por thread e de instruções por fatia (`sched_switches` já existe — publicar média de instruções/fatia sob JIT com `EMU_PROF`).

## Dependências

- ACHADO-018 (estáticos/contexto): o JIT já recebe `&mut Fpu` por despacho — a mudança é contida, mas o sync lazy do x87 (`fpu_sync_lazy` via slots 16..17) deve continuar apontando para a FPU **do despacho atual** (que passa a ser a da thread corrente) — nada a mudar no codegen, só garantir que o ponteiro passado ao `run_block` é o restaurado.
- ACHADO-017 (custo): `Fpu` é maior que `Registers` (10× f64 + tags); clonar por switch adiciona custo — medir; alternativamente salvar/restaurar só se a thread tocou x87 (flag por thread, espírito do slot 47 do array).

## Critérios de aceite

- `cargo test -p emu-core` e `cargo test -p emu-cpu-jit` verdes.
- Teste novo (win32_threads padrão): thread A faz `fld1`/top≠0 e cede; thread B faz `fninit`/seu próprio estado; ao voltar, A vê seu estado x87 intacto (pilha/top/control word) — hoje o teste acusaria vazamento.
- Teste de quantum: thread com cadeias longas não executa ~2× instruções que thread com cadeias curtas na mesma fatia (medida de instruções/fatia por `EMU_PROF`).
- Nenhum teste diferencial/`EMU_JIT_VERIFY=1` diverge (a FPU do despacho único não muda de lugar).

## Como testar

- `cargo test -p emu-core --lib` (escalonador) + suítes de threads existentes (`win32_threads`, `msg_queue` citadas nos relatórios).
- Teste dedicado de alternância x87 (padrão dos testes de thread da emu-core): duas threads guest, uma rodando código FP via `MDG_JIT_EXEC=1`, outra via interpretador.
- `EMU_JIT_VERIFY=1` (o verify já compara FPU campo a campo — `fpu_eq`, `emu-core/src/lib.rs:42-49` — e pegaria inconsistência do sync lazy).
- Medição de fairness: run com 2+ threads guest e `EMU_PROF` comparando instruções/fatia antes/depois do item 4.

## Riscos e armadilhas

- **Custo por switch:** clonar a FPU inteira a cada troca pode pesar em workloads com muitas trocas — medir com `EMU_PROF` e, se necessário, salvar/restaurar só sob flag "tocou x87" (lazy, mesmo espírito do JIT).
- **Spawn:** esquecer de inicializar a FPU da thread nova reproduz o bug de outra forma (herdar a FPU do momento do spawn); usar o mesmo default do interpretador.
- **Sync lazy do JIT:** o marcador "FPU já sincronizada" (slot 103, consultado pelo prólogo x87 em `jit.rs:622-641`/`block.rs:849-874`) vive no **regarray local do despacho** — não deve vazar entre despachos/threads (auditado na Rodada 2: a marca morre com o regarray); ao mover a FPU, não criar nova marca persistente.
- **MMX vs x87:** mover x87 para per-thread mantém a contradição de modelo (MMX em `Registers`, x87 em `ThreadCtx`) — documentar a fronteira no tipo.
- **Não alterar semântica single-thread:** games single-thread (a maioria dos runs atuais) não devem mudar de comportamento — os testes diferenciais garantem.

## Referências

- Intel SDM Vol. 3 §18.4 — FPU state no context switch por thread.
- Win32 `CONTEXT` — campo `FloatSave` (STATE_SAVE per thread).
- Intel SDM Vol. 1 §8.1 — organização do estado x87 (ST0–ST7/top/CW/SW/tag) que deve ser thread-local.
- QEMU/Box64 — estado FP por vCPU/thread como padrão de DBT.

## Fontes internas

- `/home/z/my-project/analysis/investigador-jit-rodada2.md` Parte 2 — THR-1 (Alta) e THR-2 (Baixa), com respostas (a)/(b)/(c) do Crítico (regs/flags preservados por switch **exceto** x87).
- `/home/z/my-project/analysis/critico-rodada2-final.md` — THR-1 CONFIRMADO (`ThreadCtx` `3403-3433` sem FPU; `Fpu` único `self.interp.fpu` passado em `5462`; escalonador salva só `Registers` `4699/4711/4727`; `Registers` tem xmm/mxcsr/mm em `emu-api/src/cpu.rs`); THR-2 CONFIRMADO (`slice++` `5081-5086`; cadeia inteira `jit.rs:2798-2801`).
- `/home/z/my-project/analysis/rodada-02-investigador.md` Parte B.2 — formalização (XMM/MMX per-thread, x87 não; risco em engines com worker threads de float).
