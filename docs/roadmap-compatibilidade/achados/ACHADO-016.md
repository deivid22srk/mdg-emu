# ACHADO-016: Manutenção do JIT — inventário real de instruções não traduzidas; docs desatualizados (STATUS.md lista fallbacks já implementados; tests/resume.rs afirma que ALU com memória não é traduzida; buraco documentado de sahf) e variantes mortas no decoder do intérprete

**Categoria:** CPU-JIT · **Severidade:** Baixa · **Prioridade:** P3 · **Esforço estimado:** P
**Áreas de impacto:** robustez / manutenção
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

Em DBT, o conjunto de instruções que **cai no interpretador** (fallback) define o custo de despacho extra e a superfície de cache negativo. Documentação desatualizada sobre esse conjunto tem dois custos: (a) contribuidores "implementam" o que já está implementado; (b) raciocínios de correção (ex.: precise resume) partem de premissas falsas escritas em doc comments. A semântica das instruções citadas é a do Intel SDM Vol. 2 (opcodes 0F: rol/ror A0-A1/A8-A9... na prática `0F 90+` setcc-class, C8-CF bswap, B0-B1 cmpxchg, C0-C1 xadd, A4/A5 shld, AC/AD shrd, A3/AB/B3/BB bt, BC/BD bsf/bsr, A6/A7/AE/A9-classes não usadas aqui) e AArch64 ARM para os equivalentes naturais (REV/RBIT, EXTR, SBFX).

## Estado atual no código

**Inventário REAL de não-traduzidas** (refusal central `supported()`, `block.rs:2496-2648`, com `_ => false` em `block.rs:2647`; qualquer recusa termina o bloco em `block.rs:1454-1456` e cria cache negativo — `jit.rs:2688-2693`, chave `(page_epoch<<1)|has_fpu`):

- **Inteiras presentes no decoder, ausentes em `block.rs`** (busca global confirmada): `Rol`/`Ror` (`decode.rs:131,135`), `Shld`/`Shrd` (`decode.rs:183,189`), `BitTest` (bt/bts/btr/btc, `decode.rs:196`), `BitScan` (bsf/bsr, `decode.rs:203`), `Cmpxchg`/`Xadd`/`Cmpxchg8b` (`decode.rs:209-213`), `Bswap` (`decode.rs:216`), `PopRm` (`decode.rs:66-70`, com doc explícito "O JIT não traduz (cai para o interpretador)" — idioma de teardown SEH do Delphi), `Enter` (`decode.rs:245`), `Int` (`decode.rs:218` — correto: syscalls/HLE precisam da `Machine`).
- **Limites de forma dentro das traduzidas:** `mov` mem→mem proibido (`block.rs:2570`); `lea` só DS/FS (`block.rs:2572`); `imul` só forma 2/3-operandos com destino registrador (`block.rs:2630-2633`; a de 1 operando tem braço próprio `block.rs:1415-1431`); `jcc` por `PF` (jp/jnp) e `be/a` sobre `add` não decididos nativamente (`block.rs:2407, 2418`); `inc/dec` seguidos de condições com CF dependem de commit/materialização (`block.rs:2452-2455`); memória SSE só DS/FS (`sse_mem_ok`, `block.rs:2709-2711`).
- **SSE não traduzidas:** `LoadDqa`/`StoreDqa` (movdqa/movdqu), `ThreeDNow`, `Fxsave`/`Fxrstor`, `Prefetch`, `Clflush`, `Other` → `false` (`block.rs:2779` e `block.rs:2810-2811` — o comentário registra que aceitar seria `unreachable!()` "variante Sse aceita sem codegen").

**Correção obrigatória ao inventário antigo — HOJE SÃO TRADUZIDAS (não são fallbacks):**

- `div`/`idiv` **nativos** (braços em `block.rs:1432-1451`, emissores `emit_div`/`emit_idiv`/`emit_mul`/`emit_imul1` em `block.rs:4030-4196`);
- x87 **integralmente**, inclusive transcendentais via libm: `fn x87_supported(_x: &X87) -> bool { true }` (`block.rs:2676-2678`; `emit_libm_call`, `block.rs:3407`);
- shift por **CL** aceito: `ShiftCount::One | ShiftCount::Imm(_) | ShiftCount::Cl` (`block.rs:2625-2628`, emissão por `%cl` em `block.rs:4497-4501`).

