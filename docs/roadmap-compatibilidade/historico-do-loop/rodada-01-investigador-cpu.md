# Sub-Agente A — Investigação do Intérprete x86 (crates/emu-cpu)

**Task ID:** 3-a · **Commit auditado:** `3e57071` · **Data:** auditoria de leitura pura (nenhum arquivo modificado)
**Escopo:** somente `crates/emu-cpu` (decode.rs, interp.rs, flags.rs, x87.rs, sse.rs) + `crates/emu-cpu/tests/` + integração mínima com `emu-api`/`emu-core`/`emu-cli` (para saber para onde exceções e `Unimplemented` vão). JIT (`emu-cpu-jit`) fora do escopo — usado apenas como referência cruzada.

> **Nota de método:** nenhuma afirmação abaixo está sem verificação de linha; onde a verificação não foi possível (ex.: semântica de hardware de CMPXCHG, comportamento do `floor()` do CRT MSVC), está marcado `NÃO VERIFICADO`. Não há toolchain Rust no sandbox — **os testes não foram executados**; a avaliação dos testes é por leitura.

---

## 1. Sumário da arquitetura observada

### 1.1 Arquivos e tamanhos (wc -l, commit 3e57071)

| Arquivo | Linhas | Papel |
|---|---|---|
| `src/decode.rs` | 3.270 | Decodificador puro: `decode(bytes,&Registers) -> Result<(Insn,u8), DecodeError>`; enum `Insn` (~60 variantes), `Operand`/`MemOperand`, helpers `decode_rm`, `decode_x87`, `decode_sse`, `effective_address_seg` |
| `src/interp.rs` | 3.089 | Executor: `Interpreter::exec` (match gigante), `exec_sse`, `exec_x87`, `exec_string`, `fxsave/fxrstor`; implementa `CpuBackend` (`step`/`run`) |
| `src/sse.rs` | 1.315 | Enum `Sse` (~65 variantes) + helpers element-wise (MMX/SSE2 por bytes), FP escalar (sqrt/min/max/cmp/cvt com MXCSR), 3DNow! completo com semântica do manual AMD |
| `src/x87.rs` | 517 | Enum `X87` (~45 variantes), `Fpu` (pilha de 8 `f64`, control/status word, tags), conversões `f64↔f80` (para FXSAVE/FXRSTOR) |
| `src/flags.rs` | 262 | `Cond` (16 condições), `set_add_sub_flags`, `set_logic_flags`, `set_shift_flags`, `set_imul_flags`; unit tests inline |
| `tests/` | 32 arquivos, ~460+ asserts | regressão: shifts, mul, cmpxchg/xadd/cmpxchg8b, bit_test/scan, bswap, shld/shrd, xlat, cpuid, rdtsc, fxsave/fxrstor, fences/prefetch, MMX, MMX movq, 3DNow!, SSE1/SSE2/scalar/ps/int_fix, x87 arith/compare/transc |

`lib.rs` (19 linhas): sem `unsafe` em nenhum arquivo do crate (só o lint `#![deny(unsafe_op_in_unsafe_fn)]`). Depende só de `emu-api` (trait `CpuBackend`, `Registers`, `GuestMemory`).

### 1.2 Como o decode funciona

- **Sem tabela de dispatch**: um único `match op { … }` em `decode.rs:2548-3206` com braços por opcode/família; prefixos consumidos num laço em `decode.rs:2523-2545` (`0x66` → `op16`, `0x67`/`0xF0` consumidos e ignorados, `0xF2/0xF3` → `rep`, segmentos `0x26/0x2E/0x36/0x3E/0x64/0x65` → `d.seg`).
- **`DecodeError::{Truncated, Unknown, UnsupportedPrefix}`** (`decode.rs:258-265`) — opcode desconhecido devolve `Err(Unknown)`, **não panic** (`decode.rs:3202,3205`).
- **SSE**: `decode_sse` (`decode.rs:948-2440`) tenta primeiro os op2 conhecidos; se não é SSE, restaura `d.pos` e devolve `None` para o `match op2` do `0x0F`.
- **x87**: `decode_x87` (`decode.rs:407-945`) mapeia D8–DF mem/reg-forms; **combinações inválidas caem em `X87::Nop` (nunca `Unknown`)** — ex.: `decode.rs:493,820,865`.
- **Instrução decodificada é `Copy`** (sem Box/alocação), comprimento devolvido como `u8`.
- **`Interpreter::step`** (`interp.rs:3053-3062`): lê 15 bytes em `eip`, decodifica, avança `eip`, executa. Erro de decode → `StepResult::Unimplemented { len:1, bytes }` (o `len` é enganoso, sempre 1).
- **Contagem "754/902 encodings"** (README.md:72): **não é gerada do código**. É um mapa manual em `docs/progress.json` (chave `cpu_instructions`, linhas ~830 e ~919): total 902 (236 base 1-byte + 11 prefixos + 256 "0F" + 88 x87 + 57 MMX + 70 SSE + 144 SSE2 + 13 SSE3 + 27 3DNow!), implementado 754, partial 2, stub 2. O método declarado no próprio progress.json: "Total = mapa x86 completo pesquisado (Intel SDM / kernel x86-opcode-map.txt / AMD 3DNow!); Implemented = o que o INTERPRETER decodifica E executa corretamente (prefixos incluídos)". Eu verifiquei por leitura as categorias faltantes citadas lá (ver ACHADO-CPU-01/02/15/16/17 e §1.4) e elas batem com o código.

### 1.3 Cobertura por família (progress.json + verificação própria no código)

