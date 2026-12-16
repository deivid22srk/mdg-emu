# ACHADO-017: Performance do JIT — regsync por despacho com 14 stores libm, tráfego de load/store do array de registradores por operando, blocos ≤64 B, mapa host-PC→eip ausente, libm por chunk (custos do intérprete como contexto)

**Categoria:** CPU-JIT · **Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** M
**Áreas de impacto:** performance
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

O custo de um DBT concentra-se em três frentes: (a) **fronteira interpilada↔host** (sincronização de estado por despacho), (b) **custo por acesso à memória** (endereçamento + guarda de fault), (c) **granularidade de blocos** (quantos despachos por segundo). Técnicas padrão: TLB softmmu para dispensar guarda por acesso (QEMU TCG), mapeamento host-PC→estado guest construído na compilação (guard elision), blocos maiores + encadeamento. O STATE do mdg-emu é um array de 132 slots `u32` (`REGARRAY_LEN`, `jit.rs:417-444`: GPRs/eip/eflags, metadados de flags, FPU x87, marcadores de cadeia, XMM/MMX, MXCSR, ponteiros libm, contadores).

**Correção obrigatória ao custo de guarda de fault (JIT-09 corrigido):** a guarda é **1 insn host** (`movz w17, #packed`), **não 2**. O relatório original citou o doc comment defasado do próprio arquivo (`block.rs:2979` — "Custo: 2 instruções de host (`movz` + `str`)"); o código emissor real termina em `asm.mov_imm_w(X17, packed)` (`block.rs:2999-3005`, com o comentário "o valor empacotado NÃO vai mais ao slot 13 (eram 2 insns por acesso)"). `STATUS.md:350-351` confirma: "guarda de fault removido experimentalmente = 8,51 s (neutro — **já é 1 `movz`**)". A economia da oportunidade "mapa host-PC→(delta,count)" é, portanto, **1 insn por acesso** (não 2) — segue valiosa pelo mix `[memmix]` (milhões de acessos por 1B), mas menor que a estimativa antiga.

## Estado atual no código

1. **Regsync por despacho:** `regs_to_array` escreve os 23 slots que precisam começar em 0 + 8 GPRs + MXCSR + **14 stores de endereços libm a cada despacho** (`jit.rs:3562-3617`; o próprio código comenta "14 stores por despacho são desprezíveis" — a auditoria trata como oportunidade porque os endereços são constantes do processo); `array_to_regs` de volta (`jit.rs:3638-3662`). Custo amostrado em `prof_regs_sync_*` (`jit.rs:241-247, 2817-2827, 3037-3047`).
2. **Tráfego do array por operando:** cada operando guest lê/escreve slots do array; o regsync é a face mais visível, mas a regra "estado vivo mora no array" (`block.rs:500-508`, rascunhos NEON mortos entre instruções) significa load/store por operando. O regalloc de GPRs (EAX–EBX em X19–X22 callee-saved) é **seletivo** por bloco (`pre_scan_regalloc`, `block.rs:616-706`; `REGALLOC` `block.rs:7030-7042`, `EMU_REGALLOC=0/1/2` — medido "neutro" no Antz, `STATUS.md:150-153`).
3. **Guarda de fault + spill:** 1 insn (`movz w17`) por acesso (`block.rs:2999-3005`) +, com regalloc, **spill dos GPRs sujos antes de cada guarda** (`emit_spill_alloc` chamado dentro de `emit_fault_guard`, `block.rs:2986-2989`; e no `emit_chain`, `block.rs:3094, 3105, 3128`).
4. **Mapa host-PC→eip ausente:** os fault sites são hoje registrados **por scan do padrão `movz w17` na compilação** (`jit.rs:3437-3443`) e o PC do fault vem do ucontext — a guarda runtime poderia ser dispensada com um mapa construído no compile e consultado só no fault.
5. **EA recalculado por acesso** (caches pequenos de base/índice em X15/X16, formas LDUR/STUR/fold-ADD, `block.rs:6884-6905, 6922-7000`): 2–4 insns por acesso; não há materialização persistente de `host_addr = base + guest` para endereços quentes (a arena é contígua de 4 GiB, `emu-mem/src/lib.rs:16, 36-62`).
6. **Blocos pequenos:** teto de **64 bytes e 64 instruções** por bloco (`block.rs:876` + buffer de 64 bytes copiado pela Machine, `emu-core/src/lib.rs:5362-5375`), média ~1,6–2 instruções/bloco (`jit.rs:95-98`) — muitos despachos, mitigados pelo encadeamento (`CHAIN_LIMIT` 1024 insns/cadeia, `block.rs:517-525`).
7. **Metadados de flags por setter:** até 5 stores (OPA/OPB/RES/KIND/FLAG_SIZE) por instrução que mexe em flags, com DCE por lookahead (`block.rs:883-895`) reduzindo o pior caso.
8. **Contexto — custos do intérprete (CPU-21):** dispatch por match único (`decode.rs:2548-3206` + `interp.rs:355-1054`), fetch de 15 bytes por step (`interp.rs:3054-3055`), REP inline sem ceder budget (`interp.rs:2916-2987`), `exec_string` com 1 acesso por unidade (`interp.rs:2991-3005`); sem alocação no caminho quente (`Insn` é `Copy`). O modo verify/diagnóstico é ~10× mais lento que o JIT (números dinâmicos NÃO VERIFICADOS nos relatórios) — o intérprete é a referência de fallback, e o STATUS mede JIT ~50 s vs intérprete ~56 s/200M em workload comparável (`STATUS.md:350-351`).