**Docs desatualizados (drift):**

1. `STATUS.md:143` — "fallback residual ~0,5M (x87 transcendental `fsin/fcos`, mul/div, shift por CL)": os commits `8f88ece` (transcendentais via libm), `707357f` (IDIV nativo) e `35d59f3` (shift por CL nativo), todos 2026-12-11, **antecedem** a atualização do STATUS em `d50e34f` (2026-12-13) — o texto lista como fallback o que o código atual traduz (JIT-06).
2. `tests/resume.rs:14-19` — "O JIT nunca traduz ALU com operando de memória (`supported` exige reg/imm nos dois operandos)": **falso** hoje; `alu_ok` aceita um operando de memória (`block.rs:2517-2528`) e o design de metadados foi ajustado para isso (`block.rs:2482-2490`). Quem raciocinar sobre faults com esse comentário chega a conclusões erradas.
3. **Doc interno do próprio `supported()` também defasado** (Omissão 7 do Crítico R1): o comentário de `block.rs:2492` diz shifts "não por %cl" enquanto o código aceita `ShiftCount::Cl` (`2625-2628`) — drift dentro do mesmo arquivo.
4. **JIT-07 — buraco de `sahf` contradiz a mitigação existente:** `jit.rs:914-919` diz "(O `sahf` tem o mesmo buraco pré-existente e não está na lista — follow-up)", mas `block.rs:1546-1553` seta `entry_eflags = true` para todo bloco contendo `Sahf | Lahf | Pushf(_)` ("o bloco não pode ser alvo de encadeamento") e o resolvedor recusa alvos com `entry_eflags` (`jit.rs:930-939`). Comentário trata o buraco como aberto; o código aponta recusa que cobre o caso. Contradição documental com custo de recusa (perf) como efeito real.

**Variantes mortas no decoder do intérprete (CPU-22):** `Insn::DivZero` (`decode.rs:229`, consumido em `interp.rs:974-980` — nenhum braço produz), `X87::BinaryStRev` (`x87.rs:80`, consumido em `interp.rs:2702-2713`; o JIT trata em `block.rs:3658`), `Sse::LoadDqa/StoreDqa` (`sse.rs:257-266`; o decode produz `Load`/`Store` com prefixo, consumido em `interp.rs:1071-1076`). Mantidas por simetria; risco de divergência interpreter↔JIT se um braço morto for ativado só num lado.

## O que está errado / faltando e por quê

- Nada disso **quebra corretude**: o interpretador é a referência semântica e o cache negativo evita re-tradução por visita. O custo é despacho extra nas não-traduzidas (bswap/bt-class são comuns em codecs — Bink já aparece nos commits; `docs/progress.md:1204-1206` diz 99,7% das instruções dinâmicas no JIT).
- O problema é **drift documental** (STATUS/resume.rs/comentários internos) + **contradição comentário↔código** (sahf): decisões de otimização baseadas no STATUS apontariam trabalho já feito; o comentário de follow-up do sahf sugere um buraco de corretude que (na leitura estática) já está fechado por `entry_eflags`.
- Falta um inventário canônico versionado (lista acima) em vez de listas espalhadas em comentários.

## Passo a passo de implementação

1. **Atualizar `STATUS.md:143`** com o residual real hoje: inteiras `0F` (rol/ror, shld/shrd, bt*/bsf/bsr, cmpxchg/xadd/cmpxchg8b, bswap), `PopRm`, `Enter`, limites de forma (mov mem→mem, lea DS/FS, jcc-PF/be-a-sobre-add, inc/dec-CF), SSE (LoadDqa/StoreDqa, 3DNow, FXSAVE/FXRSTOR, Prefetch, Clflush) — e remover mul/div/shift-CL/transcendentais da lista de fallbacks.
2. **Reescrever o cabeçalho de `tests/resume.rs:14-19`** ("ALU com operando de memória não é traduzida" → o design real: ALU com memória é traduzida com flags antes da escrita).
3. **Corrigir o comentário de `block.rs:2492`** (shifts por CL são aceitos desde `35d59f3`).
4. **Resolver a contradição do sahf:** ou documentar que `entry_eflags` já cobre blocos com `Sahf|Lahf|Pushf` e apagar o comentário de follow-up de `jit.rs:914-919`, ou incluir `KIND_SAHF` na lista do resolvedor — e adicionar teste diferencial de cadeia `X; sahf; Y` com X escrevendo memória.
5. **Variantes mortas (CPU-22):** ou remover `DivZero`/`BinaryStRev`/`LoadDqa`/`StoreDqa` dos enums+consumidores, ou comentar explicitamente "nunca produzido pelo decoder; mantida por simetria" — evitando ativação unilateral.
6. **Criar um inventário canônico** (tabela `Insn` → traduzido/limites) gerado ou revisado por teste, para o STATUS citar em vez de duplicar.