| Família | Total | Impl. | Observação verificada no código |
|---|---|---|---|
| base 1-byte | 236 | 187 | 49 sem braço: seg push/pop (06/07/0E/16/17/1E/1F, 8C/8E), BCD (27/2F/37/3F, D4/D5), BOUND (62), ARPL (63), INS/OUTS (6C-6F), LES/LDS (C4/C5), RETF/CALLF/JMPF (9A/CA/CB/EA), INTO (CE), IRET (CF), **LOOPcc (E0-E2)**, IN/OUT (E4-E7,EC-EF), INT1 (F1), CMC/CLC/STC/CLI/STI (F5/F8/F9/FA/FB), SALC (D6) — confirmado: nenhum braço no match principal |
| prefixos | 11 | 11 | todos consumidos; FS/GS aplicados (`decode.rs:2501-2508`); **0x67 apenas ignorado**; LOCK ignorado |
| 0F (2-byte) | 256 | 192 | faltam: sistema (00-0A,20-27,30-3F), **0F 19-1E (inclui o NOP longo 0F 1F)**, 0F 78-7D (HADD/HSUB), 0F A0/A1/A8/A9 (push/pop FS/GS), 0F B2/B4/B5 (LSS/LFS/LGS), 0F C3 (MOVNTI), 0F D0 (ADDSUB), 0F F7 (MASKMOVQ/DQU), 0F FF |
| x87 | 88 | 84 | stubs: FLD/FSTP m80 (DB/5→F64, DB/7→I64), FBLD/FBSTP (DF/4→Nop, DF/6→FISTP m64); **invalid op → NOP silencioso** |
| MMX | 57 | 57 | completo (incl. PSHUFW, PINSRW/PEXTRW, PMOVMSKB, pavgb/pavgw, pmin/pmax, psadbw) |
| SSE | 70 | 68 | faltam MASKMOVQ + 1 “folga” da própria lista |
| SSE2 | 144 | 126 | faltam: MASKMOVDQU, MONITOR/MWAIT e formas residuais |
| SSE3 | 13 | 2 | FISTTP (por acidente: `write_x87` sempre trunca) + LDDQU; faltam HADD/HSUB/ADDSUB/MOV*DUP |
| 3DNow! | 27 | 27 | completo (24 sufixos + FEMMS + PREFETCH/W); CPUID não anuncia (decisão documentada) |

### 1.4 Histórico de correções embutido nos testes (não reportar como falta)

Os testes/comentários documentam bugs **já corrigidos**: `fucompp` mapeado errado (Madagascar 0x424c40), `fnstsw ax` gravava byte baixo (laços 0x574039), `fild m64` lido como f64 (Antz), FIST/FISTP /2 ausentes, FLDCW/fld1..fldz, fcom/fcomp ordem mem-vs-st0, `imul` 8/16-bit, MUL 8-bit AX, shifts mascarados &31 (testes shifts.rs), MMX mis-decodes E0/E8-EA (sse_int_fix.rs), movq MMX 64-bit vs movdqa, `F3 0F 7E` movq xmm, movd GPR↔xmm, CPUID bit MMX obrigatório (Batman), rdtsc constante → wall-clock, pop r/m SEH Delphi, xlat. **Bugs de shifts ≥32, adc/sbb, inc/dec CF, imul partial flags** — todos corretos hoje (verificado em `flags.rs:99-184`, `interp.rs:555-601,627-702` e testes).

---

## 2. ACHADOS

