# Investigação do JIT x86→AArch64 — mdg-emu (subagente B, task 3-b)

**Escopo:** somente o recompilador JIT em `crates/emu-cpu-jit` e sua integração com `emu-cpu`/`emu-core`/`emu-mem` (fallback e verificação diferencial).
**Repositório:** `/home/z/my-project/mdg-emu`, commit `3e57071` (2026-12-16). Nada foi modificado — apenas leitura.
**Arquivos analisados (com leitura direta e linha confirmada):**
`crates/emu-cpu-jit/src/jit.rs` (3.945 linhas), `src/block.rs` (7.256), `src/aarch64.rs` (estruturas), `src/lib.rs`, `tests/differential.rs` (3.008), `tests/resume.rs`, `crates/emu-core/src/lib.rs` (loop da Machine, verify, enable_jit, threads), `crates/emu-mem/src/lib.rs` (época de página), `crates/emu-cpu/src/decode.rs` (enum `Insn`), `STATUS.md`, `README.md`, `docs/progress.md`.

---

## 1. Arquitetura observada (como funciona hoje, com evidências)

### 1.1 Pipeline de execução

1. **Despachante (Rust, `Machine.run`)** — `emu-core/src/lib.rs:5361-5445`: a cada iteração, lê a época de escrita da página corrente (`self.mem.page_write_epoch(regs.eip)`), pergunta `jit.is_cached(eip, page_epoch)` para pular a cópia de 64 bytes do código quando o bloco já está compilado, e chama `jit.try_run_fpu(...)` (sempre com FPU — `emu-core/src/lib.rs:5466-5483`).
2. **Tradução (`block.rs::translate`)** — laço em `block.rs:876-880` limitado a **64 bytes e 64 instruções x86 por bloco**; instruções não traduzíveis terminam o bloco (`if !supported(&insn, has_fpu) { break; }` em `block.rs:1454-1456`) e a instrução fica para o interpretador.
3. **Compilação (`jit.rs::compile`, 3.371-3.498)** — bump allocator sobre chunks de **1 MiB** com **mapeamento duplo W^X** (RW para escrever, RX para executar; `jit.rs:1655-1998`), trampolim de encadeamento nos primeiros 16 bytes de cada chunk (`jit.rs:501-530`), `flush_icache` (dc cvau/ic ivau/dsb/isb) por bloco (`jit.rs:1632-1652`).
4. **Execução (`jit.rs::run_block`, 2.783-3.146)** — monta o array de estado (132 slots `u32`, `jit.rs:417-444`), sincroniza GPRs/EIP/EFLAGS + libm + ponteiros de staging, chama o código nativo `f(array, mem_base, fs_ptr)` protegido por `sigsetjmp` apenas quando o bloco toca memória (`jit.rs:2905-2922`), e converte o estado de volta (`array_to_regs`, `flags_to_x86`, `array_to_fpu`).
5. **Encadeamento (`chain_resolve`, `jit.rs:659-1097`)** — o código gerado termina cada bloco com uma sequência `emit_chain` (`block.rs:3069-3200`): `b` antecipado remendável → SETUP → `bl` ao trampolim. O resolvedor valida o alvo (época da página, `first_flag_kind`, `entry_eflags`, x87) e **remenda o `b` para um `b` direto ao bloco-alvo** (patch BL→B, `jit.rs:1058-1074`), com cache direto-mapeado de 4.096 entradas (`jit.rs:172-189`).

### 1.2 Estado e sincronização

- **Array de 132 slots** (`REGARRAY_LEN`, `jit.rs:444`): 0..9 GPRs/eip/eflags; 10..21 metadados de flags (`W_KIND`, `W_OPA`, `W_OPB`, `W_RES`, `W_FLAG_SIZE`); 22..44 FPU x87; 45..47 marcadores de cadeia; 48..79 XMM; 80..95 MMX; 96 MXCSR; 104..117 endereços libm; 118..131 contadores de diagnóstico.
- **FPU x87: sync LAZY** — o prólogo do primeiro bloco x87 da cadeia chama `fpu_sync_lazy` via slots 16..17 quando o slot 103 está 0 (`jit.rs:622-641`, `block.rs:849-874`); `run_block` só copia de volta se a cadeia tocou x87 (slot 47, `jit.rs:3051-3058`).
- **XMM/MMX: sync lazy no prólogo do próprio bloco SSE** (`block.rs:818-847`), acionado por ponteiros de staging gravados pelo `run_block` (`jit.rs:2828-2836`) — roda também em elos remendados que contornam o resolvedor.
- **Flags:** as instruções emitem `ADDS`/`SUBS`/`ANDS` (NZCV nativo) + gravam metadados (`W_KIND`/operandos/`W_FLAG_SIZE`) no array; `flags_to_x86` (`jit.rs:3727-3944`) reconstrói o EFLAGS x86 no fim do despacho usando **as mesmas funções do interpretador** (`emu_cpu::flags`). `jcc` é decidido nativamente quando possível (`arm_cond`, `block.rs:2399-2469`), senão materializa os metadados (`materialize_jcc`, `block.rs:2326-2382`), senão lê o slot 9 de EFLAGS de entrada (`block.rs:955-966`), senão o bloco termina.
- **Regalloc de GPRs:** EAX–EBX em X19–X22 (callee-saved), seletivo por bloco (`REGALLOC`, `block.rs:7030-7042`; `pre_scan_regalloc`, `block.rs:616-706`: desliga em blocos com SSE/x87, string-ops, curtos ou com muitos acessos à memória; `EMU_REGALLOC=0/1/2`). Prólogo carrega do array; spill dos sujos antes de cada guarda de fault e do `b` antecipado (`emit_spill_alloc`).

### 1.3 Cache de blocos e invalidação

