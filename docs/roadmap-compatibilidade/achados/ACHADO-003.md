# ACHADO-003: Flags: ROL/ROR clobberam SF/ZF/PF/AF (SDM) e CMPXCHG calcula flags na ordem invertida

**Categoria:** CPU · **Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** P (pequeno)
**Áreas de impacto:** compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodada 1, re-verificado nas Rodadas 2–4)

## Contexto técnico

Intel SDM Vol 2A (ROL/ROR), "Flags Affected": **CF e OF; SF, ZF, AF e PF não são afetados**. OF só é definido para count=1 (ROL: OF = MSB(result) ⊕ CF; ROR: OF = MSB(result) ⊕ bit(c)). Ou seja, rotações com count≠0 não podem tocar SF/ZF/PF/AF.

CMPXCHG: quando a comparação falha (EAX ≠ DEST), o hardware calcula as flags de uma subtração acumulador−DEST. Prova externa (Rodada 2): o QEMU master (`target/i386/tcg/emit.c.inc::gen_CMPXCHG`) emite `tcg_gen_sub_tl(decode->cc_dst, cmpv, oldv)` com `cmpv` = acumulador (EAX) e `oldv` = DEST — **flags de acc−DEST**, confirmando a redação da AMD APM Vol 5 ("CMP accumulator, destination"). A redação do Intel SDM (pseudocódigo) é ambígua; o emulador seguiu a leitura literal Intel e diverge do hardware real.

## Estado atual no código

- **ROL/ROR (CPU-05):** `crates/emu-cpu/src/interp.rs:804-829` — braços Rol/Ror computam CF corretamente, mas o epílogo comum faz `set_logic_flags(&mut regs.eflags, r, size); set_cf(...); if !matches!(insn, Rol|Ror) { set_of(...) }` — ou seja, para rotações o `set_logic_flags` (que zera CF e escreve SF/ZF/PF/AF do resultado, `flags.rs:125-138`) roda e o **OF nunca é escrito**. Pior: com CL múltiplo da largura (ex.: `rol al, cl` com CL=16), `cnt = c % bits == 0` mas `n = c & 31 != 0` (`interp.rs:781,805`) → **valor inalterado e SF/ZF/PF clobbered** mesmo assim.
- `tests/shifts.rs` não tem Rol/Ror (rg vazio) — só SHL/SHR/SAR.
- **CMPXCHG (CPU-06):** `crates/emu-cpu/src/interp.rs:464-468`: `let raw = v.wrapping_sub(acc); set_add_sub_flags(&mut regs.eflags, v, acc, raw, size, true);` — `v` é o DEST e `acc` o acumulador, i.e. flags de **DEST−acc**. O teste `tests/cmpxchg.rs:78-97` codifica e documenta deliberadamente "dst - acc" citando Intel SDM.

## O que está errado / faltando e por quê

1. **ROL/ROR clobberam SF/ZF/PF/AF** e deixam OF obsoleto (nunca escrito). Código que empilha `ror`+`test` usando o mesmo conjunto de flags (hashes/checksums típicos da era) diverge silenciosamente do hardware. O caso CL múltiplo da largura é o mais grave: o valor não muda, mas as flags sim.
2. **CMPXCHG na ordem invertida:** CF/SF/OF/AF/PF ficam invertidos quando a comparação falha. Praticamente todo código real só testa ZF (que é simétrico: a==b em ambas as ordens), o que explica o impacto limitado — mas qualquer filtro que consulte CF/SF após `cmpxchg` falho diverge. O teste existente **pina a ordem errada** e precisa ser reescrito junto com a correção; o teste diferencial interno JIT↔intérprete não detecta porque os dois lados compartilham o mesmo decode/exec.

## Passo a passo de implementação

1. **`interp.rs` (epílogo de shifts, 804-829):** braço separado para Rol/Ror — não chamar `set_logic_flags`; setar CF; setar OF **só para count==1** com as fórmulas do SDM (ROL: OF = MSB(result) ⊕ CF; ROR: OF = MSB(result) ⊕ bit(c)). Count 0 continua não tocando flags (já correto — `interp.rs:760-831` + `tests/shifts.rs:76-84`).
2. **`interp.rs:464-468` (CMPXCHG):** trocar a ordem dos operandos do `set_add_sub_flags` para flags de acc−DEST (`acc.wrapping_sub(v)` com operandos `acc, v`).
3. **Reescrever `tests/cmpxchg.rs:78-97`** com a ordem correta (acc−dest) e atualizar o comentário que cita o Intel SDM (substituir pela referência AMD APM Vol 5 + prova QEMU).
4. **Testes de rotação:** estender `tests/shifts.rs` (ou novo `crates/emu-cpu/tests/rot_flags.rs`): `rol`/`ror` com count≠0 não alteram SF/ZF/PF/AF; OF só para count=1; caso CL=16 em `rol al,cl` preserva flags.

## Dependências

- Nenhuma.

## Critérios de aceite

- `cargo test -p emu-cpu --test shifts` passa com os novos asserts de Rol/Ror.
- `cargo test -p emu-cpu --test cmpxchg` passa com a ordem acc−dest.
- `cargo test -p emu-cpu` completo sem regressão; `EMU_JIT_VERIFY=1` mantém 0 divergências.
- Caso sintético `rol al, 16` não altera SF/ZF/PF/AF (estado atual: clobbered).

## Como testar

- Estender `crates/emu-cpu/tests/shifts.rs` com uma seção "rotations & flags" (mesmo estilo dos asserts existentes) e reescrever a seção de flags de `crates/emu-cpu/tests/cmpxchg.rs`.
- Diferencial: `MDG_JIT_EXEC=1 cargo test -p emu-cpu --test differential` (o JIT compartilha decode — mudanças em flags aparecem no verify).
- Validação externa recomendada (já usada pela Rodada 2): comparar as flags produzidas contra QEMU (`gen_CMPXCHG`) e/ou execução em hardware real para o par de casos `rol` count≠1 e `cmpxchg` falho.

## Riscos e armadilhas

- **Epílogo compartilhado:** o mesmo epílogo atende SHL/SHR/SAR (corretos hoje, ver §3 da fonte); isolar bem o braço Rol/Ror para não mudar os demais.
- **Código guest "acostumado" ao bug:** improvável (ZF é simétrico e é o bit usado em código real), mas rodar os 4 jogos em modo verify após a troca de CMPXCHG.
- **JIT:** rotacões/flags fluem pelo mesmo decode; confirmar que o JIT não tem fórmula de OF própria que precise do mesmo ajuste (o verify detecta divergência, mas melhor corrigir os dois lados na mesma passada).

## Referências

- Intel SDM Vol 2A — ROL/ROR, "Flags Affected"; CMPXCHG (redação ambígua).
- AMD APM Vol 5 (rev. 3.x) — CMPXCHG: "CMP accumulator, destination".
- QEMU master — `target/i386/tcg/emit.c.inc::gen_CMPXCHG`.

## Fontes internas

- CPU-05 (investigador-cpu.md); CPU-06 (investigador-cpu.md, elevado para Alto com prova QEMU na Rodada 2).
- Vereditos: critico-cpu-jit.md — CPU-05 CONFIRMADO; CPU-06 CONFIRMADO com prova externa; rodada-02-investigador.md Parte A (linha CPU-06).
