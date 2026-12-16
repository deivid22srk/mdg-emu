# ACHADO-051: Alocações em hot paths — dupla cópia + malloc por upload de textura/buffer, `resolve()` HLE com 2 Strings por chamada, micro-alocações por poll/frame

**Categoria:** Performance
**Severidade:** Alta · **Prioridade:** P2 · **Esforço estimado:** M
**Áreas de impacto:** performance
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

A `docs/ARCHITECTURE.md:65` estabelece "em caminho quente, sem alocação". O STATUS registra otimizações já feitas (JIT chunks, rep-movs, cache negativo, COM hash index, Unlock por intervalo, submit único) — este achado não repete nenhum item já otimizado: é a próxima camada, onde ainda existe malloc + cópia em excesso. Nenhum benchmark foi medido na auditoria (estimativas qualitativas; ganho numérico NÃO VERIFICADO), mas os sites estão em caminhos que dominam frame time nos jogos que re-uplam dados por frame. Fato relevante para a viabilidade do fix principal: o `submit` do backend é **síncrono** (trait `emu-api/src/gpu.rs:267`, impl `vulkan.rs:6361`) — o dado é consumido na hora, o que torna `(ptr, len)` seguro.

## Estado atual no código

- **Dupla cópia + malloc por upload (RQ-08, Alta):** `UpdateTexture` materializa `vec![0u8; row_bytes*rh*rd]` novo a cada chamada com cópia linha a linha da memória guest (`crates/emu-core/src/d3d8.rs:1339-1363`); o `GpuCommand::UpdateTexture { data: Vec<u8> }` (`emu-api/src/gpu.rs:151-167`) move o Vec; em `vulkan.rs` o dado é copiado **de novo** para o staging ring (`upload_range_copy`, vulkan.rs:3588). Mesmo padrão em `vb_upload_to_gpu_range` (`d3d8.rs:6723-6727`: `vec![0u8; end - start]` por `Unlock` de VB/IB). A memória guest é arena contígua (`emu-mem::host()` = base+addr, `emu-mem/src/lib.rs:73-75`) — seria possível copiar direto guest→staging (uma cópia, zero malloc). Jogos afetados: Madagascar (Title.stream/texturas por frame), Bob Esponja (player Bink copia frames por CopyRects, `d3d8.rs:7513`).
- **`resolve()` HLE aloca 2 Strings por chamada de import (RQ-09, Alta):** `crates/emu-api/src/hle.rs:615-621` constrói `let key = (norm_dll_name(dll), name.to_ascii_lowercase())` — `norm_dll_name` retorna `String` e o segundo membro é outro `String`; `call_hle` (`emu-core/src/lib.rs:6270+`) resolve em **todo** thunk (milhares por frame). O cache de hash (STATUS:132) eliminou a varredura linear, mas a chave é reconstruída por chamada; os nomes vêm de `Rc<str>` do thunk table (`thunks.rs:85-97`) com case original — não normalizados a jusante.
- **Áudio: 2 Vecs por push + 1 por callback de drain (RQ-10, Média):** `convert_format_pan` (`emu-audio/src/lib.rs:204-217`) retorna `Vec<i16>` (interior: `convert_channels_pan` + `resample_linear`, cada um o seu Vec); `drain_until` (`lib.rs:354-357`) devolve `Option<(u64, Vec<i16>)>` novo por callback. O `mix_at` em si escreve na timeline sem realloc desnecessário (`301-352`) — bem feito.
- **VFS: um `Vec` por `ReadFile` (RQ-11, Média):** `file_table.rs:808-828` — `pub fn read(...) -> Option<Vec<u8>>` com `vec![0u8; len]` por leitura; o chamador copia para o buffer guest depois (streaming do Madagascar: 5,5 MB do Title.stream em chunks = milhares de ReadFile).
- **Micro-alocações por-poll/por-chamada (RQ-12, Média; 1 citação corrigida pelo crítico):** (1) `emu-input/src/lib.rs:499-501` — `MOUSE_EDGES.lock().unwrap().drain(..).collect()` por poll de mouse; (2) `read_u32_array` (`d3d8.rs:176-186`) faz `vec![0u8; n*4]` + `collect::<Vec<u32>>` por `SetMaterial`/`SetLight`/`SetClipPlane`/`SetPaletteEntries`; (3) `jcc_stubs`/`chain_links` como `Vec::new()` por tradução de bloco (`emu-cpu-jit/src/block.rs:759-763`); (4) `ring.pending_frees.drain(..).collect()` por frame — em `vulkan.rs:2189` (linha corrigida pelo crítico; não `:70`).
- **`format!`/String sob profiler (RQ-13, Baixa):** `prof_hle_by_func.entry(format!("{dll}!{func}"))` por chamada HLE com `EMU_PROF` (`emu-core/src/lib.rs:~5308`); `current_mnemonic` aloca String por instrução com OPSTATS (`lib.rs:6338`) — só ativo com diagnóstico ligado, mas distorce o próprio perfil.
- **`unsafe` morto em `emu-mem` (RQ-07, Baixa):** `read_u32_unchecked`/`write_u32_unchecked` (`emu-mem/src/lib.rs:150,160`) têm **zero chamadores** no workspace (busca global retorna só as definições) — a doc-comment diz "usada pelo interpretador", o que é falso; superfície insegura sem uso.

## O que está errado / faltando e por quê

