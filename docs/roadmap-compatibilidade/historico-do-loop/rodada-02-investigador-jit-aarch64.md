# Investigador JIT — Rodada 2: codificador AArch64 e interação JIT↔threads

Sub-agente INVESTIGADOR-JIT-2 (Task 3-g) · mdg-emu @ 3e57071 · SÓ LEITURA (nada foi modificado no repo)

## Metodologia (importante para o Crítico)

1. **Leitura integral** de `crates/emu-cpu-jit/src/aarch64.rs` (1411 linhas) e leitura dirigida de `jit.rs` (3944), `block.rs` (7256), `emu-core/src/lib.rs` (9149), `emu-mem/src/lib.rs`, `emu-api/src/cpu.rs`, `emu-cpu/src/{decode,interp,x87}.rs` e `emu-cpu-jit/tests/`.
2. **Verificação independente de encodings**: para não depender só dos comentários do arquivo, compilei o `aarch64.rs` REAL como rlib fora do repo (`rustc --crate-type lib`, sem modificações) e gerei **210+ palavras** chamando cada emissor público com argumentos representativos + casos de borda; desmontei tudo com **capstone 5.0.7 (ARM64)**. Resultado: **todos os encodings decodificam corretamente, exceto dois** (`fcmp_s` e o no-op de `orrs_reg_w` — detalhados abaixo). Evidência bruta em `/tmp/a64check/{driver.rs,driver2.rs,words.txt,words2.txt}` (fora do repo).
3. Busca global (`rg`) antes de cada afirmação de ausência. Onde não houve prova, o achado diz **NÃO VERIFICADO**.

---

# Parte 1 — Codificador AArch64 (`aarch64.rs`)

## O que está CORRETO (verificado por capstone sobre o código real)

Cobertura da verificação (todas decodificam com a semântica esperada):

