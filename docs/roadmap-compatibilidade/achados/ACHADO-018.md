# ACHADO-018: Robustez do JIT — array MaybeUninit com auditoria manual de slots, paridade supported()↔codegen mantida por unreachable!, estáticos mut single-thread sem imposição de tipo, 1 JIT compartilhado entre threads cooperativas

**Categoria:** CPU-JIT · **Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** M
**Áreas de impacto:** robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

- **`MaybeUninit`/UB (docs Rust):** ler memória nunca inicializada é comportamento indefinido; `MaybeUninit::assume_init()` requer a invariante "todos os bytes inicializados" **mantida pelo programador** — os docs recomendam que invariantes assim sejam protegidas por testes estruturais/abstrações, não por auditoria manual isolada.
- **`panic` e abort (docs Rust):** com `panic = "abort"` (presente nos perfis do `Cargo.toml`, evidência citada na auditoria geral), qualquer `unreachable!()`/`panic!` no caminho de tradução **aborta o processo do emulador em runtime** — e a tradução acontece no caminho de jogo (primeiro hit de um eip).
- **Estáticos mut globais (Rust `static mut`):** acesso é unsafe e não expressa a invariante "um único executor por processo"; a linguagem não impõe exclusividade — a premissa precisa ser documentada e, idealmente, imposta por tipo.
- **Multithreading de DBT:** o padrão maduro é estado por vCPU/host-thread (QEMU MTTCG; Box64): blocos/TLB por contexto, sincronização explícita nas fronteiras.

## Estado atual no código

1. **Array `MaybeUninit` com auditoria manual:** `regs_to_array` cria `[u32; REGARRAY_LEN]` via `unsafe { core::mem::MaybeUninit::uninit().assume_init() }` e escreve só os 23 slots que precisam começar em 0 + o que a execução tocará (`jit.rs:3507-3566`). O comentário diz que a auditoria é "slot a slot … exaustiva" e que "qualquer slot novo que o código gerado leia sem escrever antes PRECISA entrar nela"; a rede de segurança declarada é o `EMU_JIT_VERIFY` + testes diferenciais. Um slot esquecido = leitura de valor obsoleto do despacho anterior (não-determinístico).
2. **Paridade `supported()` ↔ codegen via `unreachable!`/`panic!`:** variantes aceitas sem braço de emissão caem em `unreachable!()`/`panic!` na tradução (`block.rs:6356` — "variante Sse aceita sem codegen"; também `block.rs:2382, 4607, 4683, 2231`). O código é consciente (`block.rs:2806-2810` recusa 3DNow/FXSAVE justamente para não cair no unreachable), mas **não há verificação estrutural** da paridade (nenhum teste que traduza uma amostra de cada variante; ~65 variantes `Sse` não enumeradas uma a uma contra `emit_sse` — a leitura estática da Rodada 1 declarou essa área não exaustivamente verificada).
3. **Estáticos mut do processo:** `JMP_BUF`, `FAULT_PC`, `FAULT_COUNT`, `JIT_ACTIVE`, `CHAIN_JIT`, `CHAIN_FPU` (`jit.rs:549-576`) — documentados explicitamente como "execução single-thread; `run_block` seta antes de chamar o código e limpa ao voltar". A premissa **não é imposta por tipo**: um segundo `Machine` em outra host-thread quebraria silenciosamente. Além disso, `install_fault_handler` é `Once` **por processo** (`jit.rs:3185-3204`): um segundo `Machine` com JIT herdaria o handler apontando para o `JMP_BUF` da primeira execução.
4. **Um JIT por `Machine`, compartilhado por todas as threads guest (JIT-11):** threads guest são **cooperativas no mesmo host thread** — `spawn_thread` empilha `ThreadCtx` que o escalonador intercala (`emu-core/src/lib.rs:7700-7810`, `3403`); `Machine.jit: Option<Box<Jit>>` único (`lib.rs:4912-4950`); JNI `nativeStart` bloqueia numa thread Kotlin dedicada (`emu-android-jni/src/lib.rs:900-906`). Estado atual **correto**: o cache é por eip, TEB/pilha por thread, e a troca de thread ocorre fora do código gerado (cadeia termina ao voltar ao despachante). Os call-outs do código gerado são só `chain_resolve` (não toca guest, não dorme) e `fpu_sync_lazy` (helper puro).
5. **Cache negativo `dead` correto por construção (JIT-12):** chave `(page_epoch<<1)|has_fpu` (`jit.rs:84-92`, `2688-2693`); colisões de slot só custam re-tradução, nunca bloco errado; o `dead` é zerado a cada `invalidate` (`2519-2521`) — custo composto do reset (ACHADO-013).
6. **Pontos sólidos (verificados):** W^X com mapeamento duplo RW/RX e três métodos de fallback (`memfd → ashmem → RWX`, `jit.rs:1655-1998`) + probe em fork sem usar o alocador no filho (`jit.rs:1232-1441, 1558-1592`, linhas formatadas em `StackLine`); `flush_icache` em toda escrita de código (`jit.rs:1632-1652`); `Drop for Jit` → `invalidate` → munmap (`jit.rs:3501-3505`); OOM de mmap → `JitError::Alloc` → `try_run` devolve `Err` → `Machine` faz `unwrap_or(false)` e cai no interpretador (`emu-core/src/lib.rs:5473-5481`, degradação segura — comportamento sob pressão real de memória NÃO VERIFICADO); `#![deny(unsafe_op_in_unsafe_fn)]` (`lib.rs:11`); os 65 pontos `unsafe` concentrados em `jit.rs`.

