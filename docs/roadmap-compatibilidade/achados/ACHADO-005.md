# ACHADO-005: x87 precisão/rounding: FRNDINT ignora RC do control word, interno f64 (sem 80-bit), F2XM1 exp2−1, constantes f64, FIST/FISTP cast Rust (satura, NaN→0, ignora RC)

**Categoria:** CPU · **Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** M (médio)
**Áreas de impacto:** compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodada 1, re-verificado nas Rodadas 2–4; omissão do FIST sob RC≠trunc formalizada como CPU-24 na Rodada 1 pelo Crítico)

## Contexto técnico

Intel SDM Vol 1 §8.1.5/§10.5.1: o campo **RC** (bits 10-11 do control word) controla o arredondamento das operações x87 — default do hardware é **RNE (round-to-nearest-even)**, CW default 0x037F. O campo **PC** (bits 8-9) controla a precisão do resultado. **FRNDINT** arredonda ST(0) para inteiro conforme RC (SDM Vol 2, FRNDINT). **FIST/FISTP** arredondam conforme RC antes de converter; com exceções mascaradas (default), valor inválido (NaN/fora da faixa) grava o *integer indefinite* 0x80000000…/0x8000000000000000 (SDM Vol 1 Table 8-2). **F2XM1** é projetado para precisão perto de 0 (|x| < 1) — é a base do `exp()` do CRT. Constantes x87 (pi, log2(e), …) são exatas em 80-bit. Formas de memória: FLD m80 = DB /5, FSTP m80 = DB /7, FBLD/FBSTP = DF /4 e DF /6 (SDM Vol 2A).

O MSVC `_ftol`/`ftol2` (conversão float→int do CRT) usa `fistp` com o CW ajustado — seta RC=trunc explicitamente, o que hoje mascara parcialmente o bug de arredondamento; mas código com `fistp` cru sob CW default diverge (3.5 → 3 aqui, 4 no hardware).

## Estado atual no código

- **FRNDINT (CPU-08):** `crates/emu-cpu/src/interp.rs:2781-2784`: `X87::Round => { let v = fpu.st(0).round(); … }` — `f64::round()` do Rust = half away from zero. O control word é carregado/guardado (`interp.rs:2882-2890`) mas **nunca consultado** (`fpu.control` só aparece em fxsave/fxrstor/fnstcw/fldcw — `interp.rs:2550,2603,2883,2889`). Mesmo com CW default 0x037F (RC=00=RNE), `frndint(0.5)` dá 1.0 aqui e 0.0 no hardware. O `fprem1` do mesmo arquivo usa `round_ties_even` (`interp.rs:2847`) — o utilitário existe e não foi aplicado.
- **Modelo interno (CPU-09):** `x87.rs:162-174` — `Fpu.regs: [f64;8]`, `control: u16` armazenado sem uso em aritmética; cabeçalho `x87.rs:1-9` documenta a decisão ("usamos f64… precisão de 24 bits do CreateDevice será tratada em M6"). Constantes (`fldpi`, `fldl2e`…) como constantes f64 do Rust (`interp.rs:2757-2767`). `F2xm1` = `exp2(x) - 1.0` (`interp.rs:2828-2832`) — para |x| pequeno perde ~11 bits de cancelamento. `FILD` converte i64→f64 com RNE (`interp.rs:60-66`) — valores > 2^53 perdem bits vs hardware (que converte exato em 80-bit).
- **FIST/FISTP (CPU-11 + CPU-24):** `interp.rs:88-100` (`write_x87`): `I32 => let i = v as i32;`, `I64 => let i = v as i64 as u64;` — cast Rust: **NaN→0, overflow satura, trunca sempre** (ignora RC). Hardware (CW exc. mascarado, como está): integer indefinite 0x8000….
- **m80/BCD stubs (CPU-09):** `x87.rs:33-39` — `X87MemKind` não tem F80/BCD; `decode.rs:564-566` (DB/5 = FLD m80 → `Load F64`, lê 8 de 10 bytes); `decode.rs:568-572` (DB/7 = FSTP m80 → `StorePop I64` — grava inteiro!); `decode.rs:718-727` (DF/6 = FBSTP → FISTP m64); DF/4 = FBLD → Nop. `progress.json` marca como "stub".

## O que está errado / faltando e por quê

O x87 do emulador é um modelo f64 com status/CC aproximados. Para jogos 2000-2006 (float/double) o erro acumulado é pequeno, mas cadeias longas de x87 (física de época, routines do CRT) divergem do hardware bit a bit; código que seta PC=24 (`_control87(_PC_24)`) não vê nenhuma mudança. Especificamente: (1) FRNDINT com RC errado quebra semântica de `rint/nearbyint`-like; (2) FIST/FISTP trunca sempre e trata NaN/overflow de forma diferente do integer indefinite — o `fstsw` que acompanha o `fistp` do `_ftol` lê o caminho errado (ver ACHADO-006, que agrava: o CW recarregado é lixo); (3) FLD/FSTP m80 truncam para f64 ou gravam inteiro; (4) F2XM1 e constantes perdem bits contra o hardware.

## Passo a passo de implementação

