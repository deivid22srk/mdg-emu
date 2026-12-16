# ACHADO-004: x87 NaN: FCOM/FTST/FCOMI/FXAM divergem do hardware (quebra _isnan do MSVC) e CompareInt ignora o campo unord (FUCOMI não conectado)

**Categoria:** CPU · **Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** P (pequeno)
**Áreas de impacto:** compatibilidade / robustez
**Veredito do Crítico:** CONFIRMADO (Rodada 1, re-verificado nas Rodadas 2–4; CPU-07 teve a redação da tabela corrigida na Rodada 3 após ping-pong R1/R2)

## Contexto técnico

Intel SDM Vol 1, Table 8-1 (FCOM/FUCOM/FTST): **unordered ⇒ C3=C2=C0=1** (visto via FNSTSW: ZF=PF=CF=1). É exatamente o padrão que o idioma clássico do CRT MSVC testa: `_isnan` usa a máscara `(sw & (_SW_C0|_SW_C2|_SW_C3)) == (_SW_C0|_SW_C2|_SW_C3)` (0x4500) sobre o FNSTSW.

Intel SDM Vol 1, Table 8-6 (FXAM): **NaN ⇒ C3=0, C2=0, C0=1**; **infinito ⇒ C3=0, C2=1, C0=1** (classes restantes: zero, vazio, denormal, normal — com C1 = sinal). FXAM deve classificar a pilha completa, inclusive tag vazio e denormal.

FCOMI/FUCOMI escrevem ZF/PF/CF diretamente no EFLAGS: unordered ⇒ ZF=PF=CF=1. A diferença entre FCOMI e FUCOMI é a sinalização de invalid-operation: **só a variante FU** (unordered) suprime o #IA — por isso o decode já carrega um campo `unord` que o executor ignora.

Nota de processo (Rodada 3): a R2 "corrigiu" o achado trocando unordered por infinito (erro); a R3 reverteu para o correto e a crítica da R3 aceitou: unordered no FCOM = C0=C2=C3=1 (Tab. 8-1); infinito no FXAM = C3=0,C2=1,C0=1 (Tab. 8-6) — que é exatamente o valor que o emulador dá a NaN no FXAM (errado).

## Estado atual no código

- **`compare_values`** (`crates/emu-cpu/src/x87.rs:316-335`): NaN → `set_cc(false, true, true)` ⇒ **C0=1, C2=1, C3=0**. A assinatura é `set_cc(&mut self, c3, c2, c0)` (`x87.rs:287`). Hardware: unordered ⇒ C3=C2=C0=1.
- **FTST** (`x87.rs:338-347`, `test`): NaN cai no ramo `else` ⇒ "maior que 0" (C0=C2=C3=0); hardware: unordered.
- **FCOMI** (`crates/emu-cpu/src/interp.rs:2726-2741`, `X87::CompareInt`): `fpu.compare(i)` devolve `Ordering::Less` para NaN (`x87.rs:319`) ⇒ CF=1, ZF=0, PF=0; hardware: ZF=PF=CF=1.
- **FXAM** (`x87.rs:368-380`, `examine`; NaN em `370-371`): NaN ⇒ **(C3=0, C2=1, C0=1)** — o padrão de **infinito** no hardware; NaN real seria (C3=0, C2=0, C0=1). Não classifica vazio/denormal nem seta C1 (sinal).
- **Campo `unord` morto (CPU-26):** `interp.rs:2726` casa `X87::CompareInt { i, pop, .. }` e descarta o campo `unord` (definido em `x87.rs:86`; decode seta true/false em `decode.rs:834-864`) — FUCOMI/FUCOMIP não estão implementados de fato; NaN → CF=1/ZF=0/PF=0 (hardware: ZF=PF=CF=1).

## O que está errado / faltando e por quê

A máscara do `_isnan` do MSVC é `(C0|C2|C3) == (C0|C2|C3)` (0x4500). Com **C3=0** na comparação de NaN, `_isnan()` retorna falso para NaN — NaNs propagam para física/render onde o Windows real os abateria. O idioma do Madagascar `fucompp; fnstsw; test ah,0x44; jnp` ainda funciona por sorte (PF seta), mas `jp`/`jz` sobre o mesmo idioma divergem. No FXAM, o emulador devolve a classe de infinito para NaN — código que usa FXAM para despacho de classe (comum em CRT/matheus libs) pega o caminho errado. No FCOMI, unordered vira "menor que". Por fim, `unord` é um campo morto: FCOMI e FUCOMI executam idênticos, o que esconde que a sinalização de #IA por unordered nunca foi conectada (importante quando os bits de exceção do status forem implementados — ACHADO-008).

