# ACHADO-013: Evicção do cache de blocos = reset total aos 400 mil blocos; descarte por época não poda blocks/fault_sites

**Categoria:** CPU-JIT · **Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** M
**Áreas de impacto:** performance / robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

DBTs com cache de blocos precisam de uma política de evicção quando o teto de blocos vivos é atingido. As práticas padrão evitam o "flush total": QEMU invalida por página física sob demanda; DynamoRIO usa flush por região/categoria de código. Um reset total é simples e seguro, mas concentra o custo num único instante — em device (Android), recompilar tudo que era quente no frame seguinte produz um hitch de dezenas/centenas de ms. Outra parte do desenho comum é **podar a contabilidade auxiliar** (sites de fault, faixas de blocos) junto com o descarte dos blocos.

## Estado atual no código

- **Teto de 400 mil blocos:** `const MAX_BLOCKS: usize = 400_000;` (`jit.rs:531-537`, com o comentário "Ao atingir o teto, o cache é invalidado (os chunks são liberados e os blocos recompilados sob demanda) — mantém a memória limitada com custo só de recompilação").
- **Reset total ao cruzar o teto:** `try_run_inner` chama `self.invalidate()` **antes** do próximo despacho (`jit.rs:2619-2624`: `if self.blocks.len() >= MAX_BLOCKS { self.invalidate(); }`). O `invalidate()` completo (`jit.rs:2509-2544`) limpa `fault_sites`, `fault_blocks`, a tabela de 512k slots (`CACHE_SLOTS = 524288`, `jit.rs:543-545`), o cache negativo `dead`, os patches x87 e desmapeia todos os chunks.
- **Descarte por época não poda:** quando um bloco diverge da época da página, o código só faz `unpatch_links_to` + `self.table[s] = CACHE_EMPTY` (`jit.rs:2674-2682`) — a entrada de `self.blocks` (e o par em `fault_blocks`/`fault_sites` que o bloco gerou) **permanece**; os chunks só são liberados no `invalidate`/`Drop`. Cada descarte por época consome um slot de contabilidade permanente.
- **Média de instruções por bloco:** ~1,6–2 (`jit.rs:95-98` — "~1,6 instrução por bloco" justificando os chunks de 1 MiB; `STATUS.md:10-12` registra o histórico de ~2,7 GB de RSS sem teto e ~57 MB com teto de 400k).
- **Cache negativo `dead` zerado no reset:** `jit.rs:2519-2521` (`for v in self.dead.iter_mut() { *v = u32::MAX; }`) — loops com fallback pagam re-tradução de novo até reconstruir o cache negativo, somando-se ao hitch (ACHADO-JIT-12).
- **Sem política por custo/idade:** não há LRU/LFU nem invalidação parcial por página; o único sinal de "quente" disponível é o histograma `EMU_BLOCKHIST` (PGO `EMU_BLOCKHIST_HOT`, `jit.rs:1700-1747`).

## O que está errado / faltando e por quê

1. **Custo concentrado:** cruzar o teto desmapeia **todos** os chunks e limpa tabela/dead/links; o frame seguinte recompila tudo que era quente — hitch de recompilação em massa num aparelho Android. Não há política de evicção por geração/custo nem reset escalonado.
2. **Contabilidade sem poda:** o descarte por época remove só a entrada da tabela; `blocks`, `fault_blocks`, `fault_sites` e o total de `labs_addr_total` não são podados. Com SMC frequente (o cenário do ACHADO-012), os descartes por época antecipam o teto de 400k mesmo com poucos blocos realmente vivos — o reset total dispara antes da hora.
3. **`dead` perdido no reset:** o cache negativo reconstrói do zero, encarecendo os loops com instruções não traduzíveis logo após cada flush.

## Passo a passo de implementação