- **Movimento de imediato**: `movz_x/movk_x` (hw/LSL 0..48), `movz_w/movk_w`, `mov_imm_x/mov_imm_w/mov_imm_x64` (skip de movk zero-correto; `movz` zera o resto do registrador).
- **Aritmética/lógica**: `add/sub/adds/subs imm12`, `add_imm_x_lsl12` (base `0x91400000`, com `debug_assert`), `cmp_imm_x/cmp_reg_w`, `add/sub_reg_{w,x}`, `ands/orr/eor/and/bic_reg_w/x`.
- **Divisão/multiplicação**: `sdiv/udiv {w,x}` (`0x1AC00C00/0x1AC00800`), `mul_w/mul_x` (MADD com Ra=31), `smull_x/umull_x` (`0x9B207C00`/`0x9BA07C00` — conferidos).
- **Bitfield/shift**: `ubfm/sbfm_w` (UXTB/UXTH/SXTB/SXTH), `lsl/lsr/asr_imm_w`, `lsl/lsr/asr_reg_w` (LSLV/LSRV/ASRV), `ubfm_x/sbfm_x`, `lsr/lsl_imm_x` (LSL #0 → immr=64&63=0 correto), `sbfm_x(d,s,0,31)` = SXTW.
- **Loads/stores**: `ldr/str {w,x,b,h}` imediato (escala por tamanho), `ldur/stur {w,b,h}` (imm9 com sinal: -256/+255 corretos, com `debug_assert`), formas por registrador (`[Xn, Xm]`, option=LSL, `10` em [11:10]), `stp_x/ldp_x` (imm7 negativo correto via `& 0x7F`), `add_x_xtw` (UXTW), `add_w_lsl`.
- **Controle**: `b/bl` (imm26 com sinal), `b_cond/cbz_w/cbnz_w` (imm19; offset negativo ok), `br/blr/ret`, `adr_x` (fix do imm21 com sinal documentado na linha 466 — decode de ambos os sinais ok), `csel_x/csel_w` (cond em [15:12]), `patch_branch/patch_bcond` (máscaras preservam sinal).
- **Estado**: `mrs_nzcv` (`0xD53B4200`).
- **FP escalar**: `fadd/fsub/fmul/fdiv/fsqrt/fneg/fabs_d`, família `frint` (8 modos: N/M/P/Z, scalar+vetor — mapeamento mode 0=nearest-even,1=floor,2=ceil,3=trunc **correto** p/ RC x87), `fcmp/fcmpz_d/s` (ver nota no A64-1), `fcvt/s/d`, `scvtf/fcvtzs {w,x}×{s,d}`, `fmov_*`, `fcsel_s/d` (fix documentado da base `0x1E200C00` conferido por capstone).
- **NEON/SSE** (amostra de ~60 emissores): `fadd/fsub/fmul/fdiv/fsqrt/fmin/fmax/fcmeq/fcmgt/fcmge _v`, `and/orr/eor/bic/bsl/bit/mvn_v`, `addsub_v` (8 tamanhos), `cmeq/cmgt`, `uminmax/sminmax` (B/H/S), `sataddsub_v` (SQADD/UQADD/SQSUB/UQSUB), `urhadd/mul_v8h/mull_v` (8 variantes SMULL/UMULL/…2), `addp`, `sqxtn/sqxtun/xtn` (low/high), `scvtf/fcvtzs_v`, `sxtl(=sshll #0)/fcvtl/fcvtn`, `ldr/str q (imm+reg)`, `dup/ins/umov` (imm5 correto), `zip1/zip2/uzp1/ext`, `ushr/sshr/shl_v_imm` (immh:immb = 2·esize−shift correto), `ushl/sshl/uabd/uaddlp`, `movi_v4s_min` (= `movi v0.4s, #0x80, lsl #24` → 0x80000000/lane).
- **Coerência de cache para SMC** (positivo): `flush_icache` (jit.rs:1632-1651) emite `dc cvau` + `dsb ish` + `ic ivau` + `dsb ish` + `isb` — necessário e correto em AArch64 para código auto-modificado.

### A64-8 (INFO/positivo): instruções ausentes do codificador
- **Categoria:** Robustez (INFO)
- **Severidade:** Baixa (informativo)
- **Evidência:** `rg "prfm|brk|tbz|tbnz|dmb|icvau"` em `aarch64.rs` → só `dmb/dsb/isb` existem (via `asm!` em jit.rs:1643-1650); nenhum emissor `prfm`/`brk`/`tbz` no codificador.
- **Descrição:** o codificador não tem TBZ/TBNZ, PRFM nem BRK. Não é defeito hoje: `jcc` usa `csel`/`b.cond`/`cbz`, faults usam SIGSEGV+setjmp (jit.rs:553-576), e não há prefetch explícito. `prfm` seria um candidato futuro para os loads absolutos quentes (diagnóstico LABS/perf3 já mede a concentração).
- **Nível de confiança:** Alto.

---

## Problemas encontrados no codificador

### A64-1: `fcmp_s` tem bit16 perdido na base → compara com o registrador errado para rm par
- **Categoria:** CPU-JIT (codificador)
- **Severidade:** Média (latente — hoje o único chamador "acerta por acaso")
- **Impacto esperado:** correção silenciosamente errada de `comiss` (SSE single-precision compare) se o regalloc mudar ou se novos chamadores usarem rm par; em jogos, `comiss` é onipresente (comparações float→int, colisão, AI).
- **Evidência:** `aarch64.rs:955-957`:
  ```rust
  pub fn fcmp_s(&mut self, rn: u32, rm: u32) {
      self.emit(0x1E21_2000 | (rm << 16) | (rn << 5));
  ```
  A base `0x1E21_2000` já contém o bit16 (`0x212000 = bit21 + bit16 + bit13`) → campo Rm efetivo = `rm | 1`. Verificação capstone sobre o código real: `fcmp_s(0,2)` → **`fcmp s0, s3`** (deveria ser `fcmp s0, s2`); `fcmp_s(0,1)` → `fcmp s0, s1` (correto por coincidência, pois OR é idempotente no bit já setado). Contraste interno do próprio arquivo: `fcmpz_s` (aarch64.rs:960-962) usa base `0x1E20_2008` e decodifica `fcmp s0, #0.0` OK — as duas variantes single de FCMP são mutuamente inconsistentes; `fcmp_d` (`0x1E602000`, aarch64.rs:670-672) não tem o bit extra. É **a mesma classe de bug do fix documentado do `fcsel_s`** (aarch64.rs:964-970: "0x1E22 tinha o bit 17 setado e o rm saía como rm|2 — confirmado com capstone"), que não foi aplicado ao `fcmp_s`.
- **Uso atual:** único chamador = `block.rs:6065` (`Comis` single): `asm.fcmp_s(Q_A, Q_B)` com `Q_A=0, Q_B=1` (block.rs:504-505) — rm=1 (ímpar) ⇒ correto **por sorte**. Qualquer remapeamento de `Q_A/Q_B` ou novo chamador com rm par produz comparação contra o registrador vizinho.
- **Como corrigir (alto nível):** trocar a base para `0x1E20_2000` em `fcmp_s`; adicionar teste de encoding no `tests/asm.rs` (o arquivo já tem essa infraestrutura — ver `asm.rs:1283-1289`) e, idealmente, um probe capstone/QEMU para toda a família FP.
- **Referência técnica:** ARM ARM (Armv8-A) FCMP (Floating-point Compare, dp2, Rm em [20:16]); comparação com a correção interna já documentada do `fcsel_s`.
- **Nível de confiança:** Alto (capstone sobre palavras emitidas pelo código real).

### A64-2: `orrs_reg_w` emite ORR **sem flags** (o `1<<29` é no-op) — código morto com nome mentiroso
- **Categoria:** Robustez (higiene do codificador)
- **Severidade:** Baixa (nenhum chamador hoje — latente)
- **Impacto esperado:** se alguém começar a usar esperando "ORR com flags", o NZCV não é atualizado e o `jcc` seguinte leria flags velhas. **Não existe ORRS em AArch64** (entre lógicas só ANDS/BICS setam flags).
- **Evidência:** `aarch64.rs:324-327`:
  ```rust
  /// `ORRS Wd, Wn, Wm` (com flags).
  pub fn orrs_reg_w(&mut self, rd: u32, rn: u32, rm: u32) {
      self.emit(0x2A00_0000 | (1 << 29) | (rm << 16) | (rn << 5) | rd);
  ```
  A base `0x2A000000` **já tem bit29 setado** (opc=01 para ORR) → `| (1<<29)` não muda nada. Capstone sobre o código real: `orrs_reg_w(0,1,2)` → **`orr w0, w1, w2`** (sem flags), idêntico a `orr_reg_w(0,1,2)`. `rg "orrs_reg_w"` em todo o repo: só a definição — **zero chamadores** (código morto).
- **Como corrigir (alto nível):** remover a função, ou renomear/comentar explicitamente que A64 não tem ORRS e que `ands_reg_w` é o único setter de flags lógico suportado.
- **Referência técnica:** ARM ARM, Logical (shifted register): opc=00 AND/01 ORR/10 EOR/11 ANDS (S="flags" só em opc=11).
- **Nível de confiança:** Alto.

### A64-3: imediatos mascarados/truncados sem `debug_assert` — classe de bug que já ocorreu (`and_imm` → `jit-x87-findings.md §5`)
- **Categoria:** Robustez (codificador)
- **Severidade:** Baixa (callers atuais respeitam os limites) — potencial de virar Média com qualquer refactor do EA
- **Impacto esperado:** truncamento silencioso de deslocamento/imediato → acesso à memória/EA errado, difícil de rastrear.
- **Evidência** (capstone sobre o código real):
  - `add_imm_x(0,1,0x1000)` → **`add x0, x1, #0`** (aarch64.rs:188-190, `& 0xFFF` sem assert);
  - `cmp_imm_x(1,0x1000)` → **`cmp x1, #0`** (aarch64.rs:1384-1386);
  - `ldr_w(0,1,0x4004)` → **`ldr w0, [x1, #4]`** e `ldr_w(0,1,5)` → `[x1, #4]` (aarch64.rs:335-337, `imm/4` sem assert de alinhamento/faixa);
  - `ldrh_w(0,1,3)` → **`ldrh w0, [x1, #2]`** (aarch64.rs:410-412).
  Mesmo padrão em `add_imm_w/adds_imm_w/sub_imm_w/subs_imm_w` (máscara 0xFFF), `ldrb/strb` (& 0xFFF), `stp_x/ldp_x` (& 0x7F, faixa ±512 sem assert), `cbz_w/cbnz_w/b_cond/patch_bcond` (imm19 ±1MB sem assert — blocos são ≪1MB, risco teórico).
  **Contraste:** `add_imm_x_lsl12` (aarch64.rs:198), `ldur/stur_*` (345/353/360/367/373/379) e `ldr_d/str_d/ldr_s/str_s/ldr_h/str_h/ldr_q/str_q` (732/738/744/750/758/766/848/854) **têm** `debug_assert` — a disciplina é inconsistente.
  **Callers atuais seguros:** `emit_ea_abs_add` (block.rs:6442-6450) guarda `d ≤ 0xFFF`; `cmp_imm_x` com 127 (block.rs:6016) e offset de setup (block.rs:3171); `add_imm_w` com contadores pequenos (block.rs:1696/1749); `stp_x` com 0/16/-16 (block.rs:791-792/866).
  Precedente documentado: aarch64.rs:569-575 registra que a versão antiga de `and_imm_w` colocava o valor no campo `imms` e `& 7` virava máscara `0xFF` (top da FPU fora do array) — exatamente o tipo de erro que asserts de encoding teriam pego.
- **Como corrigir (alto nível):** adicionar `debug_assert!(imm <= 0xFFF)` nos imediatos 12 bits, `debug_assert!(imm % scale == 0 && range)` nas formas escaladas e assert de faixa em stp/ldp/cbz/b.cond; é custo zero em release.
- **Nível de confiança:** Alto (capstone) para a ausência de asserts; Médio para "nenhum caller atual passa valor fora de faixa" (varredura de callers feita, mas não exaustiva com todos os helpers intermediários).

### A64-4: `uminmax_v`/`sminmax_v` com `size=3` (2D) emitem encoding NÃO ALOCADO
- **Categoria:** Robustez (codificador)
- **Severidade:** Baixa (nenhum caller com size 3 hoje)
- **Impacto esperado:** SIGILL no host se um dia `pmaxsq`-like (2D) for traduzido; o SIGILL escaparia do setjmp (não é SIGSEGV).
- **Evidência:** `aarch64.rs:1040-1049` aceita `size` 0..=3, mas UMIN/UMAX/SMIN/SMAX vetoriais **não têm forma 2D** no ARMv8 (só B/H/S). Capstone sobre o código real: `uminmax_v(size=3)` e `sminmax_v(size=3)` → **não decodificam** (encoding não alocado); size 0..2 → `umin/smin/umax/smax v*.16b/8h/4s` OK. Callers: `block.rs:5935` (size 0 — pmaxub/pminub) e `block.rs:5932` (size 1 — pmaxsw/pminsw); `tests/asm.rs:1283-1289` idem.
- **Como corrigir (alto nível):** `debug_assert!(size <= 2)` nas duas funções.
- **Referência técnica:** ARM ARM, UMIN/UMAX/SMIN/SMAX (Advanced SIMD) — sizes B/H/S apenas.
- **Nível de confiança:** Alto.

### A64-5 (INFO): `UMULH` evitado por "retornar 0 no dispositivo" — workaround correto, diagnóstico histórico questionável
- **Categoria:** Performance/INFO
- **Severidade:** Baixa
- **Evidência:** `aarch64.rs:264-269`: "Nota: UMULH medido retornando 0 em dispositivo (encoding conferida via capstone) — usar UMULL." O workaround `umull_x` + `lsr_imm_x` (decode capstone OK) está funcionalmente correto, custa 1 insn extra por `imul` longo.
- **Descrição:** UMULH (`0x9BC07C00`) é ARMv8.0 base e funciona em qualquer AArch64 real; "retornar 0" no device indica encoding errado na época da medição, não limitação de hardware. Não é bug hoje (o caminho UMULL está verificado), mas o comentário registra uma conclusão errada sobre a ISA.
- **Nível de confiança:** Alto sobre o que o comentário diz; a causa raiz do "0" é NÃO VERIFICADA (sem acesso ao device).

---

# Parte 2 — Interação JIT ↔ escalonador de threads (emu-core)

Respostas diretas às 3 perguntas do Crítico:

**(a) O JIT mantém estado por thread ou global?**
**Global** (com ressalva THR-1). A instância `Jit` é única (`Machine.jit: Option<Box<Jit>>`, emu-core lib.rs:5453/5466) e os statics de execução são globais e assumem **execução single-thread**: `JMP_BUF`/`FAULT_PC`/`JIT_ACTIVE` (jit.rs:553-562), `CHAIN_JIT`/`CHAIN_FPU` ("execução single-thread; `run_block` seta antes de chamar o código", jit.rs:566-576). O estado dos registradores **não** vive no JIT: cada despacho monta um `regarray` local a partir do `Registers` do chamador (`run_block`, jit.rs:2822 `regs_to_array(regs)`) e devolve via `array_to_regs` (jit.rs:3638-3655), que sincroniza GPRs, **EIP, EFLAGS (slot 9)**, XMM/MMX/MXCSR. Como as threads guest são cooperativas dentro de um único host thread, os statics não correm risco hoje.

**(b) Um switch no meio de um bloco JIT (thunk HLE que dorme) preserva regs/flags?**
O switch **não pode acontecer no meio de um despacho JIT** — e isso é o que o design garante:
- Blocos traduzidos **terminam** em `call`/`jmp`/`ret`: "O bloco não desvia nativamente para o alvo: no caminho tomado ele grava o EIP-alvo e retorna" (block.rs:904-908 e o epílogo com `final_eip`/`dynamic_eip` em block.rs:739-745). O código gerado nunca chama HLE.
- Os únicos call-outs do código gerado são `chain_resolve` (jit.rs:659-947, que só lê estado do `Jit`, remenda/valida época — não toca guest nem dorme) e `fpu_sync_lazy` (helper puro, jit.rs:2880-2882). O handler de fault só faz longjmp.
- No loop principal, o check de **thunk HLE precede** o despacho JIT: `call_hle(...)` + `continue` antes do bloco `if self.jit.is_some()` (emu-core lib.rs:5290-5324 → 5363). `Sleep`/`WaitForSingleObject` bloqueiam via estado da thread (`state=1`, `wait_deadline_micros`) no escalonador (lib.rs:4636-4770), sempre **entre** despachos.
- Preservação: `schedule_threads` salva `threads[cur].regs = self.regs` (lib.rs:4699/4711) e restaura `self.regs = threads[idx].regs` (4727/4757) — cópia completa de `Registers` (emu-api cpu.rs:11-47: GPRs, eflags, segs, fs_base/gs_base, **xmm, mxcsr, mm**). EFLAGS sincronizados do NZCV pelo epílogo (array_to_regs slot 9). ⇒ **regs/flags preservados**, com a exceção da FPU x87 (THR-1).

**(c) Cache de blocos compartilhado entre threads é seguro?**
**Sim, para valores de registradores** — o ponto-chave é que um bloco não "assume" valores:
- O prólogo comum **recarrega** os GPRs guest dos slots a cada despacho (block.rs:777-807: guarda `W_SAVED_MARK` no slot 46 do `regarray` **local do despacho** + `ldr_w(alloc_reg32(0..3))`); a marca "já salvo X19–X22" morre com o `regarray`, não vaza entre threads.
- O sync lazy de XMM/MM/X87 copia dos ponteiros do `Registers` **do despacho atual** (jit.rs:2831-2836, block.rs:820-896).
- Elos encadeados (`bl`→`b` remendado) codificam endereços de código, não valores; o `chain_resolve` revalida a época da página do **alvo** antes de reusar (jit.rs:731-740 e 943-947).
- O cache negativo `dead[s]` é chaveado por (eip, page_epoch, variante-FPU) — independente de thread (jit.rs:2688-2692).
⇒ thread B entrando em bloco traduzido pela thread A funciona, **exceto** pelos dois gaps abaixo (THR-1 e THR-2; o gap de época multi-página é o JIT-13).

### THR-1: estado x87 (FPU) é GLOBAL — não é salvo/restaurado por thread (Windows salva FPU por thread)
- **Categoria:** CPU-JIT / correção de semântica Windows
- **Severidade:** Alta
- **Impacto esperado:** corrupção de estado FP em qualquer jogo com duas threads guest ativas usando x87 (thread de áudio/streaming FP + main). Inconsistência adicional: MMX é per-thread (está em `Registers`, cpu.rs:45-47) mas o x87 que o alias é global.
- **Evidência:**
  - `ThreadCtx` (emu-core lib.rs:3403-3433) tem `regs: emu_api::cpu::Registers`, state, stack_base, teb… **nenhum campo de FPU**.
  - `Registers` (emu-api/src/cpu.rs:11-47) contém GPRs/eflags/segs/xmm/mxcsr/mm — **sem x87**.
  - O switch (lib.rs:4695-4727) copia só `Registers`; `self.interp.fpu` não é tocado.
  - O interpretador e o JIT compartilham o mesmo arquivo: `jit.try_run_fpu(&mut self.regs, …, &mut self.interp.fpu)` (lib.rs:5455-5463; idem 5662 e 8230); o JIT sincroniza os slots 22..=44 a partir dessa FPU global (jit.rs:2837-2864, block.rs:883-896).
- **Descrição:** no Windows real o contexto de FPU (ST0–ST7, top, CW/SW/tag, e o alias MMX) pertence à thread — o SO salva/restaura no switch. Aqui, se a thread A faz `fld`/`fmul` e cede a vez, a thread B herda a pilha/top/CW de A e vice-versa; flags C0–C3, top e control word (incl. RC do achado CPU-24) vazam entre threads. XMM/MMX ficam corretos por thread, o que torna o bug sutil (metade do estado FP consistente, metade não).
- **Jogos/cenários afetados:** não determinado (depende do alvo); risco real em engines da era com worker threads de float (mixers, culling, streaming). Madagascar/Batman/Spongebob têm threads worker (testes win32_threads/msg_queue existem), uso FP concorrente NÃO VERIFICADO.
- **Como corrigir (alto nível):** mover o estado x87 para `ThreadCtx` (ou para dentro de `Registers`), salvar/restaurar no `schedule_threads` e no `spawn_thread`; o JIT já recebe `&mut Fpu` por despacho, então a mudança é contida.
- **Referência técnica:** Intel SDM Vol.3 §18.4 (FPU state é parte do context switch por thread); Win32 `CONTEXT` inclui `FloatSave`.
- **Nível de confiança:** Alto sobre o código (evidência de linha); Médio sobre o impacto real nos jogos atuais (sem trace comprovando x87 concorrente).

### THR-2: fatia de escalonamento conta *iterações do loop* (despachos JIT), não instruções guest
- **Categoria:** Performance/fidelidade de escalonamento
- **Severidade:** Baixa
- **Impacto esperado:** sob JIT, uma iteração = **uma cadeia inteira de blocos** (que pode executar centenas de instruções guest), então o quantum efetivo por thread se torna "N cadeias" em vez de ~20k instruções — balanceamento entre threads distorcido vs Windows (e vs o modo interpretador).
- **Evidência:** `THREAD_SLICE: u64 = 20_000` (lib.rs:82) com comentário "troca de thread a cada `THREAD_SLICE` instruções" (lib.rs:4970-4972), mas o contador é `slice += 1` **por iteração** do loop (lib.rs:5081-5086) — e cada iteração com JIT executa um despacho inteiro (jit.rs:2798-2801: "Cada chamada aqui é UM despacho — e executa uma cadeia inteira").
- **Como corrigir (alto nível):** contar `covered` (instruções guest do despacho, já retornado pelo JIT) no slice.
- **Nível de confiança:** Alto sobre a mecânica; impacto em fairness NÃO VERIFICADO quantitativamente.

---

# Parte 3 — Novos achados CPU/JIT (verificação própria da Rodada 2)

### CPU-23: CBW (`0x66 0x98`) executado como CWDE — AH nunca derivado de AL
- **Categoria:** CPU
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — resultados errados (byte alto de AX sem sinal de AL) em código que usa CBW (asm hand-written, CRT/16-bit legado, extensão char→short); falha silenciosa.
- **Evidência (verificada):**
  - Decodificador: `0x98 => Insn::Cwde` (decode.rs:2956) **sem qualquer checagem de `d.op16`** — o prefixo 0x66 só seta `d.op16 = true` (decode.rs:2525-2526) e não há variante CBW: `rg "Cbw"` em `emu-cpu/` e `emu-cpu-jit/` → **zero ocorrências**.
  - Interpretador: `Insn::Cwde => { regs.eax = (regs.eax as i16 as i32) as u32; }` (interp.rs:1013-1015) — sempre sext16(AX)→EAX.
  - JIT: mesmo comportamento — `Insn::Cwde` emite `sbfm_w(X_VAL, r, 0, 15)` (= SXTH de AX) + store 32 bits (block.rs:4729-4734).
- **Descrição:** hardware: `66 98` = CBW (`AX = sext8(AL)`; bits 31:16 de EAX intactos). Emulador: CWDE (`EAX = sext16(AX)`). Diferença: o AH resultante não é o sinal de AL, e os bits 31:16 de EAX são zerados/sinalizados indevidamente.
- **Jogos/cenários afetados:** não determinado (CBW em código 32-bit MSVC é menos comum que movsx, mas ocorre em asm/CRT embutido).
- **Como corrigir (alto nível):** adicionar `Insn::Cbw` no decode quando `d.op16 && op == 0x98` e implementar `ax = (al as i8) as i16` (interp + JIT; o JIT pode emitir `sbfm_w` nos bits 8..15 mantendo bits altos).
- **Referência técnica:** Intel SDM Vol.2, CBW/CWDE (opcode 98 com/sem prefixo 66).
- **Nível de confiança:** Alto.

### CPU-24: FIST/FISTP trunca sempre (cast Rust), ignorando o RC do control word
- **Categoria:** CPU
- **Severidade:** Média
- **Impacto esperado:** ±1 em conversões float→int onde o código guest depende do RC default **round-to-nearest-even** (arredondamento de coordenadas/subpixels, sprites, timing); divergência silenciosa, pior com valores negativos (−3.5 → −3 no emu, −4 no hardware).
- **Evidência (verificada):**
  - `fn write_x87(..., _integer: bool)` — o parâmetro de "store inteiro" é **ignorado** (interp.rs:71-77, underscore).
  - `I16 => { let i = v as i32; mem.write_u16(...) }` (interp.rs:89-91); `I32 => { let i = v as i32; … }` (93-95); `I64 => { let i = v as i64 as u64; … }` (97-100). Cast `as` em Rust = **round-toward-zero**, sempre.
  - Chamadores: `write_x87(..., integer)?` nos stores x87 de memória (interp.rs:2649/2657 — `fist/fistp` via `X87::Store/StorePop` com kind I16/I32/I64).
  - Não há leitura de RC em nenhum caminho de store inteiro (`rg -i "rounding|control_word"` em interp.rs só bate em SSE `cvt*` e `frndint`-adjacentes).
- **Descrição:** o hardware arredonda FIST/FISTP conforme o RC do control word; **default após fninit/ reset = 00b = round-to-nearest-even** (Intel SDM). Ex.: 3.5 → 4 (HW) vs 3 (emu); 2.5 → 2 (ambos); −2.5 → −2 (ambos); −3.5 → −4 (HW) vs −3 (emu). Nota adicional: para valores fora da faixa/NaN o hardware grava o "integer indefinite" (0x8000…) com #I mascarado; o emu aplica o cast saturante do Rust e depois trunca a largura (I16: `v as i32` → `write_u16`).
- **Jogos/cenários afetados:** não determinado; relevante quando o guest usa fistp com RC default para arredondar (padrão em rotinas de rasterização/timing hand-optimized). Compiladores MSVC para cast C `(int)` usam fnstcw/fldcw para RC chop (nesse caso o emu coincide) — o risco é o uso direto com RC default.
- **Como corrigir (alto nível):** usar o RC do `fpu.control_word` bits 10-11 no `write_x87` quando `_integer` (RNE = `round_ties_even`, floor = `floor`, ceil = `ceil`, chop = `trunc`); alternativamente por valor (2·f−(f%1)…) sem branches pesados.
- **Referência técnica:** Intel SDM Vol.1 §8.1.3 (x87 FPU Control Word, campo RC) e §10.4.1; semântica FISTP.
- **Nível de confiança:** Alto (semântica Rust/SDM inequívoca).

### CPU-25: nenhum teste para DIV/IDIV (e os que existem de string ops são condicionais a host AArch64) — e o IDIV tem bugs reais que testes pegariam
- **Categoria:** Robustez (testes)
- **Severidade:** Alta (por causa das divergências abaixo, não só da ausência de testes)
- **Impacto esperado:** robustez — comportamento errado/crash silencioso exatamente nas instruções mais usadas por RNG física/AI dos jogos da era.
- **Evidência (verificada):**
  - `rg -i "\bdiv\b|\bidiv\b"` em `crates/emu-cpu/tests/` e `crates/emu-cpu-jit/tests/`: **nenhum teste** de DIV/IDIV inteiro (matches são `fdiv`, comentário sobre `__aulldiv` e "índice div 8").
  - String ops: **retificação da pré-verificação** — os testes existem no JIT differential: `diferencial_rep_movs_stos_lods` (differential.rs:418) e `diferencial_cmps_scas_string` (differential.rs:1849: repne scasb/repe cmpsb/cmpsb/std). Porém (i) não há teste de string ops no nível do interpretador (`emu-cpu/tests`) e (ii) esses testes **não rodam** a menos que `MDG_JIT_EXEC=1` e `probe_exec_support()` (differential.rs:438-442) — em host x86 eles retornam silenciosamente, então a "cobertura" efetiva em CI x86 é zero.
  - Bugs reais no caminho IDIV que testes de divisão pegariam de imediato:
    1. **IDIV r/m8 com divisor negativo errado**: `let b = Self::read_op(&op, size, mem, regs)? as i32;` (interp.rs:737) — `read_op` para size 1 retorna o byte **zero-extendido** (interp.rs:301-306: `Reg8 → reg8_get`, `Mem size 1 → read_u8 → u32::from`); o divisor de IDIV 8-bit deveria ser **sign-extendido** (0xFF = −1, não 255). O dividendo até é sinalizado (`regs.eax as i16`, interp.rs:746), o divisor não.
    2. **Overflow de quociente não levanta #DE**: 32-bit `let q = dividend / b as u64; … regs.eax = q as u32;` (interp.rs:728-732) trunca silenciosamente quando `dividend/b ≥ 2^32` (hardware: #DE); o caso 8-bit DIV tem check (718-724), o 16/32 e o IDIV não.
    3. **`INT64_MIN / -1` faz pânico do Rust**: interp.rs:752-754 (`dividend as i64 / divisor as i64` sem guarda) — hardware levanta #DE (exceção guest, SEH); o emulador **aborta** com panic.
- **Jogos/cenários afetados:** não determinado; divisões com EDX:EAX não normalizado (erro clássico de código guest) hoje viram truncamento silencioso ou crash do emulador em vez de SEH `EXCEPTION_INT_DIVIDE_BY_ZERO` (0xC0000094) — o handler guest nem chega a rodar.
- **Como corrigir (alto nível):** (a) sign-extendir divisor em IDIV 8-bit; (b) checar faixa de quociente 16/32-bit e levantar `Exception{0xC000_0094}`; (c) guardar `INT64_MIN / -1` → `0xC000_0094`; (d) adicionar testes de div/idiv (incl. casos de borda acima) em `emu-cpu/tests` e cenários differential no JIT.
- **Referência técnica:** Intel SDM Vol.2, DIV/IDIV — condição de #DE (quociente fora de faixa, divisor 0); r/m8 de IDIV é **com sinal**.
- **Nível de confiança:** Alto.

### CPU-26: `X87::CompareInt` ignora `unord` e mapeia NaN para "Less" — FUCOMI/FUCOMIP sem efeito e flags de NaN errados
- **Categoria:** CPU (x87)
- **Severidade:** Média
- **Impacto esperado:** compatibilidade em caminhos que testam NaN/unordered via fcomi/fucomi (ex.: sanitização de float, LOD de distâncias com inf/NaN); resultado silenciosamente diferente.
- **Evidência (verificada):**
  - O campo existe: `CompareInt { i: u8, pop: bool, unord: bool }` (x87.rs:86) — `unord` distingue fcomi (0) de fucomi/fucomip (1).
  - O handler o descarta: `X87::CompareInt { i, pop, .. } => { let ord = fpu.compare(i); let (cf, zf, pf) = match ord { Greater => (0,0,0), Less => (1,0,0), Equal => (0,1,0) } … }` (interp.rs:2726-2740) — `..` ignora `unord`, e o match não tem braço de unordered.
  - `fpu.compare`/`compare_values` (x87.rs:301-335): NaN → `set_cc(false, true, true)` e **retorna `Ordering::Less`** → flags finais do guest: CF=1, ZF=0, PF=0.
  - Hardware: tanto `fcomi` quanto `fucomi` com NaN (masked) setam **ZF=CF=PF=1** ("unordered"); `fcomi` adicionalmente levanta #IA se não mascarado (diferença que o campo `unord` existiria para representar).
- **Jogos/cenários afetados:** não determinado; NaN/Inf aparecem em física/LOD/clip; código tipo `fucomi + jp` (testa unordered) não detecta unordered (PF=0).
- **Como corrigir (alto nível):** `compare` deveria retornar um estado de 4 valores (gt/lt/eq/unordered) ou `(Ordering, bool)`: no unordered setar CF=ZF=PF=1 e, quando `unord == false` (fcomi) e não-mascarado, levantar #IA; `fucomi` com QNaN não levanta #IA.
- **Referência técnica:** Intel SDM Vol.1 §10.3.4 (C0/C2/C3 e "unordered"), Vol.2 FCOMI/FUCOMI — ZF/PF/CF=111 quando unordered.
- **Nível de confiança:** Alto.

### JIT-13: revalidação de bloco só checa a época da página do EIP de entrada — bloco que cruza fronteira de 4 KiB pode executar código obsoleto de outra página
- **Categoria:** CPU-JIT (correção SMC)
- **Severidade:** Média
- **Impacto esperado:** execução de código AArch64 obsoleto (comportamento inexplicável/crash) no cenário estreito: eip a ≤64 bytes do fim da página + escrita auto-modificadora na página **seguinte** + bloco contendo instrução traduzida da página seguinte. O mesmo tipo de bug que o fix da época já resolveu ("fault em 0x5614e4", jit.rs:2636-2638).
- **Evidência (verificada):**
  - Checagem de cache-hit: `c.eip == regs.eip` (jit.rs:2635) e `if c.page_epoch == page_epoch` (jit.rs:2641) — **uma** época só.
  - A época vem da página de entrada: `let page_epoch = self.mem.page_write_epoch(self.regs.eip);` (emu-core lib.rs:5365) e `page_write_epoch(addr) = write_epoch[addr/4096]` (emu-mem lib.rs:169-176) — contador **por página**.
  - Blocos podem conter instruções da página seguinte: a janela de código é 64 bytes (lib.rs:5364 `let mut code = [0u8; 64]` + `mem.read(eip, &mut code)`), e o tradutor **não para na fronteira** (`while pos < code.len() && count < 64`, block.rs:876-880; não há check de página no loop).
  - O caminho de **cadeia** valida a época da página do **alvo** (jit.rs:731-740 e 943-947) — cobre o alvo, mas também com uma página só (mesmo gap para alvos que cruzam fronteira).
  - Não há varredura da tabela de épocas pelas páginas tocadas pelo bloco (a tabela é exposta para isso: `write_epoch_table` emu-mem lib.rs:182-184 é usada apenas nos statics do resolver).
- **Descrição:** um write guest na página N+1 bumpa `write_epoch[N+1]`, mas o bloco compilado a partir de eip∈N (com instruções de N+1) só revalida `write_epoch[N]` → continua executando a tradução antiga das instruções que moram em N+1. O `is_cached` do caminho quente tem a mesma checagem de página única (jit.rs:2498-2506).
- **Jogos/cenários afetados:** não determinado; exige SMC cross-page (instaladores de hooks/descompressores de código dentro de 64 bytes da fronteira). Raro, mas consequência severa quando ocorre.
- **Como corrigir (alto nível):** guardar no `Block` a lista de páginas 4 KiB cobertas pelo window (ou `min/max eip` das instruções) e revalidar todas na cache-hit (leitura O(1..2) da tabela exposta por `write_epoch_table`); o `chain_resolve` pode reusar o mesmo campo.
- **Referência técnica:** ARM ARM B2.3 (coerência I/D requer IC IVAU — já correta em jit.rs:1632-1651); o problema aqui é de invalidação lógica, não de cache.
- **Nível de confiança:** Alto sobre a mecânica (todas as linhas verificadas); Médio sobre a frequência real nos jogos alvo.

---

## Resumo executivo

| ID | Título | Severidade | Evidência-chave |
|----|--------|-----------|-----------------|
| A64-1 | `fcmp_s` base com bit16 → `fcmp s0, s(rm|1)` (capstone: `fcmp_s(0,2)` → `s3`) | Média (latente) | aarch64.rs:955-957; único caller block.rs:6065 com rm=1 |
| A64-2 | `orrs_reg_w` = ORR sem flags (no-op de `1<<29`); sem chamadores | Baixa | aarch64.rs:324-327 |
| A64-3 | imediatos truncados sem assert (add/cmp imm12, ldr/ldrh escalados, stp/ldp, b.cond) | Baixa | capstone: `add_imm_x(0x1000)` → `#0`; `ldr_w(0x4004)` → `#4` |
| A64-4 | `uminmax/sminmax` size=3 → encoding não alocado (SIGILL latente) | Baixa | aarch64.rs:1040-1049; callers só size 0/1 |
| A64-5 | Comentário UMULH ("retorna 0 no device") registra conclusão errada de ISA | Baixa/INFO | aarch64.rs:264-269 |
| A64-8 | Sem tbz/tbnz/prfm/brk (ok hoje); `flush_icache` dc cvau/ic ivau/dsb/isb correto | INFO | jit.rs:1632-1651 |
| THR-1 | FPU x87 global não é salva por thread (XMM/MMX são) | **Alta** | ThreadCtx lib.rs:3403-3433; interp.fpu compartilhado lib.rs:5455-5463 |
| THR-2 | Quantum conta despachos JIT, não instruções guest | Baixa | lib.rs:82, 5081-5086 vs jit.rs:2798-2801 |
| CPU-23 | `66 98` (CBW) executa CWDE (interp+JIT) | Média | decode.rs:2956; interp.rs:1013-1015; block.rs:4729-4734 |
| CPU-24 | FIST/FISTP trunca (cast Rust), ignora RC (default HW = RNE) | Média | interp.rs:71-77, 89/93/97, 2649/2657 |
| CPU-25 | Zero testes DIV/IDIV; IDIV 8-bit divisor sem sign-extend, #DE ausente, `MIN/-1` panica; testes de string ops só no differential condicional a `MDG_JIT_EXEC` | **Alta** | interp.rs:737-758, 292-306; differential.rs:418/1849/438-442 |
| CPU-26 | CompareInt ignora `unord`; NaN → CF=1/ZF=0/PF=0 (HW: ZF=PF=CF=1) | Média | x87.rs:86, 316-335; interp.rs:2726-2740 |
| JIT-13 | Revalidação só da página do eip de entrada; blocos podem ter código da página seguinte (janela 64 B sem stop de fronteira) | Média | jit.rs:2631-2644, 2498-2506, 731-740/943; lib.rs:5364-5365; block.rs:876-880 |

**Veredito sobre a qualidade do codificador AArch64:** excelente para um assembler manual sem dependências — dos ~210 encodings emitidos pelo código real, ~208 decodificam com a semântica exata esperada (incluindo casos de borda: offsets negativos, LSL de movk, imm5 de lanes, famílias frint/NEON), e a coerência de I-cache para SMC está implementada corretamente. Os dois defeitos encontrados (`fcmp_s`, `orrs_reg_w`) são do padrão "bit perdido na base", a mesma classe que o projeto já corrigiu e documentou no `fcsel_s` — indicando que faltou um sweep capstone/QEMU sistemático da família FP escalar (o NEON foi sondado, o FP escalar parcialmente). As correções de maior valor imediato não estão no codificador, mas na **fronteira**: salvar a FPU x87 por thread (THR-1) e blindar DIV/IDIV (CPU-25).
