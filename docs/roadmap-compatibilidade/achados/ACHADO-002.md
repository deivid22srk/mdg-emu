# ACHADO-002: DIV/IDIV: semântica 16-bit errada, #DE ausente no 32-bit, panic i64::MIN/-1 com panic="abort", zero testes dedicados

**Categoria:** CPU · **Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** M (médio)
**Áreas de impacto:** compatibilidade / robustez
**Veredito do Crítico:** CONFIRMADO (Rodada 1, re-verificado nas Rodadas 2–4)

## Contexto técnico

Intel SDM Vol 2A (DIV/IDIV): a forma r/m16 divide **DX:AX** pelo operador e produz quociente em **AX** e resto em **DX**; a forma r/m32 divide **EDX:EAX**. Se o quociente não cabe no destino, o hardware levanta **#DE** (Intel SDM Vol 1 §7.3.1) — no Windows isso vira `EXCEPTION_INT_DIVIDE_BY_ZERO` (0xC0000094) e o SEH do jogo pode tratar (ver ACHADO-007).

Rust: `i64::MIN / -1` é overflow de divisão e **panica incondicionalmente** ("attempt to divide with overflow" — o check é sempre emitido pelo rustc para evitar o UB de `sdiv` no LLVM). O workspace compila com `panic = "abort"` no release (`Cargo.toml:60`; perfil `fastdev` idem, linha 54), então o panic aborta o processo inteiro do emulador — não é capturable.

Correção de escopo consolidada nas Rodadas 2–4: o panic `i64::MIN/-1` só ocorre no caminho 32/64-bit (`interp.rs:752-755`); o caminho 16-bit passa por i64 (sem panic); o 8-bit não pode estourar i32 — lá o bug é ausência de #DE, não panic.

## Estado atual no código

- **`Insn::Div`** (`crates/emu-cpu/src/interp.rs:704-733`): `if size == 1 { … } else { let dividend = ((regs.edx as u64) << 32) | regs.eax …  regs.eax = q as u32; }` — **não há caminho `size == 2`** (a forma 16-bit cai no `else` com dividendo EDX:EAX) e **não há verificação de quociente no caminho 32-bit**. O check `q > 0xFF` só existe no 8-bit (`interp.rs:718-724`); o trecho 32/64-bit sem check está em `interp.rs:728-732`. O decode produz `size=2` com `66 F7 /6` (`decode.rs:2827-2834`).
- **`Insn::Idiv`** tem o mesmo padrão (`interp.rs:735-758`).
- **Panic (CPU-04):** `interp.rs:752-755`: `let dividend = (((regs.edx as u64) << 32) | regs.eax as u64) as i64; let divisor = b as i64; let q = dividend / divisor;` — `i64::MIN / -1` panica.
- **IDIV r/m8 (CPU-25):** divisor zero-extendido em vez de sign-extendido (`interp.rs:737` + `read_op:292-306`) — quociente errado para divisores negativos.
- **Zero rede de testes (CPU-25):** `rg "Div|Idiv" crates/emu-cpu/tests/` vazio — nenhum teste dedicado a DIV/IDIV em nenhum tamanho. (String ops **têm** testes — `differential.rs:418,1849` — mas condicionais a `MDG_JIT_EXEC=1`.)
- **JIT:** o JIT tem Div/IDIV nativos no inventário do `supported()` (`jit.rs:1432-1451`).

## O que está errado / faltando e por quê

1. **Semântica 16-bit:** `div cx` lê EDX:EAX como dividendo e escreve EAX/EDX completos — deveria usar DX:AX/AX/DX. Corrupção silenciosa de bits altos.
2. **#DE ausente no 32/16-bit:** `div` 32-bit com quociente > 2^32-1 trunca silenciosamente em vez de levantar #DE; no hardware o SEH do guest receberia a exceção (álgebra de física/áudio mal condicionada é o gatilho clássico).
3. **Panic com `panic="abort"`:** EDX:EAX = 0x8000_0000_0000_0000 com divisor -1 (ex.: resíduo de magnitudes grandes negativas) aborta o emulador inteiro num caso que no hardware é #DE tratável.
4. **IDIV r/m8:** divisor zero-extendido — resultados errados para qualquer divisor negativo em 8 bits.
5. **Nenhum teste:** os bugs acima não têm rede de regressão; qualquer refactor de `interp.rs` pode reintroduzi-los sem sinal.

## Passo a passo de implementação

