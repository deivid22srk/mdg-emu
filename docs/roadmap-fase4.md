# Roadmap Fase 4 — Performance (ACHADO-012/013/016/017/029/051)

Branch `roadmap/fase4`, a partir do master com a Fase 2 (`cbc8bfa`).
Sem merge/push nesta rodada; o crítico avalia antes. Rodada 1:
`9ed258e` (pipeline cache ligado, resolve sem Strings + cache no
thunk, upload zero-copy) e `3c22e0f` (mapa host-PC, blocos 128 B,
evicção incremental, SMC por bump, traduções novas). Rodada 2
(nota 6,0/10, 3 bloqueadores): correções abaixo + medição honesta +
parciais de escopo declarados.

## Rodada 2 — bloqueadores corrigidos

1. **`dead_count()` O(n) por despacho** (`jit.rs`): a checagem de
   teto varria `blocks` (até 400k) a cada `try_run_inner`, e
   `eviction_stats` idem. Agora contadores incrementais
   `live_blocks`/`dead_blocks` mantidos em compile (+1 vivo),
   descarte por época e evicção (−1 vivo/+1 morto) e `invalidate`
   (zera); despacho e stats são O(1). Invariante
   `live+dead == blocks.len()` assertada no teste de evicção (e
   `debug_assert` em `eviction_stats`); bench
   `examples/dispatch_bench.rs` mede ns/despacho vs blocos
   residentes (QEMU: 1k→1293, 4k→1820, 16k→1226 ns — plano, ruído
   do QEMU; com a varredura cresceria linear).
2. **`tests/fase4.rs` executando de verdade**: `compare` passava o
   buffer de 128 B inteiro e o tradutor seguia pelos zeros
   (`add [eax],al`) — 8/11 segfault sob QEMU. Agora fatia
   `&buf[..code.len()-off]` (padrão do `differential.rs`); SMC e
   multi-página idem (fatia exata). Suíte JIT completa verde sob
   QEMU (`MDG_JIT_EXEC=1`, `--test-threads=1`): differential 112,
   asm 87, sse 32, x87 41, fase4 13 (SMC + multi-página
   executando), resume 8, eviction 1, demais suites — 0 falhas.
   O teste multi-página tinha ainda a expectativa errada
   (`mov eax,0x907`, não 9: o byte patchado é o 2º do imediato),
   escondida pelo segfault.
3. **`rol/ror` CL com n=0 + `jcc`**: o emissor preserva a meta
   anterior quando n=0, mas o tradutor trocava `last_flag_kind`
   p/ `KIND_ROL` e o `jcc` materializava o `W_RES` obsoleto
   (`bt; rol cl,0; je` decidia pelo CF do `bt`). Kinds novos
   `KIND_ROL_CL`/`KIND_ROR_CL` (35/36): o `materialize_jcc` não
   os aceita (bloco termina antes do `jcc`, interpretador decide
   com as flags commitadas), o resolvedor recusa o bloco como
   alvo de cadeia quando é o primeiro setter (preserva flags com
   n=0, como `bt`/`bsf`), e o `flags_to_x86` os reconstrói como
   rol/ror (só são gravados com n≠0). `rol/ror` imediato 0 é
   no-op conhecido: não troca `last_flag_kind`/`eflags_live`.
   Testes diferenciais `bt; rol cl,0; je` (ZF/CF nos dois
   sentidos + cl=1), `ror cl,0` e `rol imm0`.
4. **Interpretador, shift-overflow**: `rol/ror` com `cnt == 0` e
   `c != 0` (cl=32/64, imm=32) fazia `a >> 32` e panica.
   `cnt == 0` → resultado = operando, flags preservadas
   (contagem efetiva 0). Teste em `emu-cpu/tests/shifts.rs`;
   o diferencial `rol_cl_32` já não panica no esperado.

Menores da rodada 2: `write_u32_unchecked` não bumpa a mesma
página duas vezes quando o u32 não cruza fronteira (teste em
`emu-mem`); VB com fatia inválida volta a subir zeros (scratch
reutilizável, sem contar zero-copy) em vez de pular o upload em
silêncio; `[status] upload_zero_copy` não duplica mais (saiu da
linha `jit-evict`); churn de rustfmt em `d3d8.rs` revertido
(diff da fase no arquivo só tem os hunks funcionais).

## Medição honesta (rodada 2)

QEMU (`qemu-aarch64 -L /usr/aarch64-linux-gnu`, binário fastdev
aarch64, Antz `EMU_CMDLINE=-C2 EMU_JIT=1 EMU_BUDGET=500000000`,
sem Vulkan, 3 reps intercaladas, mediana):

