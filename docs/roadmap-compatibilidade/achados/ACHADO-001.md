# ACHADO-001: Decodificador x86: encodings não implementados encerram a emulação (0F 1F, 0F 19–1E, LOOP/LOOPE/LOOPNE, SSE3 mapa 0F 38/0F 3A)

**Categoria:** CPU · **Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** M (médio)
**Áreas de impacto:** compatibilidade / robustez
**Veredito do Crítico:** CONFIRMADO (Rodada 1, re-verificado nas Rodadas 2–4)

## Contexto técnico

No x86, `0F 1F /0` é o NOP multi-byte (Intel SDM Vol 2A, "NOP") usado como padding de alinhamento por praticamente todos os compiladores da época — MSVC 7.x/ICL emitem `0F 1F` para alinhamento de laços (executado a cada iteração); MSVC 6.0 usa `0x90`/`mov edi,edi`. `LOOP/LOOPE/LOOPNE` (E0–E2) decrementam ECX e saltam condicionalmente (SDM Vol 2A, LOOP/LOOPcc); compiladores MSVC raramente os emitem, mas Delphi/Borland e asm inline usam. O SSE3 adiciona HADD/HSUB/ADDSUB/MOV*DUP; o SSSE3 é o mapa de três bytes `0F 38 xx`/`0F 3A xx` (pshufb, palignr etc. — Intel SDM Vol 2A, SSE3/SSSE3 opcode maps).

No mdg-emu, um opcode que não tem braço no decodificador devolve `DecodeError::Unknown`, que vira `StepResult::Unimplemented`, e o CLI encerra a emulação com `exit(3)` (`crates/emu-cli/src/main.rs:1026-1031`). No JIT, blocos com a instrução caem para o interpretador e morrem igualmente. Ou seja: **qualquer padding de alinhamento executado mata o processo** — não é "instrução ignorada", é fim da emulação.

## Estado atual no código

- **`0F 1F` e família `0F 19–1E` (CPU-01):** `crates/emu-cpu/src/decode.rs:3202` (`_ => return Err(DecodeError::Unknown)` no `match op2` do `0x0F`); busca confirma ausência de braço `0x1F`/`0x19..0x1E` no `decode.rs` inteiro (o único `0x18` é prefetch, `decode.rs:3065`). `docs/progress.json` (nota da família "0F (2-byte)") lista `0x19-0x1F` como sem cobertura.
- **`LOOP/LOOPE/LOOPNE` (CPU-02):** `decode.rs:2672` (`0xE3 => Insn::Jecxz`) é o único braço do bloco E0-E3 no match principal (leitura completa de `decode.rs:2548-3206`: não há `0xE0|0xE1|0xE2`). Os hits `0xE0|0xE1|0xE2` em `decode.rs:1893-1907` são SSE (pavgb/pshift) dentro de `decode_sse`, não LOOP. Não existe `Insn::Loop` no crate.
- **SSE3/SSSE3 (CPU-17):** `decode.rs:1120-1124,1181-1184` (`F2/F3 0F 12/16` → `Ok(None)` — movsldup/movddup/movshdup); fallback `decode.rs:2434-2437` (`_ => { d.pos = start; return Ok(None); }`) no fim de `decode_sse`; ausência de braços `0x7C/0x7D/0xD0/0xF7` no `match op2` (`decode.rs:2985-3203`) faz `0F 7C/7D/0D0/0F7` → `DecodeError::Unknown`. Do SSE3, só FISTTP (por coincidência: `write_x87` sempre trunca) e LDDQU (`decode.rs:1997-2015`) existem. SSSE3 (`0F 38 xx`/`0F 3A xx`) não tem nenhum caminho — o decode nem lê o terceiro byte.
- **Cobertura declarada (`docs/progress.json`, verificada por leitura):** base 1-byte 187/236, 0F (2-byte) 192/256, SSE3 2/13, SSE2 126/144. Os `Insn` são `Copy` e o decode nunca panica em opcode desconhecido (`DecodeError` → `Unimplemented`).

## O que está errado / faltando e por quê

Três famílias de encodings executáveis caem em `Err(Unknown)` e encerram a emulação com `exit 3`:

1. **NOP longo e afins:** MSVC 7.x/ICL alinham laços com `0F 1F` — qualquer binário de VC 7.0/7.1+ com alinhamento de loop de 9+ bytes dispara. Os 3 jogos de teste atuais passam hoje porque MSVC 6.0 usa `0x90`/`mov edi,edi` (coerente com "não disparou ainda"), mas é questão de tempo/decodificador de jogo novo.
2. **LOOPcc:** ausentes do match principal; Delphi/Borland e asm inline os usam.
3. **SSE3/SSSE3:** compiladores MSVC 6.0-7.1 não emitem SSE3, mas jogos 2005-2006 com paths SSE3 manuais (motores com `addsubps`, streamers com `movshdup`) morrem em `Unimplemented`.

Não há fallback "decodifica comprimento e ignora": o `_` do mapa 2-byte aborta o run inteiro por uma instrução de padding.