- Tabela direta de **512k slots** (`CACHE_SLOTS`, `jit.rs:545`) indexada por hash do eip (`slot()`, `jit.rs:1186-1189`), mais `Vec<Compiled>` e **cache negativo** `dead` paralelo com chave `(page_epoch<<1)|has_fpu` (`jit.rs:84-92`, `2688-2693`) — evita re-traduzir blocos com instrução não suportada a cada visita.
- **Teto de 400 mil blocos** (`MAX_BLOCKS`, `jit.rs:537`): ao atingir, `try_run_inner` chama `invalidate()` **antes** do próximo despacho (`jit.rs:2619-2624`) — desmapeia todos os chunks, limpa tabela/dead/links e recomeça (reset total; ver ACHADO-JIT-02).
- **Revalidação por época de página:** cada bloco guarda a `page_epoch` da página do código na compilação; no despachante, `try_run_inner` compara com a época atual e descarta o bloco se divergiu (`jit.rs:2636-2681`), desfazendo antes os remendos que apontam para ele (`unpatch_links_to`, `jit.rs:3310-3367`). O `chain_resolve` também valida a época do alvo lendo direto a tabela do `GuestArena` (`jit.rs:731-746, 943-946`), via `set_epoch_table` (`jit.rs:2119-2122`, ponteiro estável documentado em `emu-mem/src/lib.rs:182-186`).

### 1.4 Self-modifying code (SMC)

- A época de página é incrementada **apenas** em `GuestArena::write()` (`emu-mem/src/lib.rs:334-352`) e `write_u32_unchecked()` (`emu-mem/src/lib.rs:160-169`) — ou seja, só em escritas que passam pelo interpretador/HLE. **As stores do código gerado escrevem direto em `mem_base` e não incrementam época alguma** (não há slot de ponteiro de época no array nem emissão correspondente em `block.rs`).
- O tradutor tem uma defesa estática: `writes_absolute_to_block_page` (`block.rs:3245-...`, chamado em `1678-1680`) encerra o bloco quando uma escrita de endereço **absoluto** mira a própria página (ou a seguinte). O comentário em `block.rs:1669-1677` declara explicitamente: *"Escritas por registrador/indiretas no código permanecem um risco residual documentado no design"*.

### 1.5 Fault handling (SIGSEGV + precise resume)

- Handler global instalado uma vez por processo (`install_fault_handler`, `jit.rs:3185-3204`: sigaltstack + SA_SIGINFO|SA_ONSTACK|SA_NODEFER para SIGSEGV/SIGBUS). Durante `f()`, `JIT_ACTIVE=1`; o handler captura `pc` e `x23` do ucontext e faz `longjmp` para o `run_block` (`jit.rs:1157-1177`, `2890-2922`).
- Precise resume: cada acesso à memória é precedido de um guarda de **2 instruções host** (`movz w17, #(delta<<6|count)` + `str`, `emit_fault_guard`, `block.rs:2972-2989`) — os "fault sites" são registrados por endereço absoluto na compilação (`jit.rs:3437-3443`). No fault, `run_block` acha o site por busca binária no PC (`jit.rs:2995-3007`), acha o EIP do bloco por faixa (`fault_blocks`, `jit.rs:3010-3029`), sincroniza o estado parcial do array e devolve `bailout` com `covered` = prefixo executado; o interpretador retoma **na instrução exata** e é ele quem levanta `MemoryFault`/SEH (`emu-core/src/lib.rs:6168-6176`, testes de verdade de base em `tests/resume.rs`).
- Invariante documentada (`block.rs:149-177`): no instante do acesso, o array contém o estado arquitetural exatamente anterior à instrução que falta (incl. ordem esp/store do `push` e metadados de flags gravados **antes** do store — `block.rs:2482-2490`).

### 1.6 Verificação diferencial (EMU_JIT_VERIFY)

Implementada no `Machine` (`emu-core/src/lib.rs:5393-5645`), com variantes `EMU_JIT_VERIFY_NOSKIP`, `_NOSKIP_SNAP` (snapshot integral ou escopado pilha+TEB), `_NOSKIP_LITE`, `_NOSKIP_EIP`, `_NOSKIP_SKIP`, `_COLLECT` (`emu-cli/src/main.rs:768-812`). Mecânica: snapshot de regs+FPU antes; roda a **cadeia inteira** no JIT; replay no interpretador (`interp.step`) das `covered` instruções com **undo log de escritas** (`ReplayLogMem`); compara regs (incl. XMM/MMX/MXCSR — estão dentro de `Registers`) e FPU via `fpu_eq` (`emu-core/src/lib.rs:42-49`); restaura a memória (undo + snapshot pós-JIT). No modo comum, cadeias que escreveram memória são **puladas** (`skip_cmp = jit.chain_wrote_mem()`, `lib.rs:5452-5470`, contador `verify_skipped` em `lib.rs:3051-3058`).

### 1.7 W^X, probe e robustez de plataforma

- `map_exec_chunk` tenta **memfd (syscall direta + MFD_EXEC) → ashmem → RWX anônimo** (`jit.rs:1779-1973`); todos os remendos escrevem pelo mapeamento RW (`write_ptr`, `jit.rs:3277-3291`) e fazem flush de icache.
- `probe_exec_detail` testa cada método **num filho (`fork` + pipe)**, com linhas formatadas em pilha (`StackLine`) porque o filho pós-`fork` não pode confiar no alocador (`jit.rs:1232-1441, 1558-1592`).
- O crate compila em qualquer host (stub sempre-bailout fora de aarch64, `jit.rs:3149-3175`) e usa `#![deny(unsafe_op_in_unsafe_fn)]` (`lib.rs:11`). Os 65 pontos `unsafe` do crate estão concentrados em `jit.rs`.

### 1.8 Threads guest

- Threads guest são **cooperativas no mesmo host thread**: `spawn_thread` apenas empilha um `ThreadCtx` (regs, TEB próprio, pilha própria) que o escalonador da `Machine` intercala (`emu-core/src/lib.rs:7700-7810`, `3129/3403`). Há **um único `Jit`** por `Machine`, compartilhado por todas as threads guest; os estáticos `CHAIN_JIT`/`CHAIN_FPU`/`JMP_BUF`/`JIT_ACTIVE`/`FAULT_PC` documentam explicitamente a premissa "execução single-thread" (`jit.rs:549-576`).

---

## 2. Achados