## O que está errado / faltando e por quê

Nada é incorreto — é um **inventário de custo** com oportunidades concretas (o próprio `STATUS.md:152-153` lista "reduzir o custo por acesso à memória" como próximo passo):

- **Libm por despacho** (14 stores) → por chunk/probe (constantes do processo).
- **Guarda runtime** → mapa host-PC→(delta,count) construído no compile (`jit.rs:3437-3443` já coleta os sites), dispensando o `movz` por acesso (1 insn × cada acesso; economia menor que a estimada antes da correção do JIT-09).
- **Blocos de 64 bytes** → teto artificial (buffer da `Machine`); 128/256 bytes reduziria despachos (o encadeamento paga SETUP nos misses).
- **Sem mapa host-PC→eip persistente:** o resume por fault e o diagnóstico LABS dependem de scan/busca binária em runtime.
- **Intérprete (contexto):** bulk memcpy em `rep movs` alinhado e cache de decode por PC são os pontos baratos (CPU-21) — relevantes só nos modos sem JIT (verify).

## Passo a passo de implementação

1. **Libm por chunk:** gravar os 14 endereços no prólogo do chunk (ou uma tabela do chunk) uma vez; o código gerado lê do prólogo, não do regsync. Remover as 14 stores de `regs_to_array`.
2. **Mapa host-PC→(delta,count):** construir na compilação a partir do scan já existente (`jit.rs:3437-3443`); no fault, lookup direto pelo PC do ucontext; remover o `movz w17` do `emit_fault_guard` (manter `emit_spill_alloc` para o precise resume). Validar o padrão no fault (ACHADO-015 adiciona a checagem de `si_addr`).
3. **Blocos maiores:** elevar o teto para 128/256 bytes (buffer da `Machine` + `block.rs:876`); medir com A/B por env antes de tornar default (impacto em cache-hit e no custo de invalidação por época — interage com ACHADO-012/013).
4. **Instrumentar antes de cada passo:** `prof_regs_sync_*` já mede o item 1; `EMU_PROF`/`EMU_MEMCNT`/LABS medem acessos; usar o `[memmix]` existente para estimar ganhos do item 2.
5. **Intérprete (contexto, baixa prioridade):** bulk memcpy em `rep movs` alinhado; cache do último bloco decodificado por PC (CPU-21).

## Dependências

- ACHADO-015 (validação de `si_addr` + opcode de site) deve anteceder/companhar o item 2: sem a guarda runtime, o PC do fault vira a única chave — um fault interno deixaria de ter "padrão inequívoco" no scan.
- ACHADO-013 (evicção): blocos maiores mudam a contagem para o teto de 400k.
- `EMU_REGALLOC` (A/B existente) para medir interação do item 2 com o spill por guarda.

