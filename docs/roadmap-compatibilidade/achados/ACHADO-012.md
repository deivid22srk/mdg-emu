# ACHADO-012: JIT e código auto-modificado — stores geradas pelo JIT não incrementam a época de página e blocos multi-página só revalidam a página de entrada

**Categoria:** CPU-JIT · **Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** M
**Áreas de impacto:** compatibilidade / robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

No x86 real, escritas de memória que atingem código de página já traduzida/executada precisam ser observadas pela execução seguinte (Intel SDM Vol. 3 §11.3, "Self-Modifying Code": o resultado da leitura de instrução reflete a escrita mais recente). Emuladores DBT resolvem isso com invalidação por página: qualquer escrita guest numa página que contenha blocos compilados descarta os blocos (QEMU `tb_invalidate_phys_page_range`; Dolphin `JitBlock::invalidates`).

No AArch64, além da invalidação **lógica**, há a coerência **física** I-cache/D-cache: após escrever bytes que serão executados, é obrigatório `dc cvau` + `ic ivau` + `dsb`/`isb` (ARM ARM B2.7.2 / D8.2). O mdg-emu já faz essa parte corretamente (`flush_icache`, `jit.rs:1632-1652` — verificado positivamente na Rodada 2 com capstone sobre a sequência emitida). O gap documentado aqui é **lógico**: quem sinaliza "página mudou" é o contador de época por página de 4 KiB (`page_write_epoch(addr) = write_epoch[addr/4096]`, `emu-mem/src/lib.rs:169-176`), e os incrementadores desse contador não cobrem todas as escritas guest.

## Estado atual no código

- **Época de página incrementa apenas em dois pontos:** `GuestArena::write` (`emu-mem/src/lib.rs:334-352` — `for e in &mut self.write_epoch[start..end.min(we_len)] { *e = e.wrapping_add(1); }`) e `write_u32_unchecked` (`emu-mem/src/lib.rs:160-167`). Nota do Crítico (Rodada 1, omissão 5): `write_u32_unchecked` é **código morto** (nenhum chamador no repo) e, mesmo se usado, só faz bump da **primeira** página quando o u32 cruza fronteira de 4 KiB.
- **As stores do código gerado escrevem direto em `mem_base` (X1) e não tocam época alguma.** Não há slot de ponteiro de época no array de 132 slots (`jit.rs:417-444`) e nenhuma emissão correspondente em `block.rs`. Verificação do Crítico: `rg "epoch" block.rs` = **0 ocorrências** (o arquivo usa "época" nos comentários) — nenhuma emissão de invalidação existe no codegen.
- **Revalidação por época existe e funciona — mas só para escritas que passam pelo interpretador/HLE:** no cache-hit, `try_run_inner` compara `c.page_epoch == page_epoch` (`jit.rs:2631-2644`, comentário cita o fault em 0x5614e4 como o caso que motivou o fix); o caminho quente `is_cached` tem a mesma checagem de página única (`jit.rs:2498-2506`); o `chain_resolve` valida a época da página do **alvo** lendo direto a tabela do `GuestArena` (`jit.rs:731-740, 943-946`, via `set_epoch_table`, `jit.rs:2119-2122`; ponteiro estável documentado em `emu-mem/src/lib.rs:182-186`).
- **Defesa estática parcial:** `writes_absolute_to_block_page` (`block.rs:3245-...`, chamado em `block.rs:1678-1680`) encerra o bloco quando uma escrita de endereço **absoluto** mira a própria página (ou a seguinte, pois o bloco pode atravessá-la). O comentário em `block.rs:1669-1680` declara explicitamente: "O auto-patch real do jogo passa por `call`/`jmp` …, mas este teste estático cobre o padrão absoluto a custo zero em tempo de execução. **Escritas por registrador/indiretas no código permanecem um risco residual documentado no design.**"
- **Blocos atravessam a fronteira de 4 KiB:** a janela de código é 64 bytes (`let mut code = [0u8; 64]` + `mem.read(eip, &mut code)`, `emu-core/src/lib.rs:5362-5375`) e o tradutor não para na fronteira (`while pos < code.len() && count < 64`, `block.rs:876-880` — não há check de página no laço). Um bloco a ≤64 bytes do fim da página N contém instruções da página N+1.