### ACHADO-JIT-01: Escritas do código JIT não incrementam a época da página — janela real de execução de código obsoleto (SMC)
- **Categoria:** CPU-JIT (corretude/compatibilidade)
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade — um jogo que se autopatcha via escrita indireta executada dentro de uma cadeia JIT continuaria a executar os blocos **velhos** da página patcheada até que alguma escrita passe pelo interpretador/HLE (que é o que incrementa a época). O teto de erro não é silencioso (código velho ≠ código novo ⇒ comportamento errado do jogo), mas não há crash do host.
- **Evidência:**
  - Época só é incrementada em `GuestArena::write` e `write_u32_unchecked`: `crates/emu-mem/src/lib.rs:334-352` (`for e in &mut self.write_epoch[start..end.min(we_len)] { *e = e.wrapping_add(1); }`) e `lib.rs:160-169`.
  - As stores do código gerado escrevem direto no `mem_base` (X1) e não tocam tabela de época nenhuma: não há slot de época no array de 132 slots (`jit.rs:417-444`) e nenhuma emissão correspondente em `block.rs` (busca global por "epoch" em `block.rs` só retorna 3 comentários — linhas 1669, 1672, 3243).
  - Defesa parcial e declaração do risco residual: `crates/emu-cpu-jit/src/block.rs:1669-1680` — *"O auto-patch real do jogo passa por call/jmp …, mas este teste estático cobre o padrão absoluto a custo zero em tempo de execução. Escritas por registrador/indiretas no código permanecem um risco residual documentado no design."*
  - A revalidação por época existe e funciona para escritas que passam pelo interpretador: `jit.rs:2636-2641` (`if c.page_epoch == page_epoch`), `chain_resolve` em `jit.rs:943-946`.
- **Descrição:** o mecanismo de invalidação é sólido para o caso "jogo patcheia via HLE/interpretador", mas o JIT em si é um escritor de memória guest que não sinaliza a modificação. Uma cadeia que contém `mov [eax], ebx` com `eax` apontando para código (padrão de descriptografia de seção `.text`, hooks de runtime, engines com JIT embutido) patcheia a página sem mudar a época; os blocos daquela página permanecem válidos no cache (`page_epoch` igual) e nas cadeias remendadas (época validada no resolvedor também é igual).
- **Jogos/cenários afetados:** não determinado com base no repositório — os três jogos de teste (Antz, Madagascar, Batman) não demonstram esse padrão nos relatórios; o comentário do código cita apenas um caso real de auto-patch que **passava por `call`/`jmp`** (ou seja, caminho revalidado). Qualquer jogo com descriptografia de código em runtime (comum em portais casuais/DRM leves da era D3D8) é o alvo teórico.
- **Como corrigir (alto nível):** (a) registrar as páginas escritas: emitir, no epílogo/stub dos blocos `writes_mem`, um flag no array que o `run_block` use para fazer um *range check* guest da faixa escrita contra as páginas dos blocos compilados (custo só quando escreve); ou (b) mais simples e barato: no `run_block`, ao final de qualquer cadeia com `chain_wrote_mem`, ler um pequeno "log de faixas escritas" mantido pelos emissores de store (endereço mínimo/máximo acumulado em 2 slots) e incrementar a época das páginas afetadas diretamente na tabela (`epoch_table` já está acessível ao Rust); ou (c) curto prazo: ao detectar `writes_mem` em bloco cuja faixa escrita pode tocar página executável, encerrar a cadeia e forçar um bump de época.
- **Referência técnica:** técnica padrão de emuladores (QEMU `tb_invalidate_phys_page_range`; Dolphin `JitBlock::invalidates`); ARM ARM B2.7.2 (coerência I/D exige `IC IVAU` — já feito).
- **Nível de confiança:** Alto (o gap no mecanismo é fato no código; o impacto em jogo específico não é determinado).

### ACHADO-JIT-02: Evicção de cache = reset total aos 400 mil blocos (hitch de recompilação em massa; contabilidade sem poda)
- **Categoria:** Performance/Robustez
- **Severidade:** Média
- **Impacto esperado:** performance — em jogos que geram blocos continuamente (muitos eips distintos, SMC frequente), cruzar o teto dispara `invalidate()` que desmapeia **todos** os chunks e limpa tabela/dead/links; o frame seguinte recompila tudo que era quente (hitch de dezenas/centenas de ms num aparelho Android). Além disso, blocos descartados por época permanecem em `self.blocks`/`fault_blocks`/`fault_sites` (os chunks só são liberados no `invalidate`/`Drop`), antecipando o teto.
- **Evidência:** `jit.rs:531-537` (`const MAX_BLOCKS: usize = 400_000;` — *"Ao atingir o teto, o cache é invalidado (os chunks são liberados e os blocos recompilados sob demanda)"*); `jit.rs:2619-2624` (`if self.blocks.len() >= MAX_BLOCKS { self.invalidate(); }`); `invalidate()` completo em `jit.rs:2509-2544`; descarte por época remove só a entrada da tabela (`jit.rs:2674-2682`: `self.table[s] = CACHE_EMPTY;` sem remover de `self.blocks`).
- **Descrição:** não há política de evicção por custo/idade (LRU/LFU) nem invalidação parcial por página. O reset total é simples e seguro, mas o custo é concentrado; e a contabilidade (`blocks`, `fault_sites`, `fault_blocks`, `labs_addr_total`) não é podada no descarte por época, só no reset.
- **Jogos/cenários afetados:** não determinado — com blocos médios de ~1,6-2 instruções (docs: `jit.rs:95-98` "com ~1,6 instrução por bloco", `STATUS.md:12`), 400k blocos equivalem a ~600-800k eips distintos; jogos que tocam muito código (estratégias, RPGs grandes) ou com SMC frequente são os candidatos a cruzar o teto em runtime.
- **Como corrigir (alto nível):** evicção parcial por geração (ex.: quando atingir o teto, descartar a metade menos quente usando o histograma já existente `EMU_BLOCKHIST`), ou reset escalonado (invalidar N chunks por despacho); podar `fault_sites`/`fault_blocks`/`labs_addr_total` no descarte por época.
- **Referência técnica:** prática padrão (QEMU flush por página; DynamoRO region-based flush).
- **Nível de confiança:** Alto (código); impacto qualitativo.