### ACHADO-CPU-01: `0F 1F` (NOP longo multi-byte) e família `0F 19–1E` não decodificadas
- **Categoria:** CPU
- **Severidade:** Alta
- **Impacto esperado:** robustez/compatibilidade — qualquer padding de alinhamento executado mata o processo (`exit 3`). MSVC 7.x/ICL emitem `0F 1F` para alinhamento de laços (executado a cada iteração); MSVC 6.0 usa 0x90/`mov edi,edi` (os 3 jogos de teste passam hoje, o que é coerente com "não disparou ainda").
- **Evidência:** `crates/emu-cpu/src/decode.rs:3202` (`_ => return Err(DecodeError::Unknown)` no `match op2` do `0x0F`); busca confirma ausência de braço `0x1F`/`0x19..0x1E` no `decode.rs` inteiro (único `0x18` é prefetch, `decode.rs:3065`). `docs/progress.json` (nota da família "0F (2-byte)") lista `0x19-0x1F` como sem cobertura.
- **Descrição:** `0F 1F /0` é o NOP multi-byte (Intel SDM Vol 2, "NOP"), usado como padding de alinhamento por quase todos os compiladores da época. Ao encontrar, `step` devolve `Unimplemented` e o CLI termina com `exit(3)` (`crates/emu-cli/src/main.rs:1026-1031`); no JIT, blocos com a instrução caem para o interpretador e morrem igualmente.
- **Jogos/cenários afetados:** não determinado nos 3 jogos atuais; provável em qualquer binário de VC 7.0/7.1+ com alinhamento de loop de 9+ bytes.
- **Como corrigir (alto nível):** braço `0x19..=0x1E | 0x1F` que decodifica/consumes ModRM e executa como `Insn::Nop` (0F 1F /0 com mem; 19/1C-1E são #UD e podem mapear Unknown).
- **Referência técnica:** Intel SDM Vol 2A, opcode `0F 1F NOP r/m` .
- **Nível de confiança:** Alto (ausência verificada; frequência de emissão nos jogos NÃO VERIFICADO).

### ACHADO-CPU-02: `LOOP/LOOPE/LOOPNE` (E0–E2) ausentes
- **Categoria:** CPU
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — `Unknown` → exit 3. Compiladores MSVC raramente emitem, mas Delphi/Borland e asm inline usam.
- **Evidência:** `decode.rs:2672` (`0xE3 => Insn::Jecxz`) é o único braço do bloco E0-E3 no match principal (leitura completa das linhas 2548-3206: não há `0xE0|0xE1|0xE2`); progress.json nota "LOOPcc" entre os ausentes.
- **Descrição:** as três instruções decrementam ECX e saltam condicionalmente; só o JECXZ existe.
- **Jogos/cenários afetados:** não determinado.
- **Como corrigir:** `Insn::Loop { rel, kind }` (ECX!=1 → salta; LOOPE/NE consultam ZF).
- **Referência técnica:** Intel SDM Vol 2A (LOOP/LOOPcc).
- **Nível de confiança:** Alto.

### ACHADO-CPU-03: `DIV`/`IDIV` — forma 16-bit executa como 32-bit; DIV 32-bit sem detecção de overflow
- **Categoria:** CPU
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade/correção silenciosa — resultados errados sem sinalização.
- **Evidência:** `crates/emu-cpu/src/interp.rs:704-733` (`Insn::Div`): `if size == 1 { … } else { let dividend = ((regs.edx as u64) << 32) | regs.eax …  regs.eax = q as u32; }` — não há caminho `size == 2` (dividendo deveria ser DX:AX e quociente AX) nem verificação `q > 0xFFFFFFFF` (hardware: #DE). O decode produz `size=2` com `66 F7 /6` (`decode.rs:2827-2834`). Mesmo padrão em `Insn::Idiv` (`interp.rs:735-758`). O caminho 8-bit **tem** check `q > 0xFF` (`interp.rs:718-724`).
- **Descrição:** (a) `div cx` lê EDX:EAX como dividendo e escreve EAX/EDX completos — deveria usar DX:AX/AX/DX; (b) `div` 32-bit com quociente > 2^32-1 trunca silenciosamente em vez de levantar #DE (o hardware gera EXCEPTION_INT_DIVIDE_BY_ZERO/int overflow e o SEH do guest poderia tratar).
- **Jogos/cenários afetados:** código 16-bit raro em 32-bit; overflow de divisão acontece em álgebra de física/áudio mal condicionada — Windows real entregaria a exceção ao SEH do jogo.
- **Como corrigir:** adicionar ramo `size==2` e check de quociente nos três tamanhos (raise `Exception`).
- **Referência técnica:** Intel SDM Vol 2A DIV/IDIV (DIV r/m16: DX:AX por r/m16; "if the quotient is too large → #DE").
- **Nível de confiança:** Alto.

### ACHADO-CPU-04: `IDIV` com dividendo `i64::MIN` e divisor `-1` → panic do Rust (com `panic="abort"` no release)
- **Categoria:** CPU
- **Severidade:** Alta (robustez)
- **Impacto esperado:** crash do processo inteiro do emulador (não é catchable) num caso que no hardware é #DE tratável.
- **Evidência:** `crates/emu-cpu/src/interp.rs:752-755`: `let dividend = (((regs.edx as u64) << 32) | regs.eax as u64) as i64; let divisor = b as i64; let q = dividend / divisor;` — Rust: `i64::MIN / -1` é overflow de divisão → panic ("attempt to divide with overflow"); rustc insere o check incondicionalmente (evita UB de `sdiv` no LLVM). Perfil de release `panic = "abort"` (`Cargo.toml:60`; `fastdev` idem, linha 54) — nenhum mecanismo captura.
- **Descrição:** EDX:EAX = 0x8000_0000_0000_0000 com divisor -1 (ex.: residuo de magnitudes grandes negativas) aborta o emulador; hardware dá #DE.
- **Jogos/cenários afetados:** não determinado (precisa de divisão extrema); é o tipo de bug que um título mal condicionado dispara no boot de um save corrompido.
- **Como corrigir:** checar `(dividend == i64::MIN && divisor == -1)` e tratar como `StepResult::Raise` (#DE) antes da divisão (também na forma 16-bit i32 e no `Idiv` 8-bit).
- **Referência técnica:** Intel SDM Vol 1 §7.3.1 (#DE); Rust Reference — "Division overflow" / LLVM `sdiv` UB.
- **Nível de confiança:** Alto (semântica Rust verificada pela documentação; não executado aqui — toolchain ausente, NÃO VERIFICADO em runtime).

### ACHADO-CPU-05: `ROL`/`ROR` sobrescrevem SF/ZF/PF/AF e deixam OF obsoleto
- **Categoria:** CPU
- **Severidade:** Média
- **Impacto esperado:** divergência silenciosa de flags (hardware: rotações com count≠0 só afetam CF/OF).
- **Evidência:** `crates/emu-cpu/src/interp.rs:804-829` — braços Rol/Ror computam CF corretamente, mas o epílogo comum faz `set_logic_flags(&mut regs.eflags, r, size); set_cf(...); if !matches!(insn, Rol|Ror) { set_of(...) }` — ou seja, para rotações o `set_logic_flags` (que zera CF, e escreve SF/ZF/PF/AF do resultado) roda e o OF nunca é escrito. Pior: com CL múltiplo da largura (ex.: `rol al, cl` com CL=16), `cnt = c % bits == 0` mas `n = c & 31 != 0` (`interp.rs:781,805`) → valor inalterado **e** SF/ZF/PF clobbered.
- **Descrição:** Intel: ROL/ROR com count≠0 modificam apenas CF (e OF só definido p/ count=1: OF = MSB(result) ⊕ CF / MSB(result) ⊕ bit(c). SF/ZF/AF/PF inalterados.
- **Jogos/cenários afetados:** hashes/checksums e código que empilha `ror`+`test` no mesmo código de flags; não determinado nos jogos testados.
- **Como corrigir:** braço separado: para Rol/Ror não chamar `set_logic_flags`; setar CF; setar OF só para count==1 (fórmula do SDM).
- **Referência técnica:** Intel SDM Vol 2A, ROL/ROR — "Flags Affected: CF e OF; SF/ZF/AF/PF não são afetados".
- **Nível de confiança:** Alto (leitura direta; sem teste de rotação cobrindo flags — `tests/shifts.rs` só cobre SHL/SHR/SAR).

### ACHADO-CPU-06: `CMPXCHG` — ordem dos flags como `cmp(DEST, acc)`; hardware documentado como `cmp(acc, DEST)`
- **Categoria:** CPU
- **Severidade:** Baixa
- **Impacto esperado:** CF/SF/OF/AF/PF invertidos quando a comparação falha (praticamente todo código real só usa ZF).
- **Evidência:** `crates/emu-cpu/src/interp.rs:464-468`: `let raw = v.wrapping_sub(acc); set_add_sub_flags(&mut regs.eflags, v, acc, raw, size, true);` — `v` é o DEST e `acc` o acumulador, i.e. flags de `DEST - acc`. O teste `tests/cmpxchg.rs:78-97` codifica e documenta deliberadamente "dst - acc" citando Intel SDM.
- **Descrição:** AMD APM Vol 5 (CMPXCHG) descreve os flags como os de "CMP accumulator, destination" — ordem oposta à implementada. A redação do Intel SDM (pseudocódigo) não explicita a ordem; **NÃO VERIFICADO contra hardware/QEMU** — ambos os fusos são plausíveis e o emulador é autoconsistente (o JIT compartilha o mesmo decode, então o teste diferencial JIT↔intérprete não detecta).
- **Jogos/cenários afetados:** não determinado (só código que testa CF/SF após cmpxchg falho).
- **Como corrigir:** trocar a ordem dos operandos do `set_add_sub_flags` + regra no teste; validar contra QEMU/hardware real.
- **Referência técnica:** Intel SDM Vol 2A CMPXCHG; AMD APM Vol 5 (revisão 3.x).
- **Nível de confiança:** Baixo/Médio — divergência *provável*, não provada.

### ACHADO-CPU-07: x87 — comparação com NaN diverge do hardware (C3/ZF errado), FTST/FXAM incompletos, FCOMI trata NaN como "menor"
- **Categoria:** CPU
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade — o idioma clássico de detecção de NaN do CRT MSVC (`fnstsw` + máscara C0|C2|C3) quebra: `_isnan()` retorna falso para NaN.
- **Evidência:**
  - `crates/emu-cpu/src/x87.rs:316-335` (`compare_values`): NaN → `set_cc(false, true, true)` ⇒ C0=1, C2=1, **C3=0**. Intel (Vol 1, Tab. 8-1): unordered ⇒ **C3=C2=C0=1** (ZF=PF=CF=1).
  - `crates/emu-cpu/src/x87.rs:338-347` (`test`/FTST): NaN cai no ramo `else` ⇒ "maior que 0" (C0=C2=C3=0); hardware: unordered.
  - `crates/emu-cpu/src/interp.rs:2726-2741` (`X87::CompareInt`/FCOMI): `fpu.compare(i)` devolve `Ordering::Less` para NaN ⇒ CF=1, ZF=0, PF=0; hardware FCOMI unordered ⇒ ZF=PF=CF=1.
  - `crates/emu-cpu/src/x87.rs:368-380` (`examine`/FXAM): NaN ⇒ (C3=0,C2=1,C0=1) — no hardware isso é **infinito**; NaN é (0,0,1); não classifica vazio/denormal nem seta C1 (sinal).
- **Descrição:** a máscara do `_isnan` do MSVC é `(sw & (_SW_C0|_SW_C2|_SW_C3)) == (_SW_C0|_SW_C2|_SW_C3)` (0x4500). Com C3=0, NaN não é detectado — NaNs propagam para física/render onde o Windows real os abateria. `fucompp; fnstsw; test ah,0x44; jnp` (Madagascar) ainda funciona por sorte (PF seta), mas `jp`/`jz` sobre o mesmo idioma divergem.
- **Jogos/cenários afetados:** qualquer código com `_isnan`/`_finite` do CRT ou checagem manual de C3|C2|C0; frequência nos 3 jogos NÃO VERIFICADO.
- **Como corrigir:** `compare_values` NaN ⇒ C0=C2=C3=1 e retorno dedicado (`Unordered`); FCOMI mapeia unordered ⇒ ZF=PF=CF=1; FTST NaN ⇒ unordered; FXAM com classificação completa (C1 sinal, denormal, infinito, vazio, NaN).
- **Referência técnica:** Intel SDM Vol 1 Table 8-1 (FCOM/FUCOM/FTST conditions) e descrição FXAM (C0/C1/C2/C3 por classe).
- **Nível de confiança:** Alto (código + especificação).

### ACHADO-CPU-08: `FRNDINT` usa arredondamento half-away-from-zero e ignora o campo RC do control word (default do hardware: nearest-even)
- **Categoria:** CPU
- **Severidade:** Alta
- **Impacto esperado:** divergência numérica em funções do CRT que usam `frndint` (ex.: `rint/nearbyint`; possivelmente `floor`/`ceil` do CRT antigo — NÃO VERIFICADO qual padrão os binários alvo usam).
- **Evidência:** `crates/emu-cpu/src/interp.rs:2781-2784`: `X87::Round => { let v = fpu.st(0).round(); … }` — `f64::round()` do Rust = half away from zero. O control word é carregado/guardado (`interp.rs:2882-2890`) mas **nunca consultado** (busca: `fpu.control` só em fxsave/fxrstor/fnstcw/fldcw). Mesmo com o control word default 0x037F (RC=00 = RNE), `frndint(0.5)` dá 1.0 aqui e 0.0 no hardware.
- **Descrição:** Intel: FRNDINT arredonda conforme RC (bits 10-11 do CW); default RNE. O `fprem1` do mesmo arquivo usa `round_ties_even` (`interp.rs:2847`), o que mostra que o utilitário existe e não foi aplicado ao FRNDINT.
- **Jogos/cenários afetados:** não determinado (depende do CRT embutido nos jogos); matemática de câmeras/animation com floor-like ops é candidata.
- **Como corrigir:** frndint = `round_mxcsr`-like sobre o RC do CW (RNE por default, down/up/trunc) — o helper já existe em `sse.rs:841-851`.
- **Referência técnica:** Intel SDM Vol 1 §8.1.5/§10.5.1 (RC field), Vol 2 FRNDINT.
- **Nível de confiança:** Alto para a divergência do frndint/RC; Médio para o impacto real (depende do guest).

### ACHADO-CPU-09: x87 interno em f64 sem PC/RC — precisão "mais que o hardware" e control word sem efeito; m80/BCD ausentes
- **Categoria:** CPU
- **Severidade:** Média
- **Impacto esperado:** compatibilidade bit-exata; documentado parcialmente no cabeçalho (`x87.rs:1-9`: "usamos f64… precisão de 24 bits do CreateDevice será tratada em M6").
- **Evidência:**
  - `x87.rs:162-174` — `Fpu.regs: [f64;8]`, `control: u16` armazenado mas sem uso em aritmética (ver ACHADO-CPU-08).
  - `interp.rs:2757-2767` — constantes (`fldpi`, `fldl2e`…) como constantes f64 do Rust (hardware: constantes 80-bit exatas — diferem nos últimos bits).
  - `interp.rs:2828-2832` — `F2xm1` = `exp2(x) - 1.0`: para |x| pequeno perde ~11 bits de cancelamento (o F2XM1 real é projetado para precisão perto de 0 — é a base de `exp()` do CRT).
  - `x87.rs:33-39` — `X87MemKind` não tem F80/BCD; `decode.rs:564-566` (DB/5 = FLD m80 → `Load F64`, lê 8 de 10 bytes), `decode.rs:568-572` (DB/7 = FSTP m80 → `StorePop I64` — grava inteiro!), `decode.rs:718-727` (DF/6 = FBSTP → FISTP m64), DF/4 = FBLD → Nop. progress.json marca como "stub".
  - `interp.rs:60-66` (`read_x87` I64/I32) — FILD converte i64→f64 com arredondamento RNE; hardware converte exato em 80-bit (valores > 2^53 perdem bits vs hardware).
- **Descrição:** o x87 do emulador é um modelo f64 com status/CC aproximados. Para jogos 2000-2006 (float/double) o erro acumulado é pequeno, mas cadeias longas de x87 (física de época, biqs do CRT) divergem do hardware bit a bit; código que seta PC=24 (_control87(_PC_24)) não vê nenhuma mudança.
- **Jogos/cenários afetados:** qualquer comparação bit-exata contra hardware; jogos com física caótica sensível a últimos bits (não determinado quais).
- **Como corrigir (alto nível):** opção A (barata): aplicar RC no frndint e mapear FLD/FSTP m80 corretamente (ler 10 bytes, converter para f64); opção B (cara): subir o `Fpu.regs` para u128/`f80` simbólico com PC/RC aplicados na escrita.
- **Referência técnica:** Intel SDM Vol 1 Cap. 8 (x87 precision control, rounding control, constantes), Vol 2A (FLD/FSTP m80 = DB /5, DB /7).
- **Nível de confiança:** Alto (código); impacto qualitativo Médio.

### ACHADO-CPU-10: `FNSTCW` (D9 /7) decodificado como gravação do **status word**
- **Categoria:** CPU
- **Severidade:** Média (hoje quase inócua; Alta quando PC/RC forem implementados)
- **Impacto esperado:** `_control87/_controlfp` e o init do CRT leem lixo no "control word" gravado.
- **Evidência:** `crates/emu-cpu/src/decode.rs:490-493`: braço `0xD9` mem-form `7 => X87::StoreStatusMem(mem)` — `X87::StoreStatusMem` grava `fpu.status` (`interp.rs:2877-2881`). Intel: D9 /7 = FSTCW/FNSTCW (control word); DD /7 = FSTSW (status word — mapeado corretamente em `decode.rs:638`); D9 /6 = FSTENV (aproximado aqui por `StoreControlMem`, `decode.rs:491`).
- **Descrição:** o guest faz `fnstcw [x]; …; fldcw [x]` (idoma `_control87`): hoje `[x]` recebe o status word; como o control word não afeta nada, o dano fica latente — ao implementar PC/RC (M6), o CW carregado viraria lixo (bits 8-11 do status = C0/C1/C2 → PC/RC).
- **Jogos/cenários afetados:** qualquer uso de `_control87/_controlfp/_fpreset` (CRT e engines D3D).
- **Como corrigir:** trocar `D9 /7` para `X87::StoreControlMem`; FSTENV/FLDENV devem serializar o bloco de 28 bytes (ou no mínimo CW+SW).
- **Referência técnica:** Intel SDM Vol 2A — FSTCW/FNSTCW (D9 /7), FSTSW/FNSTSW (DD /7, DF E0), FSTENV/FLDENV (D9 /6, D9 /4).
- **Nível de confiança:** Alto (mapeamento de opcode; nenhum teste cobre fstcw — busca sem resultado em `tests/`).

### ACHADO-CPU-11: `FIST`/`FISTP` usam cast do Rust (saturação, NaN→0) em vez do "integer indefinite" 0x8000… do hardware
- **Categoria:** CPU
- **Severidade:** Baixa
- **Impacto esperado:** divergência em NaN/overflow (hardware grava 0x80000000/0x8000000000000000; Rust satura e NaN→0).
- **Evidência:** `crates/emu-cpu/src/interp.rs:88-100` (`write_x87`): `I32 => let i = v as i32;`, `I64 => let i = v as i64 as u64;` — cast Rust: NaN→0, overflow satura. Hardware (CW exc. mascarado, como está): valor inválido ⇒ *integer indefinite* 0x80000000….
- **Descrição:** MSVC `_ftol`/`ftol2` (conversão float→int no CRT) usa `fistp` com o CW ajustado; NaNs/overflow produzem 0x80000000 no Windows real e 0/MAX aqui — após ACHADO-CPU-10, isso também alimenta o path do `fstsw`.
- **Jogos/cenários afetados:** não determinado.
- **Como corrigir:** checar `is_nan() || fora da faixa` → gravar `i32::MIN as u32`/`i64::MIN as u64` antes do cast.
- **Referência técnica:** Intel SDM Vol 1 Table 8-2 / FIST "integer indefinite".
- **Nível de confiança:** Alto.

### ACHADO-CPU-12: Exceções de CPU (`StepResult::Raise`) nunca chegam ao SEH do guest — div/0 e int3 encerram a emulação
- **Categoria:** CPU (integração)
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade — no Windows real, #DE/#UD/int3 viram NTSTATUS e são despachados ao SEH/VEH do processo; aqui matam o emulador.
- **Evidência:**
  - Produtor: `crates/emu-cpu/src/interp.rs:707-713,719-724,739-744` (`StepResult::Raise(Exception{code:0xC000_0094,…})`), `interp.rs:955-963` (int3/int 2D → `HleCall`; int n → `Unimplemented`).
  - Consumo: `crates/emu-core/src/lib.rs:6044-6046` (`Ok(StepResult::HleCall) => Err(Internal("int3 encontrado sem handler…"))`), `lib.rs:6050-6064` (`Ok(other) => { … return Ok(other); }` — o `Raise` borbulha), `crates/emu-cli/src/main.rs:1033-1035` (`Ok(other) => { eprintln!("parou: {other:?}"); exit(4) }`); em `call_guest` (`lib.rs:8272-8282`) `Ok(Raise)` vira `Err(Internal)`.
  - O despachante SEH existe (`lib.rs:7453-7560`, com CONTEXT x86 completo) mas só é conectado a `EmuError::MemoryFault` + env `EMU_SEH` (`lib.rs:6167-6172`).
- **Descrição:** o interpretador modela div/0 como exceção NTSTATUS correta (0xC0000094), mas nenhum caminho chama `dispatch_exception(0xC0000094)`. Nota: overflow de divisão usa o mesmo 0xC0000094 (`interp.rs:719-724`) — o Windows usa 0xC0000095 (EXCEPTION_INT_OVERFLOW) para esse caso (minor).
- **Jogos/cenários afetados:** qualquer `__try/__except` em torno de divisão, ou VEH que trate 0xC0000094; frequência nos 3 jogos NÃO VERIFICADO.
- **Como corrigir:** no loop principal, `Ok(StepResult::Raise(exc)) => if self.dispatch_exception(exc.code) { continue; } else { return Ok(…) }` (mesmo layout já implementado para MemoryFault); mapear int3 → 0x80000003.
- **Referência técnica:** MSDN — NTSTATUS EXCEPTION_INT_DIVIDE_BY_ZERO (0xC0000094), EXCEPTION_INT_OVERFLOW (0xC0000095), EXCEPTION_BREAKPOINT (0x80000003); Intel SDM Vol 3 (exception classes fault/trap).
- **Nível de confiança:** Alto.

### ACHADO-CPU-13: Falhas x87 silenciosas — registrador vazio lê 0.0 (sem stack fault), operação inválida vira NOP, bits de exceção do status nunca setados
- **Categoria:** CPU
- **Severidade:** Média
- **Impacto esperado:** robustez/correção silenciosa — bugs de balanceamento de pilha FPU do guest passam batidos com resultados 0.0 em vez de #MF→SEH; código que consulta exceções FP (`_clear87/_statusfp`) lê sempre 0.
- **Evidência:** `x87.rs:204-206` (`st(i)` retorna `regs[phys]` sem checar `tags`), `x87.rs:189-194` (`status` nunca recebe bits 0-5 IE/DE/ZE/OE/UE/PE/SF/ES em nenhuma escrita — busca no arquivo); `decode.rs:475-493,820,865` (`_ => X87::Nop` para combos D8-DF inválidos; o progress.json confirma "decode_x87() never returns Unknown — invalid combos execute as silent NOP").
- **Descrição:** no hardware, usar registrador vazio gera invalid-operation (stack fault); com exceções mascaradas (default 0x037F) o resultado é o QNaN indefinido, não 0.0.
- **Jogos/cenários afetados:** não determinado; diagnóstico de bugs de pilha FPU fica impossível.
- **Como corrigir:** `st()` de tag vazio → gravar QNaN indefinido + bit IE/SF no status (e opcionalmente `Raise` quando não mascarado); Nops de combos inválidos → `DecodeError::Unknown`.
- **Referência técnica:** Intel SDM Vol 1 §8.6.8 (stack overflow/underflow), Vol 2 (x87 exception flags).
- **Nível de confiança:** Alto.

### ACHADO-CPU-14: CPUID não anuncia capacidades que o emulador tem (FPU bit 0, FXSR bit 24, CLFSH bit 19); folhas estendidas retornam 0
- **Categoria:** CPU
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — guest que testa bits antes de usar fxsave/clflush/x87 pode pular código ou tomar caminhos alternativos.
- **Evidência:** `crates/emu-cpu/src/interp.rs:905-911`: leaf 1 → `EDX = (1<<4)|(1<<23)|(1<<25)|(1<<26)|(1<<15)` — sem bit 0 (FPU), bit 19 (CLFSH) e bit 24 (FXSR), apesar de FXSAVE/FXRSTOR (`interp.rs:2534-2627`) e clflush no-op estarem implementados; leaf ≥2 e folhas 0x80000000+ → zeros (`interp.rs:912-917`).
- **Descrição:** o 3DNow! permanece anunciado como OFF por decisão documentada (`docs/progress.json`, família 3DNow!) — coerente. FPU bit 0 é o mais estranho: um guest conservador poderia concluir que não há x87.
- **Jogos/cenários afetados:** não determinado nos 3 jogos (o bit MMX já é crítico para o Batman — ver `tests/cpuid.rs`).
- **Como corrigir:** OR nos bits 0/19/24; decidir se anuncia SSE3 (2 instruções implementadas não bastam).
- **Referência técnica:** Intel SDM Vol 2A CPUID — feature flags leaf 1 EDX.
- **Nível de confiança:** Alto.

### ACHADO-CPU-15: Formas 16-bit (prefixo 0x66) semânticamente erradas em push/pop, imul, cmov, movzx/movsx, call/jmp r/m
- **Categoria:** CPU
- **Severidade:** Média (raro em código de 32-bit; bug silencioso quando ocorre)
- **Impacto esperado:** compatibilidade — corrupção de bits altos do registrador/stack desalinhado.
- **Evidência:**
  - `decode.rs:2634-2636`: `0x50..=0x57 => Insn::Push(Operand::Reg32(op - 0x50))`, `0x58..=0x5F => Insn::Pop(…)` — ignora `op16` (comentário vazio "// push/pop 16-bit (com prefixo 0x66)" em `decode.rs:2614`); `push32` grava 4 bytes e decrementa ESP de 4 (`interp.rs:281-284`) — hardware `push ax` grava 2 bytes e decrementa 2.
  - `interp.rs:627-680` (`Insn::Imul`): `let size = if dst.is_some() { 4u8 } else { … }` — força 32-bit; com `66 69` (imul r16,r/m16,imm16) escreve 32 bits num `Reg16` via `gpr_set` → clobber dos bits altos.
  - `interp.rs:939-943` (`Insn::Cmov`): `write_op(&dst, 4, v, …)` sempre 4 bytes (idem para Reg16); `read_op` usa `operand_size(&src).max(4)` (lê 4 bytes de um m16).
  - `interp.rs:945-953` (Movzx/Movsx): `write_op(&dst, 4, …)` — idem.
  - `interp.rs:836-845` (`CallRm`/`JmpRm`): `read_op(&op, 4, …)` fixo — 66 FF /2 leria 4 bytes de memória de um operando de 2.
- **Descrição:** o modelo de operandos já tem Reg16 (`Operand::Reg16`) e o decode respeita 0x66 (ex.: `d.reg(idx,4)` devolve Reg16), mas os executores dessas variantes fixam tamanho 32.
- **Jogos/cenários afetados:** não determinado; emitido por thunking 16→32 ou asm manual.
- **Como corrigir:** propagar `operand_size(&dst)` nesses execs e tratar push/pop 16-bit com delta de ESP de 2.
- **Referência técnica:** Intel SDM Vol 2 (operand-size prefix; PUSH/POP r16, IMUL r16, CMOV r16).
- **Nível de confiança:** Alto (código); frequência NÃO VERIFICADO.

### ACHADO-CPU-16: Prefixo 0x67 (address-size 16) ignorado; LOCK consumido sem efeito
- **Categoria:** CPU
- **Severidade:** Baixa
- **Impacto esperado:** compatibilidade pontual — `67` faz os endereços decodificarem como 32-bit (ModRM/SIB de 16-bit não implementado). LOCK é semântica de multiprocessador; em mono-thread é benigno.
- **Evidência:** `decode.rs:2529-2531`: `Some(0x67) => { d.pos += 1; }` (sem flag); `decode.rs:2532-2534`: `Some(0xF0) => { d.pos += 1; }`. `decode_rm` (`decode.rs:342-404`) só implementa addressing de 32 bits.
- **Descrição:** código 16-bit endereçando com `67` (raríssimo em PEs de 32-bit) decodifica errado; `progress.json` declara os 11 prefixos "consumidos", o que é verdade porém `0x67` é consumido sem implementação.
- **Jogos/cenários afetados:** não determinado.
- **Como corrigir:** implementar ModRM/SIB 16-bit (tabelas rm16) sob flag `addr16`, ou retornar `Unknown` explícito para `67`+ModRM para não falhar silenciosamente.
- **Referência técnica:** Intel SDM Vol 2A §2.1 (address-size prefix), Tabelas 2-2/2-3 (16-bit addressing).
- **Nível de confiança:** Alto.

### ACHADO-CPU-17: SSE3/SSSE3 quase ausentes (HADD/HSUB/ADDSUB/MOV*DUP, MASKMOVQ/DQU, MONITOR/MWAIT, mapa 0F 38/3A inteiro)
- **Categoria:** CPU
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — compiladores MSVC 6.0-7.1 não emitem SSE3; jogos 2005-2006 com paths SSE3 manuais (motores com `addsubps`, streamers com `movshdup`) morrem em `Unimplemented`.
- **Evidência:** `decode.rs:1120-1124,1181-1184` (`F2/F3 0F 12/16` → `Ok(None)` — movsldup/movddup/movshdup), `decode.rs:2434-2437` (`_ => { d.pos = start; return Ok(None); }` no fim de `decode_sse`) e ausência de braços `0x7C/0x7D/0xD0/0xF7` no `match op2` (`decode.rs:2985-3203`) — `0F 7C/7D/0D0/0F7` → `DecodeError::Unknown`. `progress.json` (SSE3 2/13; SSE2 nota MASKMOVDQU) confirma.
- **Descrição:** do SSE3, só FISTTP (por coincidência de `write_x87` truncar) e LDDQU existem (`decode.rs:1997-2015`). SSSE3 (pshufb etc., `0F 38 xx`/`0F 3A xx`) não tem nenhum caminho — o decode nem lê o terceiro byte.
- **Jogos/cenários afetados:** não determinado nos 3 jogos; MSVC 7.1 não gera SSE3 por default.
- **Como corrigir:** braços `0x7C/0x7D/0xD0` (hadd/hsub/addsub) e `0xF7` (maskmov) em `decode_sse`; para SSSE3, decoder de 3 bytes + tabela mínima (pshufb/palignr são os mais comuns).
- **Referência técnica:** Intel SDM Vol 2A (SSE3/SSSE3 opcode maps).
- **Nível de confiança:** Alto.

### ACHADO-CPU-18: RSQRT/RCP (SSE e 3DNow!) devolvem resultado exatamente arredondado em vez da aproximação de ~12 bits do hardware
- **Categoria:** CPU
- **Severidade:** Baixa (documentada como decisão)
- **Impacto esperado:** bit-exatidão — engines que fazem Newton-Raphson sobre `rsqrtss` (padrão Quake-era) produzem valores ligeiramente diferentes dos do hardware real.
- **Evidência:** `crates/emu-cpu/src/sse.rs:406-410` (doc do `Sse::RsqrtRcp`: "aqui o resultado é o f32 corretamente arredondado… — tolerado pelos jogos"), `sse.rs:967-985` (`rsqrt_f32`, `rcp_f32`), `sse.rs:1063-1072` (desvios documentados do 3DNow! para PFRCP/PFRSQRT e iterações).
- **Descrição:** no hardware, `rsqrtss` tem erro relativo ~2^-12; o refinamento NR de 1 iteração convergindo para o valor aproximado difere do refinamento sobre o valor exato.
- **Jogos/cenários afetados:** motores com normalização rápida por SSE (não determinado).
- **Como corrigir:** opcional — modelar a aproximação (tabela/Newton com precisão de 12 bits) ou aceitar o desvio documentado.
- **Referência técnica:** Intel SDM Vol 1 §10.2 (RSQRTSS ~1.5·2^-12 relative error); AMD 21928 (PFRCP/PFRSQRT).
- **Nível de confiança:** Alto.

### ACHADO-CPU-19: `rdtsc` = relógio de parede a 3 GHz fixo; não há contagem por instrução nem relação com o TSC virtual do guest
- **Categoria:** CPU
- **Severidade:** Baixa (informativo)
- **Impacto esperado:** timing não-determinístico entre corridas (headless vs Android documentado no comentário).
- **Evidência:** `crates/emu-cpu/src/interp.rs:190-196` (`TSC_FREQ_HZ = 3_000_000_000` com comentário sobre calibração do jogo via `timeGetTime`), `interp.rs:920-934` (`Instant::elapsed()` × 3 GHz), `tsc_start` no `Default` (`interp.rs:209-217` = criação do interpretador). Testes `tests/rdtsc.rs:33-56` (avança, monotônico, ~3 GHz).
- **Descrição:** o hardware de época tinha TSC que avança por ciclo — deltas pequenos (mesmo frame) não eram 0; aqui dois rdtsc no mesmo instante podem devolver o mesmo valor. Coerente com o design "parede" descrito.
- **Jogos/cenários afetados:** loops de spin timing (Batman já tratado), benchmark interno do jogo.
- **Como corrigir:** opcional — adicionar ticks por instrução executada (contagem em `run`) somados ao clock de parede.
- **Referência técnica:** Intel SDM Vol 3 §18 (TSC); comentários do próprio repositório.
- **Nível de confiança:** Alto.

### ACHADO-CPU-20: Overflow de divisão reportado com o código do div-by-zero (0xC0000094 em vez de 0xC0000095)
- **Categoria:** CPU
- **Severidade:** Baixa
- **Impacto esperado:** o guest diferenciaria as duas exceções (raríssimo).
- **Evidência:** `crates/emu-cpu/src/interp.rs:718-724` (8-bit `q > 0xFF` → `code: 0xC000_0094`).
- **Descrição:** Windows: EXCEPTION_INT_DIVIDE_BY_ZERO = 0xC0000094; EXCEPTION_INT_OVERFLOW = 0xC0000095. Ficará visível quando o ACHADO-CPU-12 for corrigido.
- **Jogos/cenários afetados:** não determinado.
- **Como corrigir:** usar 0xC0000095 no ramo de overflow.
- **Referência técnica:** MSDN NTSTATUS/GetExceptionCode.
- **Nível de confiança:** Alto.

### ACHADO-CPU-21: Desempenho do intérprete — dispatch por match único, 15-byte fetch/step, REP inline sem ceder budget; sem alocação em caminho quente
- **Categoria:** CPU
- **Severidade:** Baixa (é referência/fallback — o JIT cobre o caminho quente)
- **Impacto esperado:** performance — o modo verify/diagnóstico é ~10× mais lento que JIT (números de perf não medidos aqui — NÃO VERIFICADO).
- **Evidência:**
  - Dispatch: `decode.rs:2548-3206` (match único de 1-byte) + `interp.rs:355-1054` (match único de `Insn`) — sem jump table explícita, mas o compilador Rust gera salto binário/árvore; sem alocação (`Insn` é `Copy`, operandos em stack).
  - Fetch: `interp.rs:3054-3055` — `let mut bytes = [0u8;15]; mem.read(regs.eip, &mut bytes)?;` por instrução (memcpy 15B + checagens de página por step).
  - REP inline: `interp.rs:2916-2987` — o REP inteiro roda dentro de um único `step` (bom para throughput; sem chance de o budget/interrupt interromper no meio).
  - `exec_string` por elemento: `read_mem_size/write_mem_size` (`interp.rs:2991-3005`) — 1 acesso por unidade (sem bulk copy em `movs` grandes).
- **Descrição:** design correto para referência; os pontos baratos de melhoria são bulk-copy em `rep movs` e cache do último bloco decodificado.
- **Jogos/cenários afetados:** apenas modos sem JIT (verify).
- **Como corrigir (alto nível):** bulk memcpy em `rep movs` alinhado; opcionalmente cache de decode por PC.
- **Referência técnica:** n/a (observação de código).
- **Nível de confiança:** Alto (estrutura); números NÃO VERIFICADO.

### ACHADO-CPU-22: Código morto inofensivo no crate (variedades nunca produzidas pelo decoder)
- **Categoria:** CPU
- **Severidade:** Baixa (informativo)
- **Impacto esperado:** nenhum; risco de divergência interpreter↔JIT se um braço morto for "ativado" só num lado.
- **Evidência:** `decode.rs:229` (`Insn::DivZero` — nenhum braço de decode produz; consumido em `interp.rs:974-980`); `x87.rs:80` + `interp.rs:2702-2713` (`X87::BinaryStRev` — decode nunca produz; o JIT trata em `block.rs:3658`); `sse.rs:257-266` (`Sse::LoadDqa/StoreDqa` — decode produz `Load/Store` com prefix; consumido em `interp.rs:1071-1076`).
- **Descrição:** variantes mantidas por simetria; nenhuma é gerada por `decode()`/`decode_sse()`/`decode_x87()` (buscas confirmadas).
- **Jogos/cenários afetados:** nenhum.
- **Como corrigir:** remover ou documentar como variante de teste.
- **Referência técnica:** n/a.
- **Nível de confiança:** Alto.

---

## 3. Pontos verificados e CORRETOS (para não re-auditar)

- **Shifts ≥32/contagem mascarada &31, count 0 não toca flags** — `interp.rs:760-831` + `tests/shifts.rs:76-84`.
- **ADC/SBB com carry-in e flags corretos** (b_eff inclui carry) — `interp.rs:555-568`; CF/OF/AF via fórmulas SDM — `flags.rs:99-122`.
- **INC/DEC preservam CF** — `interp.rs:587-600`.
- **IMUL partial flags (só CF/OF) e formas 8/16/32-bit** — `flags.rs:179-184`, `interp.rs:627-702`, `tests/mul.rs`.
- **NEG/TEST/AND/OR/XOR flags; paridade de byte baixo** — `flags.rs:80-138`.
- **BTS/BTR/BTC/BT com offset negativo em memória (div_euclid) e máscara por largura em registrador** — `interp.rs:400-439`, `tests/bit_test.rs`.
- **BSF/BSR ZF + destino indefinido mantido** — `interp.rs:440-456`.
- **CMPXCHG8B só-ZF, #UD mod=3 e /0** — `interp.rs:493-509`, `tests/cmpxchg.rs:227-236`.
- **SHLD/SHRD count &31, n>bits indefinido preservado** — `interp.rs:363-399`, `tests/shld_shrd.rs`.
- **String ops com DF/REP/REPNE e terminação ZF correta (scas/cmps), ecx=0 zero iterações** — `interp.rs:2899-2989`.
- **Segmento FS/GS somado ao EA (TEB), modelo flat DS/SS/ES=0** — `decode.rs:2489-2508`.
- **MXCSR honrado nas conversões SSE (cvt*2dq/dq, cvt2si) com indefinido 0x80000000** — `sse.rs:841-871`, `interp.rs:1789-1821`.
- **MIN/MAX/CMPPS com semântica Intel (±0 → segundo operando; NaN → segundo) e tabela de predicados 0-7** — `sse.rs:873-948`, `interp.rs:1999-2103`.
- **FXSAVE/FXRSTOR layout SDM (FTW abreviado, TOP composto, f80 por slot, XMM)** — `interp.rs:2534-2627`, `x87.rs:395-517` (f64↔f80 com RNE verificado por simulação no comentário), `tests/fxsave.rs` (28 asserts).
- **3DNow! completo com semântica do manual AMD (flush de denormais, saturação, sinal do zero)** — `sse.rs:1046-1315`, `tests/dnow.rs` (65 asserts).
- **ModRM/SIB completo p/ 32-bit (SIB base 5 mod=0, index 4 = none)** — `decode.rs:342-404`.
- **Decode nunca panica em opcode desconhecido** (enum `DecodeError` → `Unimplemented`); sem `unsafe`; os 18 `unwrap()` do interp.rs são `try_into()` de slices de tamanho fixo (infallíveis) e os 2 de decode.rs são atrás de `Some()`.

---

## 4. O que NÃO foi analisado / NÃO VERIFICADO

1. **Testes não executados** — não há toolchain Rust no sandbox; todas as afirmações sobre testes são por leitura. `cargo test -p emu-cpu` NÃO VERIFICADO.
2. **Semântica de hardware dos flags do `CMPXCHG`** (ACHADO-CPU-06) — Intel SDM (pseudocódigo) não explicita a ordem; lembrança de AMD APM/Bochs sugere `cmp(acc, DEST)`; requer teste contra hardware/QEMU. O JIT compartilha o decode, então o teste diferencial interno não resolve.
3. **`floor/ceil` do CRT MSVC usa `frndint`?** — não abri os binários dos jogos; o impacto real do ACHADO-CPU-08 depende disso.
4. **`_isnan`/`_statusfp` nos jogos** — não verifiquei quais jogos chamam (ACHADO-CPU-07/11/13).
5. **Contagem exata 754/902** — não re-extraí com script próprio; confio no método declarado em `docs/progress.json` e na verificação qualitativa das categorias (ACHADO-CPU-01/02/15/16/17 confirmadas por leitura). Um script de cobertura de opcodes (estilo `extract_coverage2.py` citado no progress.json) poderia re-gerar o número.
6. **docs/STATUS.md não existe** no repositório — o contexto de status veio de `docs/NEXT.md` e `docs/progress.json` (o task pedia STATUS.md; inexistente no commit 3e57071).
7. **Comportamento em runtime dos panics** (ACHADO-CPU-04) — baseado na semântica documentada do Rust (divisão overflow sempre panica) e no `panic="abort"` do workspace; não reproduzido em execução.
8. **Interação fina com threads do emu-core** (scheduler, o que acontece com `StepResult` nas threads worker) — li só os dois loops de execução (principal e `call_guest`); o scheduler completo de `emu-core` está fora do escopo.
9. **`emu-cpu-jit`** — não auditado (outro agente); apenas referência cruzada de `X87::*` e `Sse::*` compartilhados.
10. **Frequência real de emissão** das instruções ausentes (LOOP, 0F 1F, SSE3, formas 16-bit) nos binários dos jogos — exigiria desmontar os PEs (fora do escopo).
