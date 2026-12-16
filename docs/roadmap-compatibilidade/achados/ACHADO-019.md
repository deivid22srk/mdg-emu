# ACHADO-019: Codificador AArch64 — fcmp_s perde bit 16 (Rm = rm|1, funciona por acaso no único caller), orrs_reg_w sem flags (dead code), imediatos truncados sem debug_assert, uminmax/sminmax size=3 encoding inexistente, comentário UMULH errado

**Categoria:** CPU-JIT · **Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** P
**Áreas de impacto:** compatibilidade / robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

- **FCMP (ARM ARM, Armv8-A, Floating-point Compare, dp2):** campo Rm em bits [20:16], Rn em [9:5], opcode fixo `0x1E20_2000` para a forma single. Se a base já contém um bit do campo Rm (bit 16), todo `Rm` sai como `rm | 1` (OR é idempotente no bit já setado) — comparação contra o registrador **vizinho**.
- **Lógica com flags (ARM ARM, Logical shifted register):** opc=00 AND / 01 ORR / 10 EOR / 11 ANDS — o bit S (flags) só existe em opc=11; **AArch64 não tem ORRS** entre lógicas registrador-registrador (só ANDS/BICS setam NZCV).
- **Encodings SIMD:** UMIN/UMAX/SMIN/SMAX vetoriais existem só em elementos B/H/S — a forma 2D (size=3, 64 bits) **não é alocada** na ISA; executar o encoding produz SIGILL.
- **Metodologia da Rodada 2 (importante):** o `aarch64.rs` real foi compilado como rlib fora do repo e **210+ palavras** emitidas por cada emissor público foram desmontadas com capstone 5.0.7 (ARM64) — ~208 decodificam com a semântica exata esperada (incl. bordas: offsets negativos LDUR/STUR, LSL de movk, imm5 de lanes, famílias frint/NEON). Os defeitos abaixo são do padrão **"bit perdido na base"** — a mesma classe que o projeto já corrigiu e documentou no `fcsel_s`.
- **Pânico do Rust com `panic="abort"`:** qualquer exceção do host não capturada (SIGILL não é SIGSEGV) aborta o processo — o setjmp/longjmp do JIT só cobre SIGSEGV/SIGBUS.

## Estado atual no código

1. **A64-1 — `fcmp_s` com bit 16 na base (`aarch64.rs:955-957`):**
   ```rust
   pub fn fcmp_s(&mut self, rn: u32, rm: u32) {
       self.emit(0x1E21_2000 | (rm << 16) | (rn << 5));
   }
   ```
   A base `0x1E21_2000` já contém o bit 16 (`0x212000 = bit21 + bit16 + bit13`) → Rm efetivo = `rm|1`. Capstone sobre o código real: `fcmp_s(0,2)` → **`fcmp s0, s3`** (deveria ser `s2`); `fcmp_s(0,1)` → `s1` (correto por coincidência). Contraste interno: `fcmpz_s` (`aarch64.rs:960-962`) usa base `0x1E20_2008` e decodifica `fcmp s0, #0.0` (OK) — as duas variantes single de FCMP são mutuamente inconsistentes; `fcmp_d` (`0x1E602000`, `aarch64.rs:670-672`) não tem o bit extra. **Base correta: `0x1E20_2000`.** É a mesma classe do fix documentado do `fcsel_s` (`aarch64.rs:966-969`: "0x1E22 tinha o bit 17 setado e o rm saía como rm|2 — confirmado com capstone"), que não foi aplicado ao `fcmp_s`.
   - **Único caller hoje:** `Comis` single (`block.rs:6065`) passa `Q_A=0, Q_B=1` (`block.rs:504-505`) → rm=1 (ímpar) ⇒ `1|1=1` → **funciona por acaso**. `comiss` é onipresente em jogos (comparações float→int, colisão, AI); qualquer remapeamento de `Q_A/Q_B` ou novo caller com rm par compara contra o registrador vizinho, silenciosamente.