### ACHADO-JIT-03: Verificação diferencial não compara a maioria das cadeias reais (skip por escrita de memória) e não cobre timing/HLE/não-determinismo
- **Categoria:** CPU-JIT (confiança de corretude)
- **Severidade:** Média
- **Impacto esperado:** robustez/verificação — o selo "0 divergências em 500M instruções" (`docs/progress.md:1204-1206`) é condicionado: no modo comum, **toda cadeia que escreve memória é pulada da comparação** (`verify_skipped`), e cadeias que só leem ainda têm o replay afetado pelo estado pós-JIT em casos RMW. Não cobre: temporização (`rdtsc`/`emms`-timing), efeitos de HLE/dispositivos, memória escrita fora do escopo do snapshot (modo escopado = pilha+TEB), e comportamento dependente de estado externo não-determinístico.
- **Evidência:** `emu-core/src/lib.rs:5452-5470` (`let skip_cmp = self.jit...chain_wrote_mem()` → `if skip_cmp { self.verify_skipped += 1; ... continue; }` — com comentário sobre o falso positivo em 0x55acf9); contadores `verify_skipped`/`verify_noskip_gap`/`verify_lite_cmps` em `lib.rs:3051-3058`; comparação limitada a regs+FPU em `lib.rs:5566-5572` (`diverged = jit_after != interp_after || !fpu_eq(...)`) — XMM/MMX/MXCSR entram porque vivem em `Registers` (conversão em `jit.rs:3649-3662`), FPU comparada campo a campo em `lib.rs:42-49`; replay com undo log em `lib.rs:5513-5541`; SEH/timing fora do replay (o replay usa `interp.step` puro, `lib.rs:5528-5535`).
- **Descrição:** o verify é honesto sobre seus limites (documentação extensa), mas a fração de cadeias realmente comparadas num run não aparece nos documentos — só os contadores existem em runtime. Como o bloco médio termina em `call`/`push` (escreve pilha), o skip não é caso raro: é provavelmente o caso **dominante** (NÃO VERIFICADO numericamente — nenhum log publicado no repo mostra `verify_skipped` vs total).
- **Jogos/cenários afetados:** todos (é o mecanismo principal de garantia de corretude do JIT); especialmente cadeias com `call`/`push`/stores — justamente as mais complexas (metadados de flags + spill + encadeamento).
- **Como corrigir (alto nível):** (1) publicar a razão `verify_skipped/(verify_ok+verify_skipped)` junto com a claim de 0 divergências; (2) tornar o modo `NOSKIP` com snapshot escopado o default do verify de CI (o custo é o replay, não o snapshot); (3) adicionar um modo "shadow arena" (verify contra cópia da arena) para comparar também o estado de memória integral sem falso positivo.
- **Referência técnica:** differential testing de DBTs (DynamoRO/Valgrind `--tool=none` com VEX); não há semântica de ISA envolvida.
- **Nível de confiança:** Alto (mecânica lida no código); a fração numérica real é NÃO VERIFICADA.

### ACHADO-JIT-04: Resume de fault depende de lookup por PC; qualquer SIGSEGV dentro de `f()` é tratado como fault de guest (handler ignora `si_addr`)
- **Categoria:** CPU-JIT/Robustez
- **Severidade:** Média
- **Impacto esperado:** robustez — hoje o caminho está correto para o caso projetado (acesso guest inválido); mas um bug de codegen (instrução inválida/endereço errado gerado pelo próprio JIT) ou um SIGSEGV dentro do Rust chamado por código gerado (`chain_resolve`, `fpu_sync_lazy`) durante `JIT_ACTIVE=1` seria **misatribuído** como fault de guest: o resume usaria `(delta,count)` do fault-site anterior mais próximo → eip/estado possivelmente errados, corrompendo o guest em vez de abortar.
- **Evidência:** `jit.rs:1157-1177` — o handler não lê `si_addr` e só checa `JIT_ACTIVE > 0`; `jit.rs:2995-3007` — lookup `binary_search` nos `fault_sites` com fallback ao site anterior (`Err(i) => self.fault_sites[i-1].1`) e ao slot 13 (`Err(0)`); `jit.rs:3010-3029` — EIP de retomada por faixa de bloco pelo PC.
- **Descrição:** o desenho do precise resume é sólido para acessos guardados (todas as instruções que tocam memória têm guarda — `block.rs:4207-4215` e braços especiais em `block.rs:975-1072, 1139, 1246, 1312, 1390-1434`), e o fallback ao site anterior é correto enquanto **todo** fault host entre dois sites for de guest. A premissa quebra com bug de codegen/fault interno. Adicionalmente, o caminho "fault fora do JIT" restaura `SIG_DFL` e deixa a instrução refaltar (`jit.rs:1172-1176`) — funciona, mas depende de reexecução da instrução faultante.
- **Jogos/cenários afetados:** nenhum cenário de jogo identificado (o risco é de regressão de codegen); com o verify + testes diferenciais, o risco residual é baixo em prática.
- **Como corrigir (alto nível):** validar `si_addr` no handler contra a janela do guest (`mem_base..mem_base+4GiB`) e/ou contra as faixas de código compilado; fora delas, tratar como fault de host (log + `SIG_DFL` + re-raise). Opcionalmente, marcar os sites com opcode único e verificar.
- **Referência técnica:** `sigaction(2)`/`siginfo_t.si_addr`; prática de DBTs (Box64/FRONTEND checks de range).
- **Nível de confiança:** Alto (comportamento do handler); o cenário disparador é hipotético (regressão).

