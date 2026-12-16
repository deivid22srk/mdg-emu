# ACHADO-006: FNSTCW (D9 /7) grava STATUS WORD em vez do control word

**Categoria:** CPU · **Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** P (pequeno)
**Áreas de impacto:** compatibilidade / robustez
**Veredito do Crítico:** CONFIRMADO (Rodada 1, re-verificado nas Rodadas 2–4)

## Contexto técnico

Intel SDM Vol 2A: `D9 /7` = **FSTCW/FNSTCW** — grava o **control word** (bits de RC/PC/máscara de exceções) em m16; `DD /7` e `DF E0` = FSTSW/FNSTSW — grava o **status word** (C0-C3, TOP, bits de exceção). `D9 /6` e `D9 /4` = FSTENV/FLDENV (bloco de ambiente de 28 bytes em modo 32-bit, que começa com CW e SW).

O idioma `_control87/_controlfp` e o init do CRT são: `fnstcw [x]` → ler/modificar bits → `fldcw [x]`. Se `[x]` recebe o *status* word, os bits 8-11 do que o guest recarrega são C0/C1/C2 (não PC/RC) e as máscaras de exceção viram lixo. Hoje o dano é latente porque o control word não afeta a aritmética (ACHADO-005); ao implementar RC/PC, o CW carregado viraria lixo e a aritmética ficaria errada de forma não-determinística (dependendo dos CC da última comparação).

## Estado atual no código

- `crates/emu-cpu/src/decode.rs:490-493`: braço `0xD9` mem-form `7 => X87::StoreStatusMem(mem)` — o `X87::StoreStatusMem` grava `fpu.status` (`interp.rs:2877-2881`).
- Intel: `D9 /7` = FSTCW/**FNSTCW** (control word); `DD /7` = FSTSW (status word — **mapeado corretamente** em `decode.rs:638`); `D9 /6` = FSTENV (aproximado aqui por `StoreControlMem`, `decode.rs:491`).
- Nenhum teste cobre fstcw (busca sem resultado em `tests/`).

## O que está errado / faltando e por quê

Uma troca de opcode: `/7` do mapa D9 deveria gravar o control word, e grava o status word. O guest faz `fnstcw [x]; …; fldcw [x]` e recarrega lixo. Hoje o emulador é autoconsistente por acidente (o CW não é consultado), mas a correção do ACHADO-005 (RC/PC) torna este bug imediatamente visível: `_control87/_controlfp/_fpreset` (CRT e engines D3D) passariam a gravar/carregar máscaras e RC/PC errados.

## Passo a passo de implementação

1. **`decode.rs:490-493`:** trocar `7 => X87::StoreStatusMem(mem)` por `X87::StoreControlMem` (variante já existente no enum, usada pela aproximação do FSTENV em `decode.rs:491`).
2. **`interp.rs`:** garantir que o executor de `X87::StoreControlMem` grave `fpu.control` em m16 (gravação de 2 bytes; o `write_op` já mascara `Reg16` — `interp.rs:326-329`).
3. **FSTENV/FLDENV (D9 /6, D9 /4):** no mínimo, serializar CW+SW corretamente; o bloco de 28 bytes completo é o follow-up ideal.
4. **Testes:** novo `crates/emu-cpu/tests/fnstcw.rs`: `fnstcw [x]` grava 0x037F (CW default do `Fpu`, `x87.rs:189`); `fldcw [x]` restaura; integração com RC do ACHADO-005 (`fnstcw; or word [x], RC_trunc; fldcw; frndint`).

## Dependências

- ACHADO-005 (o valor do CW só passa a importar quando RC/PC forem honrados; as duas correções devem aterrissar na mesma janela para não ativar o bug latente).
- Nenhuma outra.

## Critérios de aceite

- `cargo test -p emu-cpu --test fnstcw` passa.
- Após `fnstcw [m16]` com CW default, `mem[m16] == 0x037F` (não o status word).
- `cargo test -p emu-cpu` completo sem regressão; `EMU_JIT_VERIFY=1` mantém 0 divergências.

## Como testar

- Novo teste `crates/emu-cpu/tests/fnstcw.rs` no padrão do projeto (`decode_x87` + `step` em memória sintética): comparação byte-a-byte do m16 gravado contra o CW/SW esperados; idem para `DD /7` (garantir que a troca não quebrou o FSTSW correto).
- Diferencial: `MDG_JIT_EXEC=1 cargo test -p emu-cpu --test differential`.
- Cenário de jogo: snippet guest que replica `_control87(_MCW_RC, _RC_TRUNC)` e verifica que o RC aplicado via `fldcw` chega ao FRNDINT (com ACHADO-005).

## Riscos e armadilhas

- **Não trocar o DD /7:** o FSTSW (`decode.rs:638`) está correto e é usado pelo idioma `fnstsw ax` (bugs históricos já corrigidos — §1.4 da fonte); a mudança é só no braço D9 /7.
- **JIT:** conferir que o JIT não tem emissão própria de fstcw (o x87 do JIT é tratado pelo mesmo modelo `X87::*` compartilhado).
- **Dano latente virando dano real:** se ACHADO-005 aterrissar antes deste, `_control87` quebra de vez — ordem sugerida: corrigir juntos.

## Referências

- Intel SDM Vol 2A — FSTCW/FNSTCW (D9 /7), FSTSW/FNSTSW (DD /7, DF E0), FSTENV/FLDENV (D9 /6, D9 /4).

## Fontes internas

- CPU-10 (investigador-cpu.md).
- Vereditos: critico-cpu-jit.md — CPU-10 CONFIRMADO (DD /7 conferido por leitura do arquivo).