## O que está errado / faltando e por quê

**Gap A (JIT-01) — escrita via store JIT não invalida nada.** Uma cadeia que contém `mov [eax], ebx` com `eax` apontando para código (padrão de descriptografia de seção `.text`, hooks de runtime, engines com JIT embutido — comum em portais casuais/DRM leves da era D3D8) patcheia a página sem mudar a época. Os blocos daquela página permanecem válidos no cache (`page_epoch` igual) **e** nas cadeias remendadas (a época validada no resolvedor também é igual). Resultado: execução de código obsoleto — comportamento errado do jogo, sem crash do host. O próprio JIT é um escritor de memória guest que não sinaliza a modificação.

**Gap B (JIT-13) — revalidação de página única.** Mesmo para escritas que passam pelo interpretador (que **são** rastreadas), a checagem só olha a época da página do EIP de entrada. Um bloco compilado a partir de `eip ∈ N` com instruções de N+1 continua executando a tradução antiga das instruções que moram em N+1 depois de um write guest em N+1 — o mesmo tipo de bug que a época já resolveu dentro de uma página (fault em 0x5614e4, comentário de `jit.rs:2636-2638`). O mesmo gap vale para o alvo de cadeia que cruza fronteira (o `chain_resolve` também valida uma página só).

Os dois gaps se combinam: a defesa estática do Gap A cobre escritas **absolutas** na página do bloco (inclusive a seguinte), mas nada cobre escritas **indiretas** em qualquer página nem escritas rastreadas na **segunda** página do bloco.

## Passo a passo de implementação

1. **Guardar a cobertura de páginas no bloco compilado:** no `compile`, registrar no `Compiled` o `min_eip`/`max_eip` das instruções traduzidas (ou a lista de páginas 4 KiB cobertas pela janela de 64 B — no máximo 2 páginas). Campo novo em `Compiled` (`jit.rs`).
2. **Revalidar todas as páginas no cache-hit e no `is_cached`** (`jit.rs:2631-2644` e `jit.rs:2498-2506`): ler as épocas diretamente da tabela exposta `write_epoch_table` (`emu-mem/src/lib.rs:182-186`) — 1–2 leituras O(1) por acerto; comparar com as épocas salvas na compilação.
3. **Fazer o `chain_resolve` usar o mesmo campo** para validar as páginas do alvo (`jit.rs:731-740, 943-946`), em vez da época da página do eip do alvo apenas.
4. **Fechar o Gap A — invalidar sobre escritas do JIT:** no `run_block`, quando a cadeia termina com `chain_wrote_mem()`, acumular em slots do array o endereço mínimo/máximo escrito (2 slots novos, atualizados pelos emissores de store) e, ao voltar ao Rust, incrementar a época das páginas dessa faixa direto na tabela (`write_epoch_table` já acessível ao Rust). Custo só quando escreve; alternativa de curto prazo: ao detectar `writes_mem` com destino possivelmente em página executável, encerrar a cadeia e forçar bump de época.
5. **Corrigir/remover `write_u32_unchecked`:** é código morto com gap próprio (só 1ª página); ou remover, ou fazer bump das 2 páginas quando cruza fronteira.
6. **Testes:** ver "Como testar".

## Dependências

- Nenhuma dependência externa. Interage com ACHADO-013 (evicção do cache): invalidação mais frequente aumenta a pressão sobre o teto de 400k blocos e o custo do reset total — implementar a poda de contabilidade junto.
- `unpatch_links_to` (`jit.rs:3310-3367`) precisa rodar para **todo** descarte por página nova (o caminho por época já faz; o novo caminho por faixa escrita também deve).