### ACHADO-JIT-05: Conjunto concreto de instruções/formas que o JIT não traduz (fallback ao interpretador)
- **Categoria:** CPU-JIT
- **Severidade:** Baixa
- **Impacto esperado:** compatibilidade/performance — as não-traduzidas executam corretamente no interpretador (referência semântica); o custo é despacho extra + cache negativo que evita re-tradução. O STATUS reporta ~0,5M de 1,5B instruções (0,03%) em fallback residual — mas a lista citada está desatualizada (ver ACHADO-JIT-06).
- **Evidência (liste-a por código):**
  - Refusal central: `supported()` — `block.rs:2496-2648`; qualquer `Insn` fora do match → `_ => false` (`block.rs:2647`) → `break` no laço (`block.rs:1454-1456`) → cache negativo (`jit.rs:2688-2693`).
  - Inteiras não traduzidas (presentes no decoder, ausentes em `block.rs` — busca global confirmada): `Rol`, `Ror` (`decode.rs:131,135`), `Shld`/`Shrd` (`decode.rs:183,189`), `BitTest` (bt/bts/btr/btc, `decode.rs:196`), `BitScan` (`decode.rs:203`), `Cmpxchg`, `Xadd`, `Cmpxchg8b` (`decode.rs:209-213`), `Bswap` (`decode.rs:216`), `PopRm` (`decode.rs:66-70`, com documento explícito: *"O JIT não traduz (cai para o interpretador)"*), `Enter` (`decode.rs:245`), `Int` (`decode.rs:218` — correto: syscalls/HLE precisam da Machine).
  - Limites de forma dentro das traduzidas: `imul` só a forma de 2/3 operandos com destino registrador (`block.rs:2630-2633` — a de 1 operando é tratada por braço próprio `block.rs:1415-1431`); `mov` mem→mem proibido (`block.rs:2570`); `lea` só DS/FS (`block.rs:2572`); `jcc` com `PF` (`jp/jnp`) e `be/a` sobre `add` não decididos nativamente (`block.rs:2407, 2418`); `inc/dec` seguidos de condições com CF dependem de commit/materialização (`block.rs:2452-2455`); SSE: `LoadDqa`/`StoreDqa` (movdqa/movdqu), 3DNow!, `Fxsave`/`Fxrstor`, `Prefetch`, `Clflush`, `Other` → `false` (`block.rs:2779, 2810-2811`); memória SSE só DS/FS (`sse_mem_ok`, `block.rs:2709-2711`).
  - OBS: o briefing/STATUS diziam "mul/div e shift por CL" como fallback — **hoje são traduzidos**: `emit_idiv`/`emit_div`/`emit_mul`/`emit_imul1` (`block.rs:4030-4196`, braços em `1388-1451`) e `ShiftCount::Cl` aceito (`block.rs:2625-2628`) com emissão por `%cl` (`block.rs:4497-4501`); x87 suportado **integralmente**, inclusive transcendentais via libm (`x87_supported(_) -> true`, `block.rs:2676-2678`; `emit_libm_call`, `block.rs:3407`).
- **Descrição:** a lista acima é o inventário real de recusa. Nada disso quebra corretude (o interpretador é a referência e o cache negativo evita re-tradução por visita — `jit.rs:84-92`).
- **Jogos/cenários afetados:** não determinado além dos docs — `docs/progress.md:1204-1206` diz que 99,7% das instruções dinamicamente executadas dos jogos de teste rodam no JIT; `bswap`/`bt`/`bswap`-class são comuns em codecs (Bink já aparece nos commits) e passariam ao interpretador quando ocorrerem.
- **Como corrigir (alto nível):** priorizar por histograma dinâmico real (`EMU_OPSTATS`): `bswap`, `bt/bts` (setcc-like), `movdqa/movdqu` (0 ocorrências em produção segundo `block.rs:2741-2743`, mas trivial de mapear em `Load`/`Store`), `shld/shrd` (micro-ops NEON disponíveis).
- **Referência técnica:** Intel SDM Vol. 2 (semântica de cada opcode); AArch64 ARM (equivalentes REV/RBIT, EXTR, SBFX).
- **Nível de confiança:** Alto.

### ACHADO-JIT-06: Documentação desatualizada sobre fallbacks residuais e sobre ALU com memória
- **Categoria:** CPU-JIT (docs)
- **Severidade:** Baixa
- **Impacto esperado:** manutenção/orientação de contribuidores — decisões de otimização baseadas no STATUS apontariam trabalho já feito.
- **Evidência:**
  - `STATUS.md:143` — *"fallback residual ~0,5M (x87 transcendental `fsin/fcos`, mul/div, shift por CL)"*: os commits `8f88ece` (2026-12-11, transcendentais via libm), `707357f` (IDIV nativo) e `35d59f3` (shift por CL nativo) antecedem o texto do STATUS (atualizado em `d50e34f`, 2026-12-13) e o código atual os traduz (ACHADO-JIT-05, evidências).
  - `tests/resume.rs:14-19` — *"O JIT nunca traduz ALU com operando de memória (`supported` exige reg/imm nos dois operandos)"*: falso hoje; `alu_ok` aceita um operando de memória (`block.rs:2517-2528`) e o design de metadados foi ajustado para isso (`block.rs:2482-2490`).
- **Descrição:** drift de documentação, não de código. O risco é duplo: alguém "corrigir" o que já está feito, ou confiar no comentário do `resume.rs` ao raciocinar sobre faults.
- **Jogos/cenários afetados:** nenhum (documentação).
- **Como corrigir (alto nível):** atualizar `STATUS.md` (residual real hoje: ALU 8/16 fora de padrão, `setcc`/`cmov` com formas não cobertas, `jcc` por PF/slot-9 em certos padrões, SSE DQA/3DNow/FXSAVE, inteiros 0F: rol/ror/shld/shrd/bt*/bsf/bsr/cmpxchg/xadd/bswap) e reescrever o cabeçalho do `resume.rs`.
- **Referência técnica:** n/a.
- **Nível de confiança:** Alto.