## Critérios de aceite

- `cargo test -p emu-cpu-jit` verde, incl. `tests/resume.rs` (precise resume sem a guarda runtime deve continuar exato) e `tests/chain_patch.rs`.
- Bench A/B documentado (padrão das notas de perf do repo, ex. `out/perf4-*`): tempo por 100M instruções no workload atual antes/depois de cada item, com `EMU_PROF` para não trocar custo por re-tradução.
- `regs_to_array` sem as 14 stores libm (contagem de stores no prólogo via `prof_regs_sync` ou inspeção).
- Guarda de fault: zero `movz w17` de guarda nos blocos novos com o mapa ativo, e resume ainda correto nos testes de fault.

## Como testar

- `cargo test -p emu-cpu-jit` (suites completas) e `cargo test -p emu-cpu-jit --test differential` com `MDG_JIT_EXEC=1`.
- Run A/B: `EMU_REGALLOC=1` × `EMU_REGALLOC=0` com e sem mapa host-PC, `EMU_BUDGET` fixando instruções, `EMU_PROF`/`EMU_BLOCKHIST` para contagens.
- `EMU_JIT_VERIFY=1` após cada passo (nenhuma mudança de semântica deve divergir); verify escopado (`EMU_JIT_VERIFY_NOSKIP_SNAP=1`) para cobrir cadeias com escrita.
- Bench em device (padrão `jit-arm.yml`) para validar ganho real no Android.

## Riscos e armadilhas

- **Precise resume é o risco central do item 2:** o `movz w17` hoje marca o site de forma inequívoca no scan e serve de fallback; substituí-lo exige que o mapa seja completo (todo acesso à memória) e que o `si_addr` valide o fault (ACHADO-015) — caso contrário, fault interno vira resume errado.
- **Blocos maiores pioram invalidação:** mais código por bloco = mais recompilação por descarte de época (ACHADO-012/013); medir antes de mudar o default.
- **14 stores "desprezíveis":** o comentário do código discorda da auditoria; a mudança é barata mas o ganho pode ser pequeno — medir antes de priorizar sobre o item 2.
- **Não traduzir por traduzir:** as não-traduzidas reais (ACHADO-016) devem ser priorizadas por `EMU_OPSTATS`, não por lista estática.

## Referências

- QEMU TCG softmmu TLB — elisão de guarda por acesso (referência do item 2).
- ARM IHI 0059 (AAPCS) — X19–X22 callee-saved (fundamento do regalloc).
- `STATUS.md:150-153` — "próximo passo p/ 60 FPS sustentado: reduzir o custo do código gerado por acesso à memória"; `STATUS.md:350-351` — guarda já é 1 `movz`, CHAIN_LIMIT não limita (~194 insns/despacho).

## Fontes internas

- `/home/z/my-project/analysis/investigador-jit.md` ACHADO-JIT-09 (Média) — custos 1–5 e oportunidades.
- `/home/z/my-project/analysis/critico-cpu-jit.md` — JIT-09 **PARCIAL → corrigido**: guarda = 1 insn hoje (`block.rs:2999-3005`; doc comment `block.rs:2979` defasado); 14 stores libm `3611-3615`; 23 slots zerados `3568-3594`; blocos 64 B `lib.rs:5364`/`block.rs:876`; CHAIN_LIMIT `517-525`.
- `/home/z/my-project/analysis/rodada-02-investigador.md` Parte A — correção JIT-09 consolidada ("Custo real: 1 `movz` por acesso + spill do regalloc").
- `/home/z/my-project/analysis/critico-rodada2-final.md` — JIT-09 correção ACEITA (STATUS.md:350-351 com a frase exata); item k do sweep confirma coerência STATUS × JIT-09/CPU-21.
- `/home/z/my-project/analysis/investigador-cpu.md` ACHADO-CPU-21 (contexto do intérprete, Severidade Baixa).