## Critérios de aceite

- `cargo test -p emu-cpu-jit` verde (todas as suites atuais, incl. `tests/resume.rs`, `tests/differential.rs`).
- Teste novo (unitário ou differential): cadeia JIT com store indireta em página de código própria → a época da página muda e o bloco é re-traduzido (não se executa código velho).
- Teste novo: bloco cujo código cruza fronteira de 4 KiB + escrita (via interpretador) na página N+1 → cache-hit revalida e descarta o bloco.
- `EMU_JIT_VERIFY=1` numa rodada de jogo (Antz/Madagascar) sem divergência nova e com `verify_skipped` estável.
- Não-regressão de performance: contagem de despachos/re-traduções por 1B instruções medida com `EMU_PROF`/`EMU_BLOCKHIST` dentro de margem aceita (leituras extra de época são O(1) por despacho).

## Como testar

- `cargo test -p emu-cpu-jit` (suítes existentes de encadeamento/resume).
- Teste dedicado em `tests/differential.rs` no padrão dos testes de SMC existentes: montar `mov [reg], imm32` apontando para o próprio bloco, executar sob `MDG_JIT_EXEC=1` e verificar que a segunda execução usa os bytes novos.
- Rodar o cli com `EMU_JIT_VERIFY=1` (e a variante `EMU_JIT_VERIFY_NOSKIP_SNAP=1` para o modo escopado) num run curto com `EMU_BUDGET` para limitar instruções, e `EMU_BLOCKHIST`/`EMU_PROF` para observar re-traduções.

## Riscos e armadilhas

- **Invalidação em excesso vira hitch:** se a faixa escrita for bumpada por getPage errada (ex.: pilha), blocos quentes seriam descartados constantemente — recompilação em massa (agravaria ACHADO-013). Manter o bump restrito às páginas efetivamente tocadas (min/max real dos stores, não do endereço-base da instrução).
- **Cadeias remendadas:** blocos já encadeados via `b` direto não passam pelo resolvedor; a invalidação tem que passar por `unpatch_links_to` (o caminho por época já demonstra o padrão correto).
- **Custo por acerto de cache:** a leitura de 2 épocas extra é barata, mas não pode virar varredura da tabela; manter O(1) com campo pré-computado no `Compiled`.
- **Falso senso de segurança da defesa estática:** `writes_absolute_to_block_page` continua necessário; não removê-lo ao adicionar o mecanismo dinâmico.

## Referências

- Intel SDM Vol. 3 §11.3 — Self-Modifying Code (escritas devem ser observadas pela execução seguinte).
- ARM ARM (Armv8-A) B2.7.2 / D8.2 — coerência I/D exige `DC CVAU`/`IC IVAU`/`DSB`/`ISB` (já implementada em `jit.rs:1632-1652`).
- QEMU `tb_invalidate_phys_page_range`; Dolphin `JitBlock::invalidates` — prática padrão de invalidação por página.

## Fontes internas

- `/home/z/my-project/analysis/investigador-jit.md` §1.3–1.4 e ACHADO-JIT-01 (Severidade Alta).
- `/home/z/my-project/analysis/investigador-jit-rodada2.md` JIT-13 (Severidade Média).
- `/home/z/my-project/analysis/critico-cpu-jit.md` — JIT-01 CONFIRMADO (correção: `rg "epoch" block.rs` = 0; o arquivo usa "época") + Omissões 5 e 6 (código morto `write_u32_unchecked` com bump só da 1ª página; revalidação de página única).
- `/home/z/my-project/analysis/critico-rodada2-final.md` — JIT-01 correção ACEITA; JIT-13 CONFIRMADO (`jit.rs:2631-2644`, `block.rs:876`).
- `/home/z/my-project/analysis/rodada-02-investigador.md` Parte A (JIT-01 corrigido) e B.3 (JIT-13 formalizado).