### ACHADO-JIT-07: Buraco de flags documentado no encadeamento (`sahf` como primeiro flag-setter) — comentário contradiz a mitigação existente
- **Categoria:** CPU-JIT (corretude potencial)
- **Severidade:** Baixa
- **Impacto esperado:** corretude — potencial leitura de flags obsoletas se um bloco cujo primeiro flag-setter é `sahf` fosse usado como alvo de cadeia; na leitura do código atual, a recusa por `entry_eflags` já fecha o caso (ver abaixo), mas o comentário do `jit.rs` trata o buraco como aberto ("follow-up").
- **Evidência:** `jit.rs:914-919` — *"…(`fcomi`/`fucomi` rodada 11) entram na mesma lista… (O `sahf` tem o mesmo buraco pré-existente e não está na lista — follow-up, fora do escopo desta rodada.)"*; porém `block.rs:1546-1553` seta `entry_eflags = true` para todo bloco contendo `Sahf | Lahf | Pushf(_)` com a justificativa *"o bloco não pode ser alvo de encadeamento"*, e o resolvedor recusa alvos com `entry_eflags` (`jit.rs:930-939`). Ambos os caminhos coexistem no código atual.
- **Descrição:** contradição entre comentário (buraco aberto) e código (recusa via `entry_eflags` que cobre blocos **com** sahf/lahf/pushf). A recusa por `entry_eflags` é mais ampla que a do `first_flag_kind` (bloco inteiro vs primeiro setter), então o caso `sahf` parece coberto; o que permanece é o custo de recusa (perf) e a ambiguidade documental. Um cenário residual teórico: cadeia cujo bloco de ENTRADA contém sahf após setter — tratado pelo mecanismo de commit (`block.rs:1496-1511`) ou término do bloco.
- **Jogos/cenários afetados:** não determinado; o teste diferencial `lahf_apos_add` (`block.rs:1497-1503` menciona) cobre parte do padrão.
- **Como corrigir (alto nível):** resolver a contradição — ou incluir `KIND_SAHF` na lista de recusa do resolvedor e apagar o comentário de follow-up, ou documentar que `entry_eflags` já cobre e apagar o comentário. Adicionar teste diferencial de cadeia `X; sahf; Y` com X escrevendo memória.
- **Referência técnica:** Intel SDM (SAHF escreve CF/ZF/AF/PF/DF/IF a partir de AH).
- **Nível de confiança:** Médio (leitura estática; sem teste dedicado — a equivalência das duas recusas não foi provada com execução).

### ACHADO-JIT-08: Regalloc EAX–EBX (X19–X22) e integração com SSE/x87 em cadeias — histórico de bug documentado e mitigado; cobertura do regalloc é parcial
- **Categoria:** CPU-JIT (corretude/performance)
- **Severidade:** Baixa (como estado atual; risco de regressão)
- **Impacto esperado:** performance — o regalloc só ativa em blocos **sem** SSE/x87, com ≥8 instruções e ≤1/3 de acessos à memória (`block.rs:692-705`); medido "neutro" no Antz (`STATUS.md:151-153`). A preocupação de "XMM não sincronizado no resolver" do briefing **não é um bug atual**: o sync de XMM/MMX fica no prólogo do próprio bloco SSE (roda em entrada pela cadeia e em elo remendado), não no resolvedor (`block.rs:818-847`); o resolvedor só media a FPU x87 (`jit.rs:947-959`).
- **Evidência:**
  - Bug histórico real documentado e corrigido: `jit.rs:960-973` — *"um flag stale fazia um elo não-regalloc->regalloc entrar pela chain_ptr com X19–X22 velhos (corrupção de heap determinística no Antz, 2026-12-10)"*; fix = alvos regalloc sempre entram pelo `ptr` (prólogo recarrega) + spill antes do `b` antecipado (`block.rs:3088-3094`).
  - Pré-scan conservador: `block.rs:616-706` (detecção de SSE/x87 continua além do `jcc` para não zerar XMM — comentário cita verify em 0x4c20cb no Antz).
  - `REGALLOC: bool = true` com A/B por env: `block.rs:7042`, `690-695`.
- **Descrição:** o design atual é defensivo (spill idempotente antes de cada salto; entrada de regalloc sempre pelo prólogo). Os invariantes estão bem documentados e cobertos por testes (`tests/resolve_patch.rs`, `chain_patch.rs`, `alloc.rs`). Risco restante: manutenção — qualquer novo emissor que escreva GPR guest sem passar por `store_op`/`insn_alloc_dst` pode reintroduzir staleness.
- **Jogos/cenários afetados:** nenhum cenário atual conhecido.
- **Como corrigir (alto nível):** nada urgente; adicionar um `debug_assert` de consistência (`alloc_dirty` coberto por spill em cada ponto de saída) e teste diferencial com cadeias mistas regalloc↔não-regalloc↔SSE rodando sob `EMU_REGALLOC=1`.
- **Referência técnica:** convenção AArch64 PCS (X19–X28 callee-saved) — ARM IHI 0059.
- **Nível de confiança:** Alto (estado atual), Médio (paridade de invariantes futura).

### ACHADO-JIT-09: Custo por acesso à memória e por despacho — oportunidades concretas
- **Categoria:** Performance
- **Severidade:** Média
- **Impacto esperado:** performance — o próprio STATUS aponta como "próximo passo" reduzir o custo por acesso à memória (`STATUS.md:152-153`).
- **Evidência e inventário dos custos observados:**
  1. **Guarda de fault por acesso:** 2 instruções host (`movz w17, packed` + `str`, `block.rs:2972-2989`) +, com regalloc, **spill dos GPRs sujos antes de cada guarda** (`emit_spill_alloc` chamado dentro de `emit_fault_guard`, `block.rs:2986-2989`; e no `emit_chain`, `block.rs:3094, 3105, 3128`).
  2. **Regsync por despacho:** `regs_to_array` escreve 23 slots zerados + 8 GPRs + MXCSR + **14 stores de endereços libm a cada despacho** (`jit.rs:3562-3617`); `array_to_regs` de volta (`jit.rs:3638-3662`); custo amostrado em `prof_regs_sync_*` (`jit.rs:241-247, 2817-2827, 3037-3047`). Os endereços libm são constantes do processo — podem ser gravados uma vez por chunk/probe, não por despacho.
  3. **EA recalculado por acesso** (com caches pequenos de base/índice em X15/X16 e formas LDUR/STUR/fold-ADD, `block.rs:6884-6905, 6922-7000`): não há materialização persistente de "host_addr = base + guest" para endereços quentes (a arena é contígua de 4 GiB — `emu-mem/src/lib.rs:16, 36-62` — então base+offset de 32 bits é sempre uma soma, mas o deslocamento por acesso ainda é 2-4 insns).
  4. **Blocos pequenos:** máximo de **64 bytes e 64 instruções** por bloco (`block.rs:876` + buffer de 64 bytes copiado pela Machine, `emu-core/src/lib.rs:5362-5375`) com média ~1,6-2 instruções (`jit.rs:95-98`) — alto número de despachos, mitigado pelo encadeamento (limite de 1024 insns/cadeia, `block.rs:517-525`).
  5. **Metadados de flags por setter:** até 5 stores (OPA/OPB/RES/KIND/FLAG_SIZE) por instrução que mexe em flags, com DCE por lookahead (`block.rs:883-895`) reduzindo o pior caso.
