# ACHADO-008: Falhas x87 silenciosas: reg vazio lê 0.0 (sem stack fault), op inválida → NOP, bits de exceção do status nunca setados

**Categoria:** CPU · **Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** M (médio)
**Áreas de impacto:** robustez / compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodada 1, re-verificado nas Rodadas 2–4)

## Contexto técnico

Intel SDM Vol 1 §8.6.8: usar um registrador da pilha x87 marcado como vazio (tag empty) gera *invalid-operation* (stack overflow/underflow). Com as exceções **mascaradas** (CW default 0x037F), o resultado é o **QNaN indefinido** — não 0.0. O status word x87 carrega flags de exceção nos bits 0-5 (IE/DE/ZE/OE/UE/PE) mais SF/ES — código guest consulta essas flags via `FNSTSW`/`FSTENV` (`_clear87/_statusfp` do CRT). Com exceções não-mascaradas, o hardware levanta #MF, que no Windows vira exceção despachável ao SEH (ver ACHADO-007).

Combinações inválidas de opcode x87 (D8–DF) geram #UD no hardware — não devem executar como operação vazia.

## Estado atual no código

- **Registrador vazio lê 0.0:** `crates/emu-cpu/src/x87.rs:204-206` — `st(i)` retorna `regs[phys]` sem checar `tags`.
- **Bits de exceção nunca setados:** `x87.rs:189-194` — o `status` nunca recebe os bits 0-5 (IE/DE/ZE/OE/UE/PE/SF/ES) em nenhuma escrita (busca no arquivo); as únicas escritas de status são os CC C0/C1/C2/C3 (`x87.rs:288-296, 355-363`).
- **Op inválida → NOP silencioso:** `decode.rs:475-493, 820, 865` — `_ => X87::Nop` para combos D8-DF inválidos; o `progress.json` confirma: "decode_x87() never returns Unknown — invalid combos execute as silent NOP".

## O que está errado / faltando e por quê

1. **Bugs de balanceamento de pilha FPU do guest passam batidos:** no hardware, `fadd st(0), st(7)` com ST(7) vazio produz QNaN indefinido e seta IE|SF; aqui produz 0.0 e não sinaliza nada. O resultado 0.0 contamina a física/render em silêncio e o diagnóstico do bug real (pilha desbalanceada pelo jogo) fica impossível.
2. **`_clear87/_statusfp` do CRT leem sempre 0:** qualquer código guest que consulta exceções FP (comum em engines para detectar denormais/divisões) obtém "nenhuma exceção" mesmo quando houve.
3. **Combos inválidos executam como NOP:** decodificar/ignorar silenciosamente diverge do hardware (#UD) e mascara erros de decode; com exceções não-mascaradas, o caminho correto seria sinalizar — hoje nem o ruidoso existe.

## Passo a passo de implementação

1. **`x87.rs` — `st()`:** leitura de tag vazio → gravar/retornar o QNaN indefinido e setar IE+SF no status; opcionalmente devolver condição de erro para o executor gerar `StepResult::Raise` quando IE não estiver mascarado no CW (caminho de `Raise` já existe — ver ACHADO-007).
2. **`x87.rs` — flags de exceção:** instrumentar as operações aritméticas para setar os bits conforme o SDM: IE (inválido/stack fault/NaN em operação), ZE (divisão por zero x87), OE/UE (over/underflow), PE (precisão) — no mínimo IE e ZE, que dominam o diagnóstico.
3. **`decode.rs` — política para combos inválidos:** trocar `_ => X87::Nop` por `DecodeError::Unknown` nos pontos `475-493, 820, 865` (falha ruidosa → `StepResult::Unimplemented`, mesmo tratamento de opcode desconhecido); avaliar exceção por combo se algum jogo disparar (ver Riscos).
4. **Testes:** novo `crates/emu-cpu/tests/x87_stack_fault.rs`: fadd/fmul com registrador vazio → resultado QNaN + IE|SF no FNSTSW; fdiv por zero → ZE; decode de combo inválido (ex. formas DB/DF não alocadas) → `Err(Unknown)`.

## Dependências

- ACHADO-004 (classes de NaN coerentes — o QNaN indefinido deve classificar como NaN no FCOM/FXAM).
- ACHADO-005 (integer indefinite do FIST compartilha o conceito de "exceção mascarada → valor indefinido").
- ACHADO-007 (o caminho `Raise` para #MF quando exceção não-mascarada precisa de destino no SEH).

## Critérios de aceite

- `cargo test -p emu-cpu --test x87_stack_fault` passa.
- FNSTSW após `fadd st(0), st(7 vazio)` tem IE|SF setados e ST(0) = QNaN (não 0.0).
- Decode de combo x87 inválido devolve `DecodeError::Unknown` (→ `StepResult::Unimplemented`), não `X87::Nop`.
- `cargo test -p emu-cpu` completo sem regressão; `EMU_JIT_VERIFY=1` mantém 0 divergências.

## Como testar

- Novo teste `crates/emu-cpu/tests/x87_stack_fault.rs` no padrão do projeto: montar bytes D8-DF, setar tags do `Fpu` para vazio, executar e checar status/resultados (estilo dos testes x87 arith/compare existentes).
- Diferencial: `MDG_JIT_EXEC=1 cargo test -p emu-cpu --test differential`.
- Cenário de jogo: rodada headless dos 4 títulos em modo verify procurando `Unimplemented` de combos x87 (mede o risco da mudança de política NOP→Unknown antes de fechá-la).

## Riscos e armadilhas

- **NOP→Unknown pode matar jogos:** se algum título executar (por path errado ou padding) um combo hoje-NOP, a mudança vira `exit 3` — medir primeiro com os 4 jogos (script de disassembly das seções `.text`); para combos comprovados como "padding de binários reais", considerar `Nop` explícito documentado em vez de `Unknown`.
- **Setar bits de exceção muda código que testa FNSTSW:** idiomas que já usam C0-C3 continuam; novos bits (IE etc.) podem ativar ramos adormecidos — rodar verify dos jogos.
- **Tag word vs `regs`:** o `Fpu` já tem `tags`; não confundir TOP (topo da pilha) com índice físico ao marcar vazio.
- **Performance:** checar tag por acesso a `st()` está no caminho quente do x87 — custo pequeno mas não zero; o JIT executa x87 com o mesmo modelo, medir no modo verify.

## Referências

- Intel SDM Vol 1 §8.6.8 (stack overflow/underflow — invalid operation, QNaN indefinido).
- Intel SDM Vol 2 (x87 instruction set; exception flags IE/DE/ZE/OE/UE/PE/SF/ES do status word; #UD para combos inválidos).
- MSDN CRT — `_clear87/_statusfp` (leitura das flags de exceção FP).

## Fontes internas

- CPU-13 (investigador-cpu.md).
- Vereditos: critico-cpu-jit.md — CPU-13 CONFIRMADO (rg status em x87.rs: únicas escritas são C0/C1/C2/C3 em 288-296, 355-363; Nops em decode.rs:493,820,865 exatos).