## Passo a passo de implementação

1. **`decode.rs` (mapa `0x0F`):** braço `0x19..=0x1E | 0x1F` que decodifica/consome o ModRM e executa como `Insn::Nop` — `0F 1F /0` é NOP com memória; `0F 19/1C-1E` são `#UD` no hardware e devem mapear para `Unknown` (política ruidosa — ver Riscos).
2. **`decode.rs` + `interp.rs` (LOOPcc):** variante nova `Insn::Loop { rel, kind }` com braços `0xE0/0xE1/0xE2` no match principal (`decode.rs:2548-3206`); no executor: ECX != 1 → salta; LOOPE/LOOPNE consultam ZF além da contagem.
3. **`decode_sse`:** braços `0x7C/0x7D` (haddps/haddpd, hsubps/hsubpd), `0xD0` (addsubps/addsubpd) e `0xF7` (maskmovq/maskmovdqu) no `match op2`; para movsldup/movshdup/movddup, tratar os prefixos F2/F3 hoje devolvidos como `Ok(None)` em `decode.rs:1120-1124,1181-1184`.
4. **SSSE3:** decoder de 3 bytes (`0F 38 xx`/`0F 3A xx`) + tabela mínima (pshufb/palignr são os mais comuns); operações element-wise podem reusar os helpers de `sse.rs`.
5. **JIT:** garantir que as variantes novas caiam no fallback do intérprete (`supported()`, `jit.rs:2496-2648` — `_ => false`) até haver tradução nativa; nada a emissão ainda.
6. **Testes:** novo `crates/emu-cpu/tests/loop_longnop.rs` (`0F 1F /0` consome ModRM e avança; E0-E2 decrementam ECX e saltam) e `crates/emu-cpu/tests/sse3.rs` (haddps/addsubps/movshdup element-wise).

## Dependências

- Nenhuma. (CPU-21 observa que o intérprete é fallback do JIT — as variantes novas por padrão não são JIT-sucedidas, o que é seguro.)

## Critérios de aceite

- `cargo test -p emu-cpu --test loop_longnop` e `cargo test -p emu-cpu --test sse3` passam.
- `cargo test -p emu-cpu` completo sem regressão (23 arquivos de teste, 562 asserts hoje).
- `EMU_JIT_VERIFY=1` mantém 0 divergências intérprete↔JIT.
- Execução headless dos 4 jogos (Madagascar/Antz/SpongeBob/Batman) não encerra com `exit 3` em caminho de decode; com `EMU_BUDGET` limitado, nenhum run termina por `Unimplemented`.
- `docs/progress.json` (família 0F e SSE3) atualizado para refletir a nova cobertura.

## Como testar

- Unitários por leitura de bytes (padrão do projeto, `crates/emu-cpu/tests/*.rs`): montar à mão `0F 1F 00` / `66 F7`-style seqs / `E0 rel8` e `step` numa memória sintética — mesmo estilo de `tests/shifts.rs`/`tests/cpuid.rs`.
- Diferencial JIT↔intérprete: `MDG_JIT_EXEC=1 cargo test -p emu-cpu --test differential` (suíte existente em `crates/emu-cpu/tests/differential.rs`).
- Frequência real nos binários: script de disassembly leve das seções `.text` dos PEs dos jogos (estilo `extract_coverage2.py` citado no `progress.json`) para medir quantos sites tocam `0F 1F`/LOOP/SSE3 — fecha o "NÃO VERIFICADO" de frequência da fonte.

## Riscos e armadilhas

- **Política para `0F 19/1C-1E`:** são `#UD` no hardware; mapeá-los para NOP esconderia bugs do guest. Recomendado `Unknown` explícito (erro ruidoso), mantendo só `0F 1F` como NOP.
- **Não tocar o braço de prefetch `0x18`** (`decode.rs:3065`) já existente.
- **SSSE3 pode ser grande:** escopar à tabela mínima (pshufb/palignr) e deixar o mapa `0F 3A` restante como `Unknown` ruidoso; não prometer cobertura completa do mapa no progress.json.
- **FISTTP "por acidente":** hoje existe só porque `write_x87` sempre trunca (ver ACHADO-005); se o RC do control word passar a ser honrado lá, o SSE3 FISTTP precisa de truncamento explícito.

## Referências

- Intel SDM Vol 2A — opcode map (0F 1F NOP r/m; LOOP/LOOPcc E0-E2).
- Intel SDM Vol 2A — SSE3/SSSE3 opcode maps (F2/F3 0F 12/16; 0F 7C/7D/0D0; mapa de três bytes 0F 38/0F 3A).
- Intel SDM Vol 3 — classe fault/trap de #UD (política ruidosa).

## Fontes internas

- CPU-01 (investigador-cpu.md); CPU-02 (investigador-cpu.md); CPU-17 (investigador-cpu.md).
- Vereditos: critico-cpu-jit.md — CPU-01/02/17 CONFIRMADO.