- **Oportunidades concretas (nível alto):**
  - **Eliminar a guarda runtime**: os fault sites já são registrados por PC na compilação (`jit.rs:3437-3443`); um mapa `host_pc → (delta,count)` construído no compile e consultado no fault dispensaria o `movz+str` por acesso (mantendo o spill regalloc só onde precisa). Economia estimada: 2 insns × cada acesso à memória (o mix `[memmix]` mostra milhões por 1B).
  - **Libm/constantes por chunk em vez de por despacho** (14 stores/despacho).
  - **Flags em registradores nativos**: manter NZCV e evitar a reconstrução `flags_to_x86` no fim de cadeias que não precisam de EFLAGS completo (já parcialmente feito com `sets_flags||W_KIND!=0`).
  - **Blocos maiores**: o teto de 64 bytes é artificial (buffer da Machine); estender para 128/256 bytes reduziria despachos (o encadeamento já paga SETUP em misses).
  - **Persistir cache de blocos entre runs** (o PGO `EMU_BLOCKHIST_HOT` já existe — `jit.rs:1700-1747` — e indica que o perfil é estável entre runs).
- **Jogos/cenários afetados:** Antz (perfil pesado de pilha: Morton, ~12 acessos por 15 instruções citado em `block.rs:2982-2985`); Madagascar.
- **Referência técnica:** técnicas de DBT (guard elision via PC-mapping; QEMU TCG evita guarda por acesso usando softmmu TLB).
- **Nível de confiança:** Alto (custos observados no código), Médio (estimativas de ganho).

### ACHADO-JIT-10: Robustez: invariantes frágeis controladas por auditoria manual e casamento de listas sem verificação estrutural
- **Categoria:** Robustez
- **Severidade:** Média
- **Impacto esperado:** robustez/manutenção — três acoplamentos podem produzir falha silenciosa em evolução futura:
  1. **Array `MaybeUninit` com auditoria manual de slots** (`jit.rs:3507-3566`): o comentário diz ser "exaustivo" e que "qualquer slot novo que o código gerado leia sem escrever antes PRECISA entrar nela"; a rede de segurança declarada é o verify+testes. Um slot esquecido = leitura de valor obsoleto do despacho anterior (não-determinístico).
  2. **Paridade `supported()` ↔ codegen**: variantes aceitas sem braço de emissão caem em `unreachable!()`/`panic!` na tradução (`block.rs:6356` "variante Sse aceita sem codegen", `2382`, `4607`, `4683`, `2231`) — um `panic` aqui aborta o processo do emulador em runtime (tradução acontece no caminho de jogo). O código é consciente (`block.rs:2806-2810` recusa 3DNow/FXSAVE justamente por isso), mas a paridade não é verificada estruturalmente (ex.: um enum-driven exhaustiveness check ou teste que traduza uma amostra de cada variante).
  3. **Estáticos mut do processo** (`JMP_BUF`, `JIT_ACTIVE`, `CHAIN_JIT`, `CHAIN_FPU`, `FAULT_PC`, `jit.rs:549-576`) — premissa de execução single-thread não imposta por tipo (um segundo `Machine` em outra host-thread quebraria silenciosamente). Além disso, `install_fault_handler` é `Once` **por processo**: um segundo `Machine` com JIT herdaria o handler apontando para o `JMP_BUF` da primeira execução.
- **Pontos sólidos observados:** W^X com mapeamento duplo e três métodos de fallback + probe em fork sem usar o alocador no filho (`jit.rs:1232-1592, 1766-1973`); `flush_icache` correto e usado em toda escrita de código; `Drop for Jit` → `invalidate` → `munmap`/`close` (`jit.rs:3501-3505`); OOM de mmap → `JitError::Alloc` → `try_run` devolve `Err` → `Machine` faz `unwrap_or(false)` e cai no interpretador (`emu-core/src/lib.rs:5473-5481`) — degradação segura (NÃO VERIFICADO sob pressão real de memória); `#![deny(unsafe_op_in_unsafe_fn)]`.
- **Jogos/cenários afetados:** nenhum hoje; riscos de regressão/evolução.
- **Como corrigir (alto nível):** (1) teste de tradução exaustiva por variante (`Sse`/`X87`/`Insn`) que garanta paridade com `supported()`; (2) empacotar os estáticos num struct `#[thread_local]`/contexto passado por parâmetro (o array já é passado — o `CHAIN_JIT` poderia virar campo do array); (3) `debug_assert` de slots zerados lidos (instrumentação de verify com poison value no modo debug).
- **Referência técnica:** Rust unsafe guidelines (invariantes manuais devem ter testes estruturais); Android JIT (ART usa dual-mapping + `Memfd` — mesmo padrão já adotado).
- **Nível de confiança:** Alto (observação), Médio (severidade — depende do ritmo de evolução).

