# ACHADO-010: Formas 16-bit e prefixos: push/pop 16-bit sempre 4 bytes, m16 lido como 4 bytes em cmov/CallRm/JmpRm, imul 2/3-op ignora op16, CBW (66 98) executa como CWDE, prefixo 0x67 ignorado, LOCK no-op

**Categoria:** CPU · **Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** M (médio)
**Áreas de impacto:** compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodada 1, re-verificado nas Rodadas 2–4; CPU-15 foi PARCIAL na R1 — mecanismo corrigido e reformulado nas Rodadas 2–3)

## Contexto técnico

Intel SDM Vol 2: o prefixo operand-size 0x66 muda a largura de operandos para 16 bits — `PUSH r16` grava 2 bytes e decrementa ESP de 2; `IMUL r16,r/m16,imm16` e `IMUL r16,m16`; `CMOV r16`; `CALL/JMP r/m16` leem o alvo de m16 (2 bytes); `66 98` = **CBW** (AL→AX), enquanto `98` sem prefixo é CWDE (AX→EAX). O prefixo 0x67 muda o address-size (ModRM/SIB de 16-bit — SDM Vol 2A §2.1, Tabelas 2-2/2-3). LOCK (0xF0) é semântica de multiprocessador — em emulação mono-thread é benigno.

**Correção de mecanismo consolidada (Rodadas 2-3):** o mecanismo originalmente descrito no CPU-15 ("escreve 32 bits num Reg16 via `gpr_set` → clobber dos bits altos") **não ocorre** — `write_op` mascara Reg16 (`interp.rs:326-329`), então imul/cmov/movzx/movsx com destino Reg16 **gravam** 16 bits corretamente; **movzx/movsx 16-bit estão corretos**. Os resíduos reais são os listados abaixo (push/pop 4 bytes; leitura de m16 como 4 bytes; imul 2/3-op forçado a 32 bits).

## Estado atual no código