## O que está errado / faltando e por quê

Três acoplamentos podem produzir **falha silenciosa em evolução futura** (nenhum bug atual):

1. **Auditoria manual do array:** um slot novo lido sem escrita prévia = valor do despacho anterior; nada estrutural detecta — só verify/testes em execução. (Nível de confiança da auditoria: Alto hoje, frágil amanhã.)
2. **Paridade aceitar↔emitir:** qualquer nova variante aceita em `supported()` sem codegen = `panic`/abort no caminho de jogo (com `panic="abort"`); sem teste exaustivo, a descoberta é em runtime.
3. **Estáticos sem imposição:** segunda `Machine`/host-thread herda handler e corrompe `JMP_BUF`/`CHAIN_JIT` sem nenhum erro de compilação.

## Passo a passo de implementação

1. **Teste estrutural de tradução exaustiva:** gerar (via builder de `Insn`/`Sse`/`X87`) uma amostra por variante e exigir que cada variante **aceita** por `supported()` traduza sem `unreachable!` (e que cada recusa documentada continue recusada) — fecha a paridade aceitar↔emitir em CI.
2. **Poison de slots em debug:** no modo debug, preencher o `MaybeUninit` com valor poison e instrumentar o verify para acusar leitura de poison (detecta slot esquecido da auditoria manual).
3. **Empacotar os estáticos num contexto:** `#[thread_local]`/struct passado por parâmetro (o `regarray` já é passado — `CHAIN_JIT`/`CHAIN_FPU` podem virar slots/campos do contexto de execução); `JMP_BUF`/`JIT_ACTIVE` por host-thread; handler com TLS ou mapa de contexto.
4. **Impor single-`Machine` por processo quando os estáticos existirem:** `debug_assert`/flag "JIT ativo por outra Machine" + documentação da invariante (alternativa mínima hoje).
5. **JIT-11 (futuro):** se preemptividade multi-host-thread entrar no escopo, mover para um JIT/contexto por host-thread ou shard por eip; documentar que o design atual é válido só para threads cooperativas.
6. **JIT-12:** preservar/segmentar o `dead` junto com a evicção (ACHADO-013) para não pagar re-tradução de fallbacks após reset.

## Dependências

- ACHADO-013 (evicção) para o item 6; ACHADO-015/017 (handler/si_addr e mapa host-PC) para o item 3 (mesma superfície de estáticos).
- ACHADO-020 (FPU x87 por thread): se threads guest ganharem estado separado, o contexto do item 3 é o lugar natural.

## Critérios de aceite

- `cargo test -p emu-cpu-jit` verde, incluindo o novo teste de tradução exaustiva por variante.
- Modo debug com poison: run do verify (`EMU_JIT_VERIFY=1`) sem acusação de poison (prova de que a auditoria manual cobre os slots lidos).
- `cargo build` com o contexto encapsulado sem `static mut` de execução (ou com doc-imposição + `debug_assert` ativo), sem mudança de comportamento nos testes de encadeamento/fault.
- Documento da invariante "1 executor JIT por processo" citado nos estáticos restantes (se mantidos).

## Como testar

- `cargo test -p emu-cpu-jit` (suites completas + novo teste exaustivo).
- `EMU_JIT_VERIFY=1` e variantes `_NOSKIP_SNAP` numa rodada curta (`EMU_BUDGET`) com o poison ativo (debug).
- Teste de segunda `Machine` (cfg de teste): criar duas `Machine` com JIT no mesmo processo e verificar que a segunda é rejeitada/logada (ou que o handler/contexto é por-thread).
- `EMU_REGALLOC=1` nos testes de encadeamento (regressão do item de spill).

## Riscos e armadilhas

- **Teste exaustivo de variantes:** construir uma amostra representativa por variante exige decodificar operandos válidos; começar pelas `Sse` (~65 variantes) e x87 — o resto do `Insn` já tem cobertura pelos testes diferenciais.
- **Poison em release é custo:** manter poison só em debug/cfg de verify; não vazar para o caminho de jogo.
- **Refactor de estáticos:** é a área mais unsafe do crate (65 pontos); fazer em passos (primeiro contexto por parâmetro, depois TLS), com as suítes de fault/chain rodando a cada passo.
- **Não "corrigir" o design cooperativo:** ele está correto hoje; o objetivo é **cimento** (impor/documentar), não reescrita para multithread sem demanda de roadmap.

## Referências

- Docs Rust: `core::mem::MaybeUninit::assume_init` (invariante de inicialização manual), `std::panic` (com `panic = "abort"`, panic encerra o processo).
- ARM IHI 0059 (AAPCS) — callee-saved/convenção do regalloc.
- QEMU MTTCG / Box64 — padrões de DBT multithread para o item 5.

## Fontes internas

- `/home/z/my-project/analysis/investigador-jit.md` §1.7 e ACHADO-JIT-10 (Média), JIT-11 (Baixa), JIT-12 (Baixa).
- `/home/z/my-project/analysis/critico-cpu-jit.md` — JIT-10 CONFIRMADO (auditoria manual `3507-3561`; `unreachable!` em `2231, 2382, 4607, 4683, 6356`; estáticos `549-576`; `Once` `3185-3204`; Drop→invalidate `3501-3505`); JIT-11 CONFIRMADO; JIT-12 CONFIRMADO.
- `/home/z/my-project/analysis/investigador-jit-rodada2.md` Parte 2 — respostas (a)/(b)/(c): JIT global, switch só entre despachos, cache compartilhado seguro para valores; THR-1/THR-2 recortados para ACHADO-020.