1. **`interp.rs` — `Insn::Div`/`Insn::Idiv`:** adicionar ramo `size == 2` (dividendo DX:AX, quociente AX, resto DX); garantir escrita de 16 bits nos registradores (o `write_op` já mascara `Reg16` — `interp.rs:326-329`).
2. **Check de quociente nos três tamanhos** → `StepResult::Raise` (#DE): 8-bit `q > 0xFF` (já existe, `interp.rs:718-724`); 16-bit `q > 0xFFFF` (unsigned) e fora de i16 (signed); 32/64-bit `q > 0xFFFFFFFF`/fora de i32.
3. **Pré-check antes da divisão:** `(dividend == i64::MIN && divisor == -1)` → `Raise` (#DE) em vez de dividir; divisor == 0 → `Raise` (caminho existente).
4. **Corrigir a extensão do divisor no IDIV r/m8** (`interp.rs:737`): sign-extend via `read_op` apropriado.
5. **NTSTATUS:** no ramo de overflow usar 0xC0000095 (ver ACHADO-007/CPU-20 — hoje até o overflow usa 0xC0000094).
6. **JIT:** conferir que o caminho nativo Div/IDIV (`jit.rs:1432-1451`) tem a mesma política de #DE ou que blocos com divisão "arriscada" voltem ao intérprete; rodar o diferencial após a mudança.
7. **Testes:** novo `crates/emu-cpu/tests/div_idiv.rs` cobrindo: `div`/`idiv` 8/16/32; `66 F7 /6` (forma 16-bit DX:AX); overflow de quociente → `StepResult::Raise`; `i64::MIN/-1` → `Raise` (não panic); IDIV r/m8 com divisor negativo.

## Dependências

- ACHADO-007 (o `Raise` de #DE precisa de destino — SEH do guest — para ter efeito completo; hoje `Raise` termina com `exit 4`).
- ACHADO-010 (mesma família "formas 16-bit/prefixo 0x66"; sugere-se implementar em sequência).

## Critérios de aceite

- `cargo test -p emu-cpu --test div_idiv` passa (inclui os casos de overflow e `i64::MIN/-1`).
- `cargo test -p emu-cpu` completo sem regressão.
- `EMU_JIT_VERIFY=1` mantém 0 divergências intérprete↔JIT.
- Execução com o perfil release (`panic = "abort"`) não aborta mais em `i64::MIN/-1` — o caso termina como `StepResult::Raise` no teste.
- `MDG_JIT_EXEC=1 cargo test -p emu-cpu --test differential` segue passando.

## Como testar

- Novo teste dedicado `crates/emu-cpu/tests/div_idiv.rs` no padrão do projeto (bytes montados à mão + memória sintética, estilo `tests/mul.rs`/`tests/shifts.rs`): `F7 /6` 16-bit, `F7 /7` 32-bit com EDX:EAX extremo, `F6 /7` 8-bit com divisor negativo, divisor zero, e o par `i64::MIN/-1`.
- Diferencial: `MDG_JIT_EXEC=1 cargo test -p emu-cpu --test differential`.
- Cenário sintético via CLI: executar um snippet guest que faz `idiv` com quociente out-of-range dentro de `__try` — com ACHADO-007 implementado, o filtro captura 0xC0000095; sem ele, o run termina com `exit 4` (estado atual esperado até lá).

## Riscos e armadilhas

- **JIT nativo:** divisão nativa do host com quociente out-of-range levanta SIGFPE no host; a política de #DE precisa de guarda equivalente no emissor JIT (verificar `jit.rs:1432-1451`), senão o bug migra de abort (panic) para crash (SIGFPE).
- **Mudança de comportamento silencioso:** títulos que hoje "funcionam" com o truncamento errado podem começar a levantar #DE — é a semântica correta, mas roda os 4 jogos em modo verify antes de fechar.
- **`read_op` de 8-bit:** corrigir a extensão sem quebrar o MUL/IMUL 8-bit (que está correto — ver §3 da fonte).

## Referências

- Intel SDM Vol 2A — DIV/IDIV (DIV r/m16: DX:AX por r/m16; "if the quotient is too large → #DE").
- Intel SDM Vol 1 §7.3.1 — #DE (divide error).
- Rust Reference — "Division overflow"; LLVM `sdiv` UB.
- MSDN NTSTATUS — EXCEPTION_INT_DIVIDE_BY_ZERO (0xC0000094) / EXCEPTION_INT_OVERFLOW (0xC0000095).

## Fontes internas

- CPU-03 (investigador-cpu.md); CPU-04 (investigador-cpu.md); CPU-25 (rodada-02-investigador.md, Parte B.3).
- Vereditos: critico-cpu-jit.md — CPU-03/04 CONFIRMADO (com correção de escopo do CPU-04 na Rodada 2); rodada-03-investigador.md e critico-rodada3-final.md/rodada4 — corpus consolidado.