## Dependências

- Nenhuma em código do JIT; itens 1–3 são docs puros. Item 4 (sahf) é docs + teste diferencial opcional.
- Sinergia com ACHADO-017: o inventário alimenta a priorização por histograma dinâmico (`EMU_OPSTATS`) — `bswap`, `bt/bts`, `movdqa/movdqu` (0 ocorrências em produção segundo `block.rs:2741-2743`, mas trivial de mapear em Load/Store) e `shld/shrd` (micro-ops NEON disponíveis) são os candidatos.

## Critérios de aceite

- `cargo test -p emu-cpu-jit` verde.
- `rg "mul/div" STATUS.md` e `rg "shift por CL" STATUS.md` não retornam mais o texto de fallback; `tests/resume.rs` não contém a frase "nunca traduz ALU com operando de memória".
- Teste diferencial novo `sahf` (cadeia `X; sahf; Y` com X escrevendo memória) roda sob `MDG_JIT_EXEC=1` sem divergência — fecha o follow-up documentado.
- Inventário canônico presente na docs do roadmap, com linha/âncora para cada recusa de `supported()`.

## Como testar

- `cargo test -p emu-cpu-jit --test differential` (com `MDG_JIT_EXEC=1` no host AArch64; em host x86 as suítes retornam silenciosamente — cf. ACHADO-017/rodada 2 sobre o gate).
- `cargo test -p emu-cpu` para as variantes mortas (nenhum braço novo de decode deve aparecer).
- `EMU_OPSTATS=1` numa rodada de jogo para priorizar as próximas traduções pelo histograma real.

## Riscos e armadilhas

- **Editar STATUS sem medir:** citar frações novas (ex.: "0,03% em fallback") só com número do histograma, não de memória.
- **Remover variantes mortas** pode quebrar match não-exaustivo em consumidores (`interp.rs`, `block.rs`) — remover enum + braço juntos, com `cargo clippy` (o CI atual não roda lint; cf. RQ-20 da auditoria geral).
- **Teste do sahf em host x86 não roda** (gate `MDG_JIT_EXEC`/`probe_exec_support()`): documentar isso no teste para não dar falsa cobertura em CI x86.

## Referências

- Intel SDM Vol. 2 — semântica dos opcodes `0F` citados (bt/bsf/bsr/cmpxchg/xadd/bswap/shld/shrd/rol/ror).
- ARM ARM (Armv8-A) — equivalentes naturais para futura tradução: REV (bswap), RBIT, EXTR (shld/shrd), SBFX/UBFX (bt-class).

## Fontes internas

- `/home/z/my-project/analysis/investigador-jit.md` ACHADO-JIT-05 (inventário), JIT-06 (docs), JIT-07 (sahf).
- `/home/z/my-project/analysis/critico-cpu-jit.md` — JIT-05 CONFIRMADO (inventário confere integralmente, incl. `x87_supported(_) -> true` `2676-2678`, `ShiftCount::Cl` `2625-2628`, div/idiv nativos `1432-1451`); JIT-06 CONFIRMADO (commits `8f88ece`/`707357f`/`35d59f3` antecedem `d50e34f`; `alu_ok` aceita memória `2517-2528`); JIT-07 CONFIRMADO (contradição comentário↔código); Omissão 7 (doc interno de `supported()` defasado).
- `/home/z/my-project/analysis/investigador-cpu.md` ACHADO-CPU-22 (variantes mortas).
- `/home/z/my-project/analysis/rodada-02-investigador.md` Parte A — correção do inventário (JIT-05) consolidada.