### ACHADO-JIT-11: Threads guest compartilham um único JIT (cooperativo) — correto hoje, cimento para o futuro
- **Categoria:** CPU-JIT/Robustez
- **Severidade:** Baixa
- **Impacto esperado:** robustez futura — se o escalonador virar preemptivo multi-host-thread (ou se o processo passar a rodar 2 Machines), os estáticos (`CHAIN_JIT`, `JMP_BUF`, `JIT_ACTIVE`) e o handler global de SIGSEGV quebram; se permanecer cooperativo, o design atual é correto: o cache de blocos é por eip (independente de thread), TEB/pilha são por thread (`emu-core/src/lib.rs:7789-7810`) e a troca de thread ocorre fora do código gerado (a cadeia termina ao voltar ao despachante, que é quem alterna `ThreadCtx`).
- **Evidência:** `spawn_thread`/`ThreadCtx` (`emu-core/src/lib.rs:7700-7810, 3403`); um `Jit` por Machine (`jit: Option<Box<Jit>>`, `lib.rs:4912-4950`); estáticos documentados como single-thread (`jit.rs:549-576`); JNI chama `nativeStart` numa thread Kotlin dedicada e bloqueia (`emu-android-jni/src/lib.rs:900-906`).
- **Descrição:** nenhuma inconsistência atual identificada. Custo de perf futuro: um JIT por host-thread (com cache por thread) ou shard por eip com concorrência controlada.
- **Jogos/cenários afetados:** não determinado (depende de roadmap).
- **Como corrigir (alto nível):** se preemptividade entrar no escopo: mover os estáticos para um contexto por host-thread e instalar handler por thread (ou virar handler único com TLS); documentar a invariante.
- **Referência técnica:** padrões de DBT multithread (Box64/QEMU: MTTCG — TLB/blocos por vCPU).
- **Nível de confiança:** Alto (estado atual), Médio (impacto futuro).

### ACHADO-JIT-12: Cache negativo `dead` e tabela 512k — colisões custam apenas re-tradução (sem risco de bloco errado), mas o `dead` é apagado a cada reset
- **Categoria:** CPU-JIT (performance)
- **Severidade:** Baixa
- **Impacto esperado:** performance — correto por construção (chave inclui época da página e variante FPU, `jit.rs:84-92, 2688-2693`); colisão de slot na tabela direta só re-traduz ou desvia um pouco a mais (`jit.rs:85-91`). Nos resets (`invalidate` no teto), o `dead` é zerado — loops com fallback pagam re-tradução de novo até reconstruir o cache negativo (junto com o hitch do ACHADO-JIT-02).
- **Evidência:** `jit.rs:84-92` (doc do cache negativo e do custo de colisão), `2688-2693` (chave), `2519-2521` (reset no invalidate).
- **Descrição:** comportamento correto; observação para o custo composto do reset total.
- **Jogos/cenários afetados:** não determinado.
- **Como corrigir (alto nível):** junto com ACHADO-JIT-02 (evicção parcial preservaria o `dead`).
- **Referência técnica:** n/a.
- **Nível de confiança:** Alto.

---

## 3. O que NÃO foi analisado / NÃO VERIFICADO

- **Execução real (dinâmica):** não compilei nem rodei nada — todas as conclusões vêm de leitura estática. Números dinâmicos (fração real de `verify_skipped`, taxa de acerto do resolvedor, distribuição de tamanhos de bloco, freq. real de SMC indireto) são NÃO VERIFICADOS aqui; os docs citam medições (Antz 500M/1,5B; Madagascar 500M) que não reproduzi.
- **Paridade completa `supported()` ↔ emissores** (`emit_insn`/`emit_x87`/`emit_sse`): verifiquei os casos citados nos comentários, mas não enumerei as ~65 variantes `Sse` uma a uma contra o `emit_sse` (5.472-6.441) — um teste exaustivo não existe no repo (NÃO ENCONTRADO via busca por "todas as variantes").
- **Codificação AArch64 insn-por-insn** (`aarch64.rs`, 1.410 linhas): li estrutura e contratos (Asm, mem_mix, caches de EA); não re-verifiquei bit-patterns individuais contra o ARM ARM (os comentários dizem "conferido contra aarch64-linux-gnu-as" para o trampolim, `jit.rs:522-527`).
- **Corretude de `flags_to_x86` caso a caso** contra o interpretador: confirmei que usa as mesmas funções (`emu_cpu::flags`) e li os branches; não provei cada kind (adc/sbb de 8/16 bits, shift) por exaustão — os testes diferenciais (`tests/asm.rs`, `tests/differential.rs`) são a referência.
- **Comportamento sob OOM real** (mmap falhando por pressão de memória no Android) e sob `-Xmx`/LMK: apenas o caminho de erro estático foi lido.
- **Interação do handler de SIGSEGV com ART/debuggers Android** (restrições de signal em apps, crash handler do sistema capturando antes): não analisado.
- **`EMU_PROF`, `EMU_MEMCNT`, `EMU_BLOCKHIST`** e demais diagnósticos: li o mecanismo de emissão/leitura, não validei os números publicados.
- **QEMU/rotação de icache sob QEMU** (o código menciona medições sob QEMU, ex. `jit.rs:507-518`): não reproduzido.
- **`aarch64.rs` completo** e a matemática de `mov_imm_x64` (imediato de 64 bits multi-instrução): não auditada instrução a instrução.
- **Timings do verify NOSKIP_SNAP integral** (só o mecanismo foi lido).

---

## 4. Avaliação geral (resumo)

O JIT é um recompilador de blocos básicos com encadeamento agressivo, bem instrumentado e com evidência de engenharia incomum: quase toda decisão tem um comentário com a medição/divergência que a motivou, os invariantes de precise resume estão testados contra o interpretador (`tests/resume.rs`) e a verificação diferencial tem variantes escalonadas (noskip/snapshot). Os dois riscos estruturais reais encontrados são: (1) escritas do próprio código JIT não invalidam a época da página (SMC indireto — o caso direto é coberto estaticamente), e (2) a evicção é reset total aos 400 mil blocos, com hitch potencial. O restante são oportunidades de performance (guarda de fault por acesso, regsync por despacho, blocos de 64 bytes) e fragilidades de manutenção (array MaybeUninit auditado manualmente, paridade supported↔codegen, estáticos single-thread).