## Passo a passo de implementação

1. **`x87.rs` — `compare_values`:** retorno dedicado (`Unordered`); NaN ⇒ C0=C2=C3=1 (Tab. 8-1).
2. **`x87.rs` — `test` (FTST):** NaN ⇒ unordered (não "maior que 0").
3. **`interp.rs` — `X87::CompareInt`:** unordered ⇒ ZF=PF=CF=1 no EFLAGS; **conectar o campo `unord`**: só FUCOMI/FUCOMIP suprimem a sinalização de #IA; FCOMI com NaN sinaliza IE quando não mascarado (depende de ACHADO-008).
4. **`x87.rs` — `examine` (FXAM):** classificação completa pela Tab. 8-6 (C1 = sinal; classes NaN/infinito/zero/vazio/denormal/normal — NaN = C3=0,C2=0,C0=1; infinito = C3=0,C2=1,C0=1), usando o campo `tags` do `Fpu` para vazio.
5. **Testes:** novo `crates/emu-cpu/tests/x87_nan.rs` (fcom/fucomi/ftst/fxam/fcomi com NaN) + estender os testes existentes de x87 compare (`tests/` x87 arith/compare/transc citados no §1.1 da fonte).

## Dependências

- ACHADO-008 (bits de exceção do status: a sinalização de #IA por FCOMI/unordered e o QNaN de leitura dependem dela; a correção de flags pode vir antes).
- ACHADO-005 (modelo interno f64 — não bloqueia este achado; NaN de f64 é suficiente).

## Critérios de aceite

- `cargo test -p emu-cpu --test x87_nan` passa.
- Teste sintético: `fcom` com NaN → FNSTSW tem `0x4500` completo (C0|C2|C3); `fcomi` com NaN → EFLAGS com ZF=PF=CF=1; `fxam` com NaN → C3=0,C2=0,C0=1 e com infinito → C3=0,C2=1,C0=1.
- `cargo test -p emu-cpu` completo sem regressão; `EMU_JIT_VERIFY=1` mantém 0 divergências (o JIT compara a FPU campo a campo — `fpu_eq`, `lib.rs:42-49`).

## Como testar

- Novo teste `crates/emu-cpu/tests/x87_nan.rs` no padrão do projeto: carregar NaN via `fld`, executar fcom/ftst/fxam/fcomi, checar os CC do status/EFLAGS — estilo dos testes existentes de x87 compare (`crates/emu-cpu/tests/`).
- Diferencial: `MDG_JIT_EXEC=1 cargo test -p emu-cpu --test differential`.
- Cenário de jogo: snippet guest com o idioma `_isnan` do CRT (`fnstsw ax; test ah,0x45; jz/jp`) devolvendo o resultado correto para NaN e para valores finitos.

## Riscos e armadilhas

- **`set_cc` tem ordem invertida de parâmetros (c3,c2,c0)** (`x87.rs:287`) — a origem clássica deste bug; escrever o novo código com teste que fixe a ordem.
- **Código que "funciona por sorte":** o idioma `test ah,0x44; jnp` (Madagascar) continua funcionando; garantir que a correção não o quebre (PF=1 em unordered mantém `jnp` não-tomado? não — com ZF=PF=CF=1 o `jp` passa a ser tomado corretamente; rodar o cenário do jogo).
- **JIT:** o JIT executa x87 via intérprete/campos compartilhados; mudanças em `compare`/`compare_values` aparecem no verify — rodar `EMU_JIT_VERIFY=1` na mesma passada.

## Referências

- Intel SDM Vol 1 — Table 8-1 (FCOM/FUCOM/FTST conditions); Table 8-6 / descrição FXAM (C0/C1/C2/C3 por classe).
- Intel SDM Vol 2A — FCOMI/FUCOMI/FUCOMIP (ZF/PF/CF e sinalização de #IA).
- CRT MSVC — `_isnan` (máscara `_SW_C0|_SW_C2|_SW_C3` = 0x4500 sobre FNSTSW).

## Fontes internas

- CPU-07 (investigador-cpu.md; correção de tabela na Rodada 3 — rodada-03-investigador.md Parte A); CPU-26 (rodada-02-investigador.md, Parte B.3).
- Vereditos: critico-cpu-jit.md — CPU-07 CONFIRMADO (com ressalva FXAM corrigida na R3); critico-rodada3-final.md — CPU-07 ACEITA.