- **(a) push/pop 16-bit (CPU-15):** `decode.rs:2634-2636`: `0x50..=0x57 => Insn::Push(Operand::Reg32(op - 0x50))`, `0x58..=0x5F => Insn::Pop(…)` — ignora `op16` (comentário vazio "// push/pop 16-bit (com prefixo 0x66)" em `decode.rs:2614`); `push32` grava 4 bytes e decrementa ESP de 4 (`interp.rs:281-284`) — hardware `push ax` grava 2 bytes e decrementa 2.
- **(b) m16 lido como 4 bytes (CPU-15):** `interp.rs:939-943` (`Insn::Cmov`): `write_op(&dst, 4, v, …)` com `read_op` usando `operand_size(&src).max(4)` (`interp.rs:941` — lê 4 bytes de um m16); `interp.rs:836-845` (`CallRm`/`JmpRm`): `read_op(&op, 4, …)` fixo — `66 FF /2` leria 4 bytes de memória de um operando de 2.
- **(c) imul 2/3-operandos ignora op16 (CPU-15, reformulado na Rodada 3):** o decoder força 32 bits — `decode.rs:2644-2647` (braço 0x69) e `decode.rs:3012-3015` (braço 0x0F AF): `d.reg(...,4)`/`decode_rm(...,4)` **hardcoded**; `interp.rs:631`: `let size = if dst.is_some() { 4u8 } else { … }` — logo `interp.rs:650` só roda com size=4; a forma de 1 operando 16-bit usa limiar i16 correto (`interp.rs:670`, `prod != prod as i16 as i32`). O decoder tem `op16` disponível (`decode.rs:271,305,350`) mas **nunca o consulta para imul**.
- **(d) CBW (CPU-23):** `decode.rs:2956` (`0x98 => Insn::Cwde`, sem considerar o prefixo 16-bit); `rg Cbw` = 0; `interp.rs:1013-1015` (sempre AX→EAX) e caminho JIT (`block.rs:4729-4734`, sbfm 0..15) nunca derivam AH de AL. (`66 99` = CDQE só existe em 64-bit; em 32-bit é #UD — tolerável. CBW é o caso real.)
- **(e) Prefixos (CPU-16):** `decode.rs:2529-2531`: `Some(0x67) => { d.pos += 1; }` (sem flag); `decode.rs:2532-2534`: `Some(0xF0) => { d.pos += 1; }`; `decode_rm` (`decode.rs:342-404`) só implementa addressing de 32 bits. O `progress.json` declara os 11 prefixos "consumidos" — verdade, porém `0x67` é consumido sem implementação (LOCK sem efeito é aceitável em mono-thread).

## O que está errado / faltando e por quê

O modelo de operandos já tem `Operand::Reg16` e o decode respeita 0x66 em geral, mas os executores citados fixam tamanho 32 — corrupção de bits altos/stack desalinhado quando código 16-bit ocorre (thunking 16→32, asm manual). CBW quebra o sign-extend de byte em qualquer código que o use com prefixo 0x66. O 0x67 sem ModRM/SIB 16-bit decodifica endereços errados silenciosamente (raro em PEs 32-bit, mas falha silenciosa é a pior classe). Categorias (a)-(c) + (d) são bugs de comportamento; (e) é omissão com política "falha silenciosa" — deve pelo menos virar erro ruidoso.

## Passo a passo de implementação

1. **`decode.rs` — push/pop (0x50-0x5F):** respeitar `op16` → `Operand::Reg16` (o comentário vazio em `decode.rs:2614` indica que o caso era previsto).
2. **`interp.rs` — push/pop:** gravação de 2 bytes e delta de ESP de 2 para a forma 16-bit (`push32` em `interp.rs:281-284` recebe o size).
3. **`decode.rs` — imul 2/3-op (0x69/0x6B, 0x0F AF):** usar `d.reg(idx,2)`/`decode_rm(...,2)` quando `op16`; **`interp.rs` — `Insn::Imul`:** size do destino (não fixar 4) e limiar i16 quando size==2 (a fórmula correta já existe na forma 1-op, `interp.rs:670`).
4. **`interp.rs` — Cmov/CallRm/JmpRm:** usar `operand_size` real na leitura (remover o `.max(4)` para m16 em `interp.rs:941` e o `read_op(&op, 4, …)` fixo em `interp.rs:836-845`); a gravação já está protegida pelo `write_op` (máscara Reg16, `interp.rs:326-329`).
5. **CBW:** variante própria `Insn::Cbw` no decode (`decode.rs:2956` — distinguir por `op16`) e executor AL→AX em `interp.rs`; atualizar/recusar no JIT (`block.rs:4729-4734` hoje emite sbfm errado).
6. **0x67:** opção A (completa): ModRM/SIB 16-bit (tabelas rm16) sob flag `addr16`; opção B (menor): retornar `DecodeError::Unknown` explícito para `67`+ModRM para não falhar silenciosamente.
7. **LOCK:** manter no-op, documentar no decode (`decode.rs:2532-2534`) que a semântica é deliberada em mono-thread.
8. **Testes:** novo `crates/emu-cpu/tests/forms16.rs` (`66 50` push ax esp-=2/grava 2 bytes; `66 69` imul r16; `66 FF /2` call m16) e `crates/emu-cpu/tests/cbw.rs` (`66 98` AL→AX).

## Dependências

- Nenhuma dura. Mesma família "formas 16-bit/prefixo 0x66" que o ACHADO-002 (DIV/IDIV 16-bit, `66 F7 /6`) — sugerido implementar em sequência para consolidar o tratamento de `op16`.
- ACHADO-001 (política `Unknown` ruidosa) para a opção B do item 0x67.

## Critérios de aceite

- `cargo test -p emu-cpu --test forms16` e `cargo test -p emu-cpu --test cbw` passam.
- `push ax` (66 50) decrementa ESP de 2 e grava 2 bytes; `imul r16,r/m16,imm16` grava 16 bits com flags (CF/OF) contra limiar i16; `call m16` lê 2 bytes.
- `cargo test -p emu-cpu` completo sem regressão; `EMU_JIT_VERIFY=1` mantém 0 divergências (inclui bloco com `66 98`).
- `0x67`+ModRM não mais falha silenciosamente (Unknown explícito ou addressing 16-bit correto).

## Como testar

- Novos testes `forms16.rs`/`cbw.rs` no padrão do projeto (bytes montados à mão + memória sintética, estilo `tests/mul.rs`/`tests/shifts.rs`).
- Diferencial: `MDG_JIT_EXEC=1 cargo test -p emu-cpu --test differential` (o JIT recusa imul não-reg32 no `supported()` — código 16-bit cai no interpretador; o verify cobre a fronteira).
- Frequência: script de disassembly das seções `.text` dos PEs dos jogos procurando `66 50-5F`, `66 98`, `66 FF` — fecha o "frequência NÃO VERIFICADO" da fonte.

## Riscos e armadilhas

- **Máscara dupla:** `write_op` já mascara Reg16 (`interp.rs:326-329`) — não mascarar duas vezes ao propagar o size.
- **JIT:** o `supported()` recusa imul formas não-reg32 (`jit.rs:2630-2633`); CBW no JIT emite sbfm errado (`block.rs:4729-4734`) — corrigir ou recusar explicitamente até haver tradução correta.
- **`push esp`/`pop esp`:** a ordem correta já está implementada (`interp.rs:524-531`, verificado na Rodada 1) — não quebrá-la ao mudar o size do push.
- **0x67 completo (ModRM/SIB 16-bit) é grande:** se optar pela opção B, garantir que `progress.json` deixe de declarar 0x67 como "implementado" (honestidade da contagem 754/902).

## Referências

- Intel SDM Vol 2 (operand-size prefix; PUSH/POP r16, IMUL r16, CMOV r16, CALL/JMP r/m16, CBW/CWDE 98).
- Intel SDM Vol 2A §2.1 (address-size prefix 0x67), Tabelas 2-2/2-3 (16-bit addressing).

## Fontes internas

- CPU-15 (investigador-cpu.md; reformulado em rodada-02-investigador.md Parte A e rodada-03-investigador.md Parte A); CPU-16 (investigador-cpu.md); CPU-23 (rodada-02-investigador.md, Parte B.3 — origem critico-cpu-jit.md, omissões 1).
- Vereditos: critico-cpu-jit.md — CPU-15 PARCIAL (mecanismo corrigido: `write_op` mascara Reg16; movzx/movsx corretos), CPU-16 CONFIRMADO; critico-rodada3-final.md — CPU-15 ACEITA.