2. **A64-2 — `orrs_reg_w` emite ORR sem flags (`aarch64.rs:324-327`):** base `0x2A000000` **já tem bit 29 setado** (opc=01 ORR) → o `| (1 << 29)` é no-op. Capstone: `orrs_reg_w(0,1,2)` → `orr w0, w1, w2` (sem flags), idêntico a `orr_reg_w`. `rg "orrs_reg_w"` no repo: **zero chamadores** — código morto com nome mentiroso (doc diz "`ORRS Wd, Wn, Wm` (com flags)").
3. **A64-3 — imediatos mascarados/truncados sem `debug_assert`:** capstone sobre o código real: `add_imm_x(0,1,0x1000)` → **`add x0, x1, #0`** (`aarch64.rs:188-190`, `& 0xFFF` sem assert); `cmp_imm_x(1,0x1000)` → **`cmp x1, #0`** (`aarch64.rs:1384-1386`); `ldr_w(0,1,0x4004)` → **`[x1, #4]`** e `ldr_w(0,1,5)` → `[x1, #4]` (`aarch64.rs:335-337`, `imm/4` sem assert de alinhamento/faixa); `ldrh_w(0,1,3)` → **`[x1, #2]`** (`aarch64.rs:410-412`). Mesmo padrão em `add_imm_w/adds_imm_w/sub_imm_w/subs_imm_w` (máscara 0xFFF), `ldrb/strb` (& 0xFFF), `stp_x/ldp_x` (& 0x7F, faixa ±512 sem assert), `cbz_w/cbnz_w/b_cond/patch_bcond` (imm19 ±1 MB sem assert). **Contraste:** `add_imm_x_lsl12` (`aarch64.rs:198`), `ldur/stur_*` (`345-379`) e `ldr/str {d,s,h,q}` (`732-854`) **têm** `debug_assert` — disciplina inconsistente. **Callers atuais seguros:** `emit_ea_abs_add` (`block.rs:6442-6450`) guarda `d ≤ 0xFFF`; `cmp_imm_x` com 127 (`block.rs:6016`); offset de setup (`block.rs:3171`); contadores pequenos (`block.rs:1696/1749`); `stp_x` com 0/16/-16 (`block.rs:791-792/866`). **Precedente:** `aarch64.rs:569-575` registra o bug antigo do `and_imm_w` (`& 7` virando máscara `0xFF`) — exatamente o tipo de erro que asserts teriam pego.
4. **A64-4 — `uminmax_v`/`sminmax_v` com size=3 emitem encoding não alocado (`aarch64.rs:1040-1049`):** aceitam `size` 0..=3 (`size << 22`), mas UMIN/UMAX/SMIN/SMAX vetoriais não têm forma 2D. Capstone: size=3 **não decodifica**; size 0..2 (OK). Callers atuais: size 0 (pmaxub/pminub, `block.rs:5930-5936`) e size 1 (pmaxsw/pminsw) — latente; um SIGILL escaparia do setjmp (só cobre SIGSEGV) e abortaria o processo.
5. **A64-5 (INFO) — comentário do UMULH registra conclusão errada (`aarch64.rs:264-269`):** "UMULH medido retornando 0 em dispositivo (encoding conferida via capstone) — usar UMULL". UMULH (`0x9BC07C00`) é ARMv8.0 base e funciona em qualquer AArch64 real; "retornar 0" indica encoding errado **na época da medição**, não limitação de hardware. O workaround atual (`umull_x` + `lsr_imm_x`, decode capstone (OK)) está funcionalmente correto e custa 1 insn extra por `imul` longo.

## O que está errado / faltando e por quê

- **A64-1 é o único com potencial de correção silenciosamente errada em jogo** (Média): hoje mascarado por sorte (rm=1 no único caller). `comiss` com registradores par não-garantidos = comparação com o registrador errado.
- A64-2/A64-3/A64-4 são **latentes** (zero chamadores ou callers dentro dos limites), mas são a classe de bug que já ocorreu no arquivo (fcsel_s, and_imm_w) — a ausência de asserts torna qualquer refactor de EA um risco.
- A64-5 é documental: o comentário ensina uma conclusão errada sobre a ISA para futuros mantenedores.
- Falta um **sweep capstone/QEMU sistemático da família FP escalar** (o NEON foi sondado ~60 emissores; o FP escalar parcialmente).

## Passo a passo de implementação

1. **Fix A64-1:** trocar a base de `fcmp_s` para `0x1E20_2000` (`aarch64.rs:955-957`).
2. **Testes de encoding:** adicionar em `tests/asm.rs` (infraestrutura já existe — `asm.rs:1283-1289` casa palavras) casos para `fcmp_s(0,2)`, `fcmp_s(0,1)`, `fcmpz_s`, `fcsel_s` (regressão do fix antigo) e os imediatos de A64-3.
3. **A64-3:** adicionar `debug_assert!(imm <= 0xFFF)` nos imediatos de 12 bits, `debug_assert!(imm % scale == 0 && range)` nas formas escaladas (ldr/ldrh/stp/ldp) e assert de faixa em cbz/b.cond/patch — custo zero em release.
4. **A64-4:** `debug_assert!(size <= 2)` nas duas funções.
5. **A64-2:** remover `orrs_reg_w` ou renomear/comentar explicitamente que A64 não tem ORRS e que `ands_reg_w` é o único setter de flags lógico suportado.
6. **A64-5:** reescrever o comentário do UMULH ("encoding correta; medição antiga suspeita — UMULH é ARMv8.0 base; manter UMULL é escolha de custo, não de hardware") e, se houver device de teste, re-meditar.
7. **(Sequência) probe capstone da família FP escalar** completo (fadd/fsub/fmul/fdiv/fcmp/fcmpz/fcsel/fcvt/fmov/scvtf/fcvtzs, formas s/d) no padrão da Rodada 2.