| config | mediana | reps | blocos | avg insn/bloco | despachos |
|---|---|---|---|---|---|
| SMC=1, blocos 128 B (default) | 28,11 s | 28,11/28,10/28,33 | 13.261 | 11,42 | 1.897.138 |
| SMC=0, blocos 128 B | 26,17 s | 26,17/26,42/25,51 | 13.262 | 11,42 | 1.897.139 |
| SMC=1, blocos 64 B | 29,98 s | 30,28/29,98/29,21 | 15.089 | 9,49 | 2.210.862 |

Contadores idênticos nas 3 configs e em todas as reps:
frames=886, draws=16916. Leitura: o bump de época do SMC
(ACHADO-012) custa ~7% neste workload sob QEMU (é o preço da
correção; no celular o custo relativo tende a ser menor, sem
tradução de host); blocos de 128 B ganham ~6% sobre 64 B, com
−14% de despachos. Números são de QEMU (host x86 traduzindo
AArch64), não do Adreno — servem p/ A/B relativo, não p/ FPS.

Warm-start do pipeline cache (ACHADO-029): Antz 400M com Vulkan
llvmpipe, `EMU_PIPELINE_CACHE=/tmp/.../pcache.bin`: cold (sem
arquivo) 53,69 s, warm (arquivo presente) 52,67 s, contadores
idênticos (frames=823, draws=6447). Honesto: no llvmpipe o
cache serializado tem só 32 B (header) — o ganho de 1,9% está
dentro do ruído e NÃO prova warm-start; a prova aqui é o log
`pipeline cache carregado (32 bytes)` + o teste unitário de
persistência em `emu-gpu`. O ganho real depende do driver
(Adreno/Turnip no celular), onde compilar pipeline custa mais.

Controles: Antz 500M = 886/16916 (invocação validate-render +
`EMU_CMDLINE=-C2`; sem o `-C<n>` o jogo sai com código 123) e
Batman 500M = 102/700, exatos. `cargo test --workspace`:
1080 passed / 0 failed (o flake conhecido `directinput_state`
não apareceu nesta rodada).

## Parciais de escopo declarados (não fechados nesta fase)

- **ACHADO-017, regsync por chunk**: os 14 stores de endereços
  libm saíram do `regs_to_array` (só são gravados no sync x87,
  `write_libm_slots`), mas NÃO viraram tabela por chunk lida do
  prólogo como o achado propunha. O tráfego do array por
  operando e o EA recalculado por acesso seguem como estavam;
  o mapa host-PC eliminou o `movz w17` por acesso e a janela
  subiu p/ 128 B (medido acima).
- **ACHADO-051, `read_into` do VFS**: não implementado — o
  `file_table::read` continua devolvendo `Vec` por leitura
  (streaming do Madagascar segue alocando por chunk). Fechado
  do 051: upload zero-copy (VB/UP/textura contígua, scratch no
  resto), `resolve()` sem Strings + handler cacheado no thunk,
  profiler sem `format!`. Áudio (Vecs por push/drain) e
  micro-alocações (mouse edges, `read_u32_array`,
  `jcc_stubs`/`chain_links` por tradução) também ficaram.
- **ACHADO-029, BCn nativo**: não implementado — DXT continua
  decodificado em CPU p/ BGRA mesmo com BCn presente (o rótulo
  do driver diz `BGRA-decode(BCn presente, ...)`); transcode
  ASTC só onde o device não tem BCn. Fechado do 029: pipeline
  cache persistente ligado em todos os callers (CLI/Android,
  `EMU_PIPELINE_CACHE` manda). Transformação CPU residual
  (`prepara_vertices`), snapshot de VB por draw e P8 expand
  seguem como estavam.
- **ACHADO-016, inventário**: traduzidos nesta fase bswap,
  bt/bts/btr/btc reg32, bsf/bsr, rol/ror, pop r/m reg. Seguem
  em fallback: shld/shrd, cmpxchg/xadd/cmpxchg8b, enter, int
  (correto: HLE), limites de forma (mov mem→mem, lea só DS/FS,
  jcc PF/be-a sobre add) e SSE LoadDqa/StoreDqa/3DNow/
  Fxsave/Fxrstor/Prefetch/Clflush. O inventário canônico
  versionado e a limpeza de drift (STATUS.md ainda lista
  mul/div/shift-CL/transcendentais como fallback;
  `tests/resume.rs` ainda afirma que ALU com memória não é
  traduzida) NÃO foram feitos — parcial documental declarado.
- **ACHADO-013, poda**: evicção parcial (metade mais antiga) +
  poda de `fault_sites`/`fault_blocks` no descarte/evicção +
  unpatch em lote + cache negativo preservado na evicção
  parcial estão feitos. Parcial: as entradas mortas de `blocks`
  ficam retidas (marcadas `dead`, contadas nos contadores
  incrementais) até o teto duro de 2× liberar os chunks via
  `invalidate` — não há compactação do Vec nem free-list por
  chunk; `labs_addr_total` não é podado; no teto duro o cache
  negativo ainda zera junto com o reset.