1. **Poda no descarte por época:** ao fazer `table[s] = CACHE_EMPTY`, remover/compactar a entrada de `self.blocks` correspondente e filtrar `fault_blocks`/`fault_sites` por faixa do bloco descartado (os registros já guardam `(start, end, eip)` — filtro por range é direto). Manter `fault_sites_sorted` atualizado.
2. **Evicção parcial por geração:** ao atingir o teto, em vez de `invalidate()` total, descartar a metade menos quente usando o histograma já existente (`EMU_BLOCKHIST`/contadores por bloco) ou por idade (geração de compilação em um byte do `Compiled`); desmapear só os chunks cujos blocos morreram (o bump allocator precisa de free-list por chunk ou compactação por chunk vazio).
3. **Alternativa mais simples (primeiro passo):** reset escalonado — invalidar N chunks por despacho até completar, espalhando o hitch por vários frames (nenhum ponteiro de código em uso entre despachos: a janela já existe, o `invalidate` atual é chamado entre blocos).
4. **Preservar o `dead`** na evicção parcial (a chave `(page_epoch<<1)|has_fpu` continua válida para os blocos não descartados) e reconstruí-lo seletivamente no escalonado.
5. **Instrumentar:** contadores de `invalidate_total` vs `descartes_epoca` vs blocos vivos reais, publicados junto ao `EMU_PROF`.

## Dependências

- ACHADO-012 (SMC): invalidação adicional por faixa escrita aumenta descartes por época — a poda do item 1 é pré-requisito para não antecipar o teto artificialmente.
- ACHADO-018: `Drop for Jit` → `invalidate` (`jit.rs:3501-3505`) compartilha o mesmo código de limpeza — manter o invariante de que qualquer política nova também é segura no Drop.

## Critérios de aceite

- `cargo test -p emu-cpu-jit` verde, incluindo `tests/resolve_patch.rs` e `tests/chain_patch.rs` (descartes precisam continuar despatchando links).
- Teste novo: bloco descartado por época não conta mais em `blocks.len()` (poda), e `fault_sites` não contém registros da faixa do bloco descartado.
- Teste novo: simular `MAX_BLOCKS` baixo (const ou cfg de teste) e verificar que a evicção parcial/escalonada não deixa ponteiro de código vivo em uso (todos os links remendados desfeitos).
- Rodada de jogo com `EMU_PROF`/`EMU_BLOCKHIST`: número de recompilações por despacho após o teto distribuído (sem pico único) e `dead` não zerado na evicção parcial.

## Como testar

- `cargo test -p emu-cpu-jit` (suites de encadeamento/remendo).
- Bench de hitch: com `EMU_BUDGET` limitando instruções, forçar o teto com um cfg de teste e medir o tempo por despacho antes/depois (o histograma `EMU_BLOCKHIST_HOT` mostra o perfil estável entre runs — o que era quente continua).
- Verificação de corretude em runtime com `EMU_JIT_VERIFY=1` numa rodada curta pós-evicção (nada deve divergir: evicção só pode custar re-tradução, nunca semântica).

## Riscos e armadilhas

- **Free-list por chunk** introduz fragmentação e ponteiros dangle se um chunk com blocos vivos for liberado por engano — começar pela poda de contabilidade (item 1), que é isolada, antes de qualquer evicção parcial.
- **Remendos pendentes:** um `b` remendado apontando para bloco evictado sem `unpatch_links_to` executa código desmapeado — o caminho por época já demonstra a ordem correta (unpatch antes de descartar).
- **Histograma como política:** `EMU_BLOCKHIST` é diagnóstico, não contabilidade de runtime; se for usado para LRU, precisa virar contador por bloco com custo O(1) por execução (ou amostrado).
- **`dead` preservado incorretamente:** a chave inclui época e variante FPU; ao podar por geração, garantir que entradas `dead` de blocos ainda vivos não sejam re-traduzidas sem necessidade (ou aceitar re-tradução, que é correta por construção).

## Referências

- QEMU: flush por página física (`tb_invalidate_phys_page_range`) e flushes parciais.
- DynamoRIO: region-based flush — prática padrão para evitar reset total.
- Métrica local: `STATUS.md:10-12` (teto de 400k introduzido para conter RSS; pico ~57 MB em 400M instruções).

## Fontes internas

- `/home/z/my-project/analysis/investigador-jit.md` ACHADO-JIT-02 (Média) e ACHADO-JIT-12 (Baixa, custo composto do reset).
- `/home/z/my-project/analysis/critico-cpu-jit.md` — JIT-02 CONFIRMADO (`jit.rs:531-537`, `2622-2624`, `2509-2544`, `2678-2681`); JIT-12 CONFIRMADO (`84-92`, `2688-2693`, `2519-2521`).
- `/home/z/my-project/analysis/critico-rodada2-final.md` — conferência STATUS.md × CPU-21/JIT-09 (teto e ~194 insns/despacho).