1. **FRNDINT com RC (interp.rs:2781-2784):** arredondar conforme o RC do CW (RNE por default, down/up/trunc) — espelhar o helper `round_mxcsr` de `sse.rs:841-851` sobre o campo RC do CW (o padrão já existe para MXCSR).
2. **FIST/FISTP (interp.rs:88-100):** checar `is_nan() || fora da faixa` → gravar `i32::MIN as u32` / `i64::MIN as u64` (integer indefinite) antes do cast; para valor válido, aplicar o RC do CW antes do cast (RNE default) — cobre CPU-11 e CPU-24 de uma vez.
3. **FLD/FSTP m80 (decode.rs:564-572):** ler 10 bytes e converter f80↔f64 — a conversão inversa já existe e é verificada para FXSAVE/FXRSTOR (`x87.rs:395-517`, `tests/fxsave.rs`); FBSTP/FBLD mínimos (packed BCD ↔ f64) ou manter stub documentado no progress.json.
4. **F2XM1/constantes:** substituir `exp2(x) - 1.0` por forma estável perto de 0 e (opcional) usar constantes com mais bits; documentar o residual contra o hardware 80-bit.
5. **PC (precision control) — decisão:** opção A (barata, recomendada): aplicar RC/PC onde o CW é consultável (frndint/fist) e mapear m80; opção B (cara, semeadura em `x87.rs:1-9`): subir `Fpu.regs` para f80/u128 simbólico com PC/RC aplicados na escrita — tratado como follow-up, não como pré-requisito deste achado.
6. **JIT:** o JIT usa `frinta` para frndint — consistente com o `f64::round` do intérprete hoje ("o bug do CPU-08 é compartilhado"); corrigir os dois lados na mesma passada para não criar divergência JIT↔intérprete.
7. **Testes:** `crates/emu-cpu/tests/frndint_rc.rs` (0.5 → 0.0 sob CW 0x037F; 1.0 sob RC=trunc) e `crates/emu-cpu/tests/fist_rc.rs` (3.5 → 4 sob RNE; NaN/overflow → 0x80000000…; `_ftol` path com RC=trunc).

## Dependências

- ACHADO-006 (FNSTCW grava status word — enquanto não for corrigido, o CW que o guest recarrega via `fldcw` é lixo; corrigir na mesma janela, senão dar efeito ao RC torna o bug visível).
- ACHADO-004 (classes de NaN coerentes) e ACHADO-008 (bits IE do status para o caminho "não mascarado" do integer indefinite).

## Critérios de aceite

- `cargo test -p emu-cpu --test frndint_rc` e `cargo test -p emu-cpu --test fist_rc` passam.
- `frndint(0.5)` com CW default 0x037F devolve 0.0; `fistp` de 3.5 sob RNE devolve 4; `fistp` de NaN devolve 0x80000000/0x8000000000000000.
- `cargo test -p emu-cpu` completo sem regressão; `EMU_JIT_VERIFY=1` mantém 0 divergências (inclui `fpu_eq` campo a campo).
- `MDG_JIT_EXEC=1 cargo test -p emu-cpu --test differential` segue passando.

## Como testar

- Novos testes `frndint_rc.rs`/`fist_rc.rs` no padrão do projeto (bytes montados: `D9 FC`-family via decode_x87 + step, CW setado via `fldcw`), estendendo o estilo de `tests/fxsave.rs` (28 asserts) e dos testes x87 arith/transc existentes.
- Diferencial: `MDG_JIT_EXEC=1 cargo test -p emu-cpu --test differential`.
- Cenário de jogo: snippet guest `_control87(CW_DEFAULT, 0); fistp` e comparação contra hardware/QEMU real para os casos de borda (0.5, 3.5, NaN, overflow).

## Riscos e armadilhas

- **Jogos que funcionam "por sorte":** `_ftol`/`ftol2` seta RC=trunc explicitamente — caminho dominante coincide hoje; mudar o default pode alterar resultados em código com `fistp` cru (é a correção certa; rodar os 4 jogos em verify antes de fechar).
- **`fpu.control` hoje é storage morto:** ao começar a consultá-lo, o valor que chega depende de ACHADO-006 (FNSTCW errado) — implementar as duas correções juntas, senão o RC fica "funcional com lixo".
- **Máscara dupla de Reg16/precisão:** não aplicar RC duas vezes (interpreter + helper de sse.rs) — definir um único ponto de arredondamento.
- **Escopo do m80/BCD:** converter m80 lendo 10 bytes é obrigatório; packed BCD completo pode ficar como stub documentado (progress.json) para não inflar o esforço.

## Referências

- Intel SDM Vol 1 §8.1.5/§10.5.1 (RC/PC fields), Cap. 8 (x87 precision/rounding, constantes 80-bit), Table 8-2 (FIST "integer indefinite").
- Intel SDM Vol 2A — FRNDINT, FIST/FISTP, F2XM1, FLD/FSTP m80 (DB /5, DB /7), FBLD/FBSTP (DF /4, DF /6).
- Compatibilidade Rust — `f64::round` (half away from zero) vs `round_ties_even` (usado em `fprem1`, `interp.rs:2847`).

## Fontes internas

- CPU-08 (investigador-cpu.md); CPU-09 (investigador-cpu.md); CPU-11 (investigador-cpu.md); CPU-24 (rodada-02-investigador.md, formalizado como omissão da Rodada 1 — "FIST/FISTP ignora o campo RC", critico-cpu-jit.md, omissões 2).
- Vereditos: critico-cpu-jit.md — CPU-08/09/11 CONFIRMADO; CPU-24 registrado como omissão oficial da Rodada 1.