## Dependências

- Nenhuma em outros achados. O fix do `fcmp_s` toca `block.rs:6065` (Comis) apenas indiretamente — nenhum caller muda.
- A64-4 relaciona-se a ACHADO-018 (paridade aceitar↔emitir; SIGILL aborta o processo).

## Critérios de aceite

- `cargo test -p emu-cpu-jit` verde, incluindo os novos casos de encoding em `tests/asm.rs`.
- Teste: `fcmp_s(0,2)` codifica a palavra esperada (`0x1E22_2000` → decodifica `fcmp s0, s2`); `fcmp_s(0,1)` inalterado.
- `rg "orrs_reg_w"` fora da definição continua 0 (função removida ou documentada como sem flags).
- Suítes de SSE/x87 do `tests/differential.rs` com `MDG_JIT_EXEC=1` sem divergência (o fix não muda comportamento dos callers atuais).
- Asserts de encoding ativos em debug: nenhum caller atual dispara (todos os callers citados em A64-3 respeitam os limites).

## Como testar

- `cargo test -p emu-cpu-jit --test asm` (encodings) e `cargo test -p emu-cpu-jit` completo.
- `cargo test -p emu-cpu-jit --test differential` com `MDG_JIT_EXEC=1` (comiss/pmax/pmin passam pelo `fcmp_s` e `uminmax`).
- `EMU_JIT_VERIFY=1` numa rodada curta de jogo (`EMU_BUDGET` para limitar) para confirmar zero divergência nos caminhos FP.
- Opcional: reproduzir o método da Rodada 2 fora do repo (rlib + capstone) para o probe da família FP escalar.

## Riscos e armadilhas

- **Trocar a base do `fcmp_s` sem testar os callers:** com rm=1 o resultado é idêntico antes/depois; com rm par o comportamento **muda** — se algum caminho futuro dependia do comportamento errado, o teste de encoding é a rede. Não há caller par hoje.
- **Asserts podem quebrar build de teste:** `debug_assert` só em debug; garantir que nenhum caller atual passe valor fora de faixa (varredura de callers feita na Rodada 2, mas não exaustiva com todos os helpers intermediários — A64-3 marca confiança Média nesse ponto).
- **Remover `orrs_reg_w`:** confirmar zero chamadores de novo antes (rg), pois qualquer uso novo silencioso seria quebrado em compile (o que é bom).
- **UMULH:** não trocar o workaround sem medir em device — o `umull_x + lsr` está verificado; o comentário é o que precisa mudar.

## Referências

- ARM ARM (Armv8-A) — FCMP (dp2, Rm [20:16]); Logical shifted register (opc 00/01/10/11 — sem ORRS); UMIN/UMAX/SMIN/SMAX SIMD (B/H/S apenas); UMULH (ARMv8.0 base).
- Capstone 5.0.7 (ARM64) como ferramenta de verificação externa (metodologia da Rodada 2).
- Precedentes internos: fix do `fcsel_s` (`aarch64.rs:966-969`) e do `and_imm_w` (`aarch64.rs:569-575`).

## Fontes internas

- `/home/z/my-project/analysis/investigador-jit-rodada2.md` Parte 1 — A64-1..A64-5 e A64-8 (INFO/positivo: flush_icache correto; sem tbz/tbnz/prfm/brk — ok hoje).
- `/home/z/my-project/analysis/critico-rodada2-final.md` — A64-1 CONFIRMADO (com detalhe: base correta `0x1E20_2000`; `fcmp_s(0,2)` → `0x1E222000` = `FCMP s0, s3`; caller Comis `block.rs:6065` com `Q_B=1` `block.rs:504-505`; padrão `fcsel_s` `966-969` com rm|2); A64-2..A64-5 CONFIRMADOS; sequência do `flush_icache` positiva (dc cvau → dsb ish → ic ivau → dsb ish → isb).
- `/home/z/my-project/analysis/rodada-02-investigador.md` Parte B.1 — consolidação dos A64-* com severidades (A64-1 Média; demais Baixa).
- `/home/z/my-project/analysis/rodada-03-investigador.md` Parte D — corpus final: A64-1 mantido como latente (nenhum dos 4 jogos exercita o caller par).