Cada `Unlock` de VB/IB e cada `UpdateTexture` paga malloc + cópia dupla que o backend nem precisa (o submit é síncrono); cada thunk paga duas Strings que são iguais à chamada anterior; cada push de áudio materializa três Vecs descartáveis. Em sessões longas isso é pressão de allocator e cache-misses no caminho que mais roda. Nenhum desses itens muda semântica — são mudanças mecânicas de baixo risco com ganho direto em frame time dos jogos que re-uplam por frame.

## Passo a passo de implementação

1. **Zero-copy nos uploads:** variante `GpuCommand::UpdateBufferRef { ptr: *const u8, len }` (ou lease do arena guest, contíguo via `emu-mem::host()`) com garantia de lifetime até o fim do submit síncrono; o backend copia direto guest→staging. Alternativa mais conservadora: buffer de scratch reutilizado por `Machine`.
2. **Resolver import uma vez:** no `register` do thunk, guardar o `HleFunction` já resolvido (ou índice numérico no slot denso), eliminando `resolve` do caminho quente por completo (`hle.rs:615-621` passa a ser chamado só no registro).
3. **Scratch reutilizável no mixer:** `convert_format_pan`/`drain_until` ganham versões que reusam `Vec` com `clear()` preservando capacity (o mixer já é `&mut self`).
4. **`read_into` no VFS:** API `read_into(&mut self, handle, dst: &mut [u8]) -> Option<usize>` escrevendo direto no buffer guest; manter `read` para casos não quentes.
5. **Micro-alocações:** `read_u32_array` retorna `[u32; 8]`/tamanho fixo por caso (os tamanhos são 3/4/8 dwords conhecidos); edges de mouse e `pending_frees` usam buffer de reuso/`SmallVec`-style; `jcc_stubs`/`chain_links` reusados entre traduções.
6. **Profiler sem format!:** chavear `prof_hle_by_func` por `(Rc<str>, Rc<str>)` sem `format!`, ou interning.
7. **Remover o `unsafe` morto:** apagar `read/write_u32_unchecked` ou marcar `#[allow(dead_code)]` com justificativa; se virarem caminho quente futuro, exigir invariantes documentadas por chamador.

## Dependências

- Nenhuma dependência dura entre os itens; 1 e 2 são os maiores ganhos (prioridade do ranking do transversal: itens 1-2 imediatamente após o CI).
- Item 1 toca o contrato público `emu-api::GpuCommand` — coordenação com qualquer outro achado que toque o backend (bisseção visual).
- Item 7 é independente e de 15 minutos.

## Critérios de aceite

- `GpuCommand` ganha a variante zero-copy (ou o scratch existe) e `UpdateTexture`/`vb_upload_to_gpu_range` não alocam por chamada (verificável por contador de alocação global ou `dhat` em teste).
- `resolve` não é mais chamado por `call_hle` no caminho quente (rg: chamada só no registro do thunk).
- `file_table::read_into` existe e o caminho de streaming do Madagascar o usa.
- `read/write_u32_unchecked` removidos (rg = 0 no repo).
- `cargo test --workspace` verde; suites de render headless (`emu headless-frame`, `tools/validate-render.sh`) com pixels idênticos aos atuais (hash de frame).

## Como testar

- Frame-hash de regressão: rodar `emu headless-frame` antes/depois de cada item e comparar PNG byte a byte (nenhum item deve mudar pixels).
- Micro-benchmark simples: contador de `SystemAlloc`/profiler de malloc no run de Antz 500M (budget igual, comparar alocações/frame e tempo total).
- Testes existentes como rede: `cargo test -p emu-core --test d3d8_gpu`, `--test machine`, suites de texto GDI, e o sweep do ACHADO-048.
- Teste unitário do `read_into` (VFS) com chunk maior que o buffer e EOF no meio.

## Riscos e armadilhas

- `(ptr, len)` cru exige disciplina de lifetime: o guest pode reescrever a região entre a montagem do comando e o submit — com submit síncrono o risco é zero hoje, mas um submit async futuro quebra o contrato; documentar a premissa no trait.
- Reuso de Vec mantém capacidade grande para sempre (memória retida) — capar e devolver capacidade acima de um teto.
- Trocar chaves de profiler muda o formato de relatório do OPSTATS — atualizar ferramentas de análise junto.
- O item 2 muda onde o erro de import não resolvido é detectado (registro vs chamada): preservar o `UnimplementedImport` na primeira chamada, como hoje (`lib.rs:6275-6282`).

## Referências

- Vulkan staging buffers (`vkCmdCopyBuffer` via staging ring — `vulkan.rs` já mantém o ring).
- docs/ARCHITECTURE.md:65 (regra "caminho quente sem alocação").

## Fontes internas

- `/home/z/my-project/analysis/investigador-transversal.md` — RQ-07, RQ-08..RQ-13 (com as correções do crítico para vulkan.rs:2189 e as linhas do profiler).
- `/home/z/my-project/analysis/critico-transversal.md` — re-verificação (incl. viabilidade do zero-copy: submit síncrono em `gpu.rs:267`/`vulkan.rs:6361`).
- `/home/z/my-project/analysis/rodada-02-investigador.md` — correção de linha do RQ-12 (vulkan.rs:2189).
- `/home/z/my-project/analysis/critico-rodada3-final.md` e `critico-rodada4-final.md` — veredito final (corpus fecha; estimativas de ganho continuam NÃO MEDIDAS).
