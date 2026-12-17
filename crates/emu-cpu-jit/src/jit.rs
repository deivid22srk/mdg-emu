//! Execução de blocos JIT: aloca memória executável, escreve o código e chama.
//!
//! Só funciona no host **aarch64** (é o JIT x86→AArch64). Em outras
//! arquiteturas, o `Jit` é um stub que sempre faz *bailout* (o interpretador
//! assume), o que mantém o crate compilável em qualquer máquina.

use emu_api::cpu::Registers;

use crate::block::translate;
use crate::block::{
    KIND_ADC, KIND_ADC16, KIND_ADC8, KIND_ADD, KIND_ADD16, KIND_ADD8, KIND_BSF, KIND_BT,
    KIND_COMIS, KIND_DEC, KIND_DEC16, KIND_DEC8, KIND_FCOMI, KIND_IMUL, KIND_INC, KIND_INC16,
    KIND_INC8, KIND_LOGIC, KIND_LOGIC16, KIND_LOGIC8, KIND_MUL, KIND_POPF, KIND_ROL, KIND_ROL_CL,
    KIND_ROR, KIND_ROR_CL,
    KIND_SAHF, KIND_SBB, KIND_SBB16, KIND_SBB8, KIND_SHIFT_SAR, KIND_SHIFT_SHL, KIND_SHIFT_SHR,
    KIND_SUB, KIND_SUB16, KIND_SUB8,
};

/// Erro do JIT.
#[derive(Debug)]
pub enum JitError {
    /// O bloco não pôde ser traduzido.
    Unsupported,
    /// Falha ao alocar memória executável.
    Alloc,
}

/// Um bloco traduzido residente em memória executável.
struct Compiled {
    /// Endereço do código.
    ptr: *mut u8,
    /// Tamanho do código em bytes (para achar remendos de encadeamento que
    /// apontam para este bloco).
    code_len: u32,
    /// Quantas instruções x86 o bloco cobre (contabilidade do orçamento).
    insn_count: u32,
    /// Quantos bytes x86 o bloco cobre (estatística).
    #[allow(dead_code)]
    x86_len: u32,
    /// Escreve memória? (blocos assim são pulados na verificação diferencial).
    writes_mem: bool,
    /// Toca memória (lê ou escreve)? (pulado na verificação diferencial).
    touches_mem: bool,
    /// `eip` x86 onde o bloco começa (chave do cache).
    eip: u32,
    /// Época de escrita da página do código na compilação (auto-patch).
    page_epoch: u32,
    /// Época da página SEGUINTE na compilação, se o bloco cruza a
    /// fronteira de 4 KiB (`eip + x86_len` em outra página); `None`
    /// se cabe numa página só. Revalidada junto da primeira em toda
    /// visita (Fase 4, ACHADO-012: antes só a página de entrada era
    /// checada e um patch na 2ª página executava código velho).
    page_epoch2: Option<u32>,
    /// Evictado/descartado (evicção incremental ou época, Fase 4):
    /// fora da `table`, elos desfeitos, sítios de fault podados. O
    /// código continua mapeado (chunks só liberam no teto duro)
    /// mas nunca é alcançado.
    dead: bool,
    /// Cache do `sets_flags` do bloco (para a conversão de flags no host).
    sets_flags: bool,
    /// Kind (`W_KIND`) da última instrução do bloco que mexeu em flags
    /// (0 = nenhuma). Informação de diagnóstico (não é lida pelo código).
    #[allow(dead_code)]
    last_flag_kind: u32,
    /// Kind (`W_KIND`) da primeira instrução do bloco que mexeu em flags
    /// (0 = nenhuma). O resolvedor de encadeamento recusa como alvo um
    /// bloco cujo primeiro flag-setter preserva flags (`imul`/`inc`/`dec`).
    first_flag_kind: u32,
    /// `true` se o bloco traduz alguma instrução x87. Um bloco assim só pode
    /// ser executado com o estado da FPU (via `try_run_fpu`): o `try_run`
    /// sem FPU recusa executá-lo (devolve `false` e o interpretador assume).
    has_x87: bool,
    /// `true` se algum `jcc` do bloco lê o slot de EFLAGS de entrada
    /// (slot 9). Só válido na entrada pelo despachante — o resolvedor de
    /// encadeamento recusa este bloco como alvo (ver `Block::entry_eflags`).
    entry_eflags: bool,
    /// Endereço da entrada pela cadeia (pula o prólogo de regalloc):
    /// `ptr + chain_offset` do bloco traduzido.
    chain_ptr: *mut u8,
    /// Bloco traduzido com regalloc de GPRs (prólogo carrega EAX–EBX).
    regalloc: bool,
    /// Elos de encadeamento (posições em palavras): (b antecipado, SETUP,
    /// bl do SETUP, ret) — o `unpatch_links_to` os usa p/ restaurar o `b`
    /// antecipado ao SETUP quando o alvo é invalidado.
    chain_links: Vec<(usize, usize, usize, usize)>,
    /// Slot do contador de execuções deste bloco (`EMU_BLOCKHIST`, perf4
    /// icache): `u32::MAX` = sem contador (traduzido com a env desligada).
    blockhist_slot: u32,
}

/// Cache de blocos + execução.
pub struct Jit {
    blocks: Vec<Compiled>,
    /// Cache direto `eip -> índice em `blocks`` (tabela de tamanho fixo,
    /// indexada por um hash do `eip`). Evita o custo de um `HashMap`.
    table: Vec<u32>,
    /// Cache negativo, paralelo à `table`: marca os slots cujo `eip` já
    /// falhou na tradução para a época de página/variante (`(epoch<<1)|fpu`)
    /// gravada. Sem isto, TODA visita a uma instrução não traduzível
    /// re-traduzia o bloco inteiro (decodificando até o erro) antes de
    /// cair no interpretador — o custo dominante dos loops com fallback.
    /// Colisões de slot só causam re-tradução ou um desvio a mais ao
    /// interpretador (que é a referência semântica): nunca um bloco errado,
    /// porque a chave inclui a época da página (auto-patch invalida).
    dead: Vec<u32>,
    /// Chunks de memória executável (mapeamento duplo W^X — ver `ExecChunk`).
    ///
    /// O código gerado é alocado num *bump allocator* sobre chunks grandes
    /// (1 MiB). Antes cada bloco fazia seu próprio `mmap` de 4 KiB — com ~1,6
    /// instrução por bloco isso virava **gigabytes** de RSS e derrubava o
    /// processo/SO. Agora os blocos compartilham poucos chunks.
    #[cfg(target_arch = "aarch64")]
    chunks: Vec<ExecChunk>,
    /// Offset livre dentro do chunk atual.
    #[cfg(target_arch = "aarch64")]
    chunk_used: usize,
    /// Chunks de código QUENTE (PGO, perf4 icache): blocos cujo `eip`
    /// está em `hot_eips[t]` são alocados no tier `t`, contíguos aos
    /// outros blocos do mesmo tier — ver `alloc_code` e
    /// `HOT_TIER1_N`/`HOT_TIER2_N`. Só existe com `EMU_BLOCKHIST_HOT`
    /// (perfil de um run anterior).
    #[cfg(target_arch = "aarch64")]
    hot_chunks: [HotTier; 3],
    /// EIPs do conjunto quente por tier (`EMU_BLOCKHIST_HOT`, perf4
    /// icache): lido do arquivo de perfil no `Jit::new` (ordem de
    /// execuções — ver `load_hot_eips`). Vazio = sem PGO.
    #[cfg(target_arch = "aarch64")]
    hot_eips: [std::collections::HashSet<u32>; 3],
    enabled: bool,
    /// Tabela de épocas de escrita por página do guest (`write_epoch` do
    /// `GuestArena`): ponteiro para o array + tamanho. O resolvedor de
    /// encadeamento lê a época ATUAL da página do bloco-alvo para validar o
    /// cache (auto-patch). O array é estável (o `Vec` nunca realoca depois
    /// de criado — o tamanho da arena é fixo), então o ponteiro vale pela
    /// vida do `Machine`. `null` = sem tabela (testes): o resolvedor pula a
    /// checagem de época.
    #[cfg(target_arch = "aarch64")]
    epoch_table: *const u32,
    /// Tamanho da tabela de épocas (nº de páginas).
    #[cfg(target_arch = "aarch64")]
    epoch_len: usize,
    /// Encadeamento ligado? (`true` por padrão.) Desligar faz o resolvedor
    /// recusar todos os elos — os blocos voltam ao despachante como antes
    /// (útil para isolar o encadeamento numa divergência).
    #[cfg(target_arch = "aarch64")]
    chaining: bool,
    /// Nº de despachos ao código gerado (chamadas a `run_block`): cada
    /// despacho executa uma CADEIA inteira (um ou mais blocos). Sem
    /// encadeamento, é ~1 despacho por bloco (~118M em 500M insns); com
    /// encadeamento, é muito menor — `instruções / dispatches` é o
    /// comprimento médio da cadeia. Medida independente de carga do host
    /// (ao contrário do tempo de parede sob QEMU).
    dispatches: u64,
    /// Chamadas ao resolvedor de encadeamento (diagnóstico EMU_OPSTATS-ish:
    /// mede o custo Rust por salto de cadeia não-remendado).
    resolve_calls: core::cell::Cell<u64>,
    /// Acertos do caminho rápido do cache do resolvedor (diagnóstico:
    /// fração fast/slow mede o teto de ganho de um cache maior).
    resolve_fast: core::cell::Cell<u64>,
    /// Syncs lazy de FPU executados (o helper `fpu_sync_lazy` rodou —
    /// diagnóstico: é o `fpusync` do [status]; antes do lazy sync contava
    /// todo despacho com FPU).
    fpu_sync_calls: core::cell::Cell<u64>,
    /// Despachos cujo bloco de entrada tem x87 (precisam do sync).
    fpu_entry_x87: core::cell::Cell<u64>,
    /// Despachos que entraram em x87 só pela cadeia (resolver/patched).
    fpu_chain_x87: core::cell::Cell<u64>,
    /// Despachos cuja cadeia tocou SSE (bit 1 do slot 47 na saída).
    sse_touch_calls: core::cell::Cell<u64>,
    /// Recusas do resolvedor por `entry_eflags` do alvo.
    resolve_refuse_entry_eflags: core::cell::Cell<u64>,
    /// Remendos BL->B gravados pelo resolvedor.
    resolve_patches: core::cell::Cell<u64>,
    /// Elos recusados remendados p/ o RET (perf4-resolves): nº de `b`s
    /// remapeados p/ o RET do próprio elo (ver `chain_resolve_inner`).
    resolve_ret_patches: core::cell::Cell<u64>,
    /// Retornos do resolvedor sem remendar: x87 já sincronizado/não, saída dinâmica, sem cache.
    resolve_x87_unpatched: core::cell::Cell<u64>,
    /// Arestas x87 já remendadas BL->B: (endereço do BL, palavra original).
    /// Se um despacho futuro vier sem FPU (`try_run` seco), são restauradas
    /// antes de executar (`run_block`) — ver o resolvedor.
    x87_patches: core::cell::RefCell<Vec<(usize, u32)>>,
    /// Algum despacho já veio sem FPU: não remendar novas arestas x87.
    x87_patch_poisoned: core::cell::Cell<bool>,
    /// Cache direto-mapeado (4096 entradas, SEM alocação) das resoluções
    /// repetidas do resolvedor: saídas dinâmicas (`ret`/`jmp [mem]`, ~8,9M
    /// chamadas no Antz) e recusas permanentes (`entry_eflags`/flagkind).
    /// Chave: hash(bl_addr, target_eip); validação: geração do Jit (muda
    /// no `invalidate`) + época da página do alvo. Sucessos estáticos
    /// passam pelo caminho lento na 1ª vez (remendar o BL->B; depois
    /// disso o `b` antecipado nem chama aqui) e são cacheados p/ os
    /// casos que voltam ao SETUP (fora do alcance do `b`, unpatch por
    /// veneno x87) — alvos regalloc são remendados p/ o `ptr` desde
    /// perf4-resolves e não passam mais por aqui.
    // Boxado: o `Machine` move o `Jit` inteiro a cada despacho
    // (`Option::take`), e 10KB inline viraram ~100GB de memcpy numa
    // medição (2x mais lento) — alocado uma vez, ponteiro se move.
    // 4096 entradas (era 256): na corrida do Antz só 49% dos 58M resolves
    // batiam no caminho rápido — colisões direto-mapeadas empurravam o
    // resto pro caminho lento a cada salto. Validações de chave/geração/
    // época são as mesmas; só muda a taxa de colisão.
    resolve_cache: Box<core::cell::UnsafeCell<[ResolveEntry; 4096]>>,
    resolve_gen: core::cell::Cell<u64>,
    /// Registro de sítios de fault: (endereço do marcador `movz w17`,
    /// valor empacotado) de todos os blocos compilados, p/ o lookup por
    /// PC no caminho de fault do `run_block`. Ordenado sob demanda
    /// (faults são raros); limpo no `invalidate`.
    fault_sites: Vec<(usize, u32)>,
    /// Faixas (início, fim, eip) dos blocos compilados: o EIP de retomada
    /// de fault vem daqui (o slot 8 não é mais atualizado a cada salto de
    /// cadeia — só nas saídas ao despachante/SETUP).
    fault_blocks: Vec<(usize, usize, u32)>,
    fault_sites_sorted: bool,
    resolve_dynexit: core::cell::Cell<u64>,
    resolve_no_cache: core::cell::Cell<u64>,
    resolve_ok_unpatched_other: core::cell::Cell<u64>,
    /// Returns `null` sem contador no caminho lento (diagnóstico):
    /// slot ocupado por outro bloco, época divergente, `bl` não-B.
    resolve_null_eip: core::cell::Cell<u64>,
    resolve_null_epoch: core::cell::Cell<u64>,
    resolve_null_word: core::cell::Cell<u64>,
    /// Decomposição perf3-dispatch (diagnóstico): por que o caminho lento
    /// do resolvedor roda e o que o caminho rápido devolve.
    resolve_refuse_flagkind: core::cell::Cell<u64>,
    resolve_regalloc_unpatched: core::cell::Cell<u64>,
    resolve_fast_null: core::cell::Cell<u64>,
    resolve_slow_first: core::cell::Cell<u64>,
    resolve_slow_collide: core::cell::Cell<u64>,
    resolve_slow_epoch: core::cell::Cell<u64>,
    resolve_target_x87: core::cell::Cell<u64>,
    resolve_patch_oor: core::cell::Cell<u64>,
    /// Caminho rápido por tipo de entrada cacheada (ver `kind`).
    resolve_fast_refuse: core::cell::Cell<u64>,
    resolve_fast_dyn: core::cell::Cell<u64>,
    resolve_fast_regalloc: core::cell::Cell<u64>,
    resolve_fast_x87poison: core::cell::Cell<u64>,
    resolve_fast_patched: core::cell::Cell<u64>,
    resolve_fast_ok: core::cell::Cell<u64>,
    /// Caminho rápido por estado do `b` em memória (ver `setup`).
    resolve_fast_word_setup: core::cell::Cell<u64>,
    resolve_fast_word_patched: core::cell::Cell<u64>,
    resolve_fast_word_other: core::cell::Cell<u64>,
    /// Anel (8) com os bl_addr dos últimos fast hits de elo remendado
    /// (kind RK_OK) — diagnóstico perf3-dispatch (qual elo repete).
    resolve_fast_bl_ring: core::cell::Cell<[u64; 8]>,
    resolve_fast_bl_idx: core::cell::Cell<usize>,
    /// Descartes de bloco por época (auto-patch) e elos desfeitos.
    discard_epoch: core::cell::Cell<u64>,
    unpatch_restored: core::cell::Cell<u64>,
    /// Teto de blocos vivos (evicção incremental, Fase 4/ACHADO-013):
    /// `MAX_BLOCKS` ou `EMU_JIT_MAX_BLOCKS` (testes/A/B).
    max_blocks: usize,
    /// Blocos compilados desde o último reset total: o teto duro
    /// (2× `max_blocks`) libera os chunks via `invalidate` — é o que
    /// limita a memória de código, já que a evicção parcial não
    /// devolve chunks (bump allocator).
    compiled_since_reset: u64,
    /// Evicções parciais executadas e blocos evictados nelas.
    evictions: u64,
    evicted_blocks: u64,
    /// Contadores incrementais de blocos vivos/mortos (rodada 2 da
    /// Fase 4): mantidos em compile/discard/evict/invalidate p/ o
    /// despacho e `eviction_stats` serem O(1) — antes `dead_count()`
    /// varria `blocks` (até 400k) a CADA despacho. Invariante:
    /// `live_blocks + dead_blocks == blocks.len()`.
    live_blocks: usize,
    dead_blocks: usize,
    /// Despachos cujo bloco de entrada é regalloc.
    dispatch_regalloc: core::cell::Cell<u64>,
    /// Split amostrado (x1024, só com EMU_PROF) do regsync: entrada
    /// (`regs_to_array`) e saída (`array_to_regs`).
    prof_regs_sync_entry_ns: u64,
    prof_regs_sync_exit_ns: u64,
    /// Classe da última chamada ao resolvedor (p/ split de perfil).
    prof_last_fast: core::cell::Cell<bool>,
    /// Tempos amostrados (x1024) do resolvedor: caminho rápido/lento.
    prof_resolve_fast_ns: core::cell::Cell<u64>,
    prof_resolve_slow_ns: core::cell::Cell<u64>,
    /// `true` se a cadeia executada pelo último `run_block` escreveu na
    /// memória do guest (qualquer bloco da cadeia, não só o primeiro).
    /// O verificador diferencial (`EMU_JIT_VERIFY`) usa isso como
    /// `skip_cmp`: reexecutar o interpretador sobre a memória já alterada
    /// pela cadeia dá falso positivo de divergência (ex. 0x55acf9: o
    /// primeiro bloco só lê, mas o `call`/`push` da cadeia escreve na
    /// pilha e o replay relê o valor já sobrescrito). `Cell` porque o
    /// resolvedor (`chain_resolve`, via `CHAIN_JIT`) atualiza o flag
    /// durante `run_block` por referência compartilhada.
    chain_wrote_mem: core::cell::Cell<bool>,
    /// A cadeia em execução tocou a FPU (slots 22..=44 sincronizados)?
    /// Começa com o `has_x87` do bloco de entrada; o `chain_resolve` liga
    /// ao entrar no primeiro bloco x87 da cadeia (sincronizando na hora).
    /// Sem isto, todo despacho copiava a FPU inteira de/para o array —
    /// a maioria dos despachos não tem x87 nenhum.
    chain_has_x87: core::cell::Cell<bool>,
    /// Perfil opcional (`EMU_PROF=1`): tempos acumulados (ns) de tradução
    /// (miss de cache), execução nativa (`f()`) e `run_block` inteiro.
    prof: bool,
    prof_translate_ns: u64,
    prof_native_ns: u64,
    prof_runblock_ns: u64,
    /// Tempo acumulado do `fpu_to_array` de entrada (so com prof ligado).
    /// Vestígio do sync ansioso: desde o lazy sync (perf4) a cópia roda
    /// dentro do código gerado e este contador fica em 0.
    prof_fpu_sync_ns: u64,
    /// Tempo amostrado (x1024) de regs_to_array + array_to_regs.
    prof_regs_sync_ns: u64,
    /// Tempo amostrado (x1024, com desconto do custo do relógio) do
    /// `chain_resolve`: roda DENTRO do tempo `native` (é chamado pelo
    /// código gerado), então precisa de split próprio. `Cell` porque o
    /// resolvedor acessa o `Jit` por referência compartilhada.
    prof_resolve_ns: core::cell::Cell<u64>,
    /// `native` amostrado (x1024) por tipo do bloco de ENTRADA da cadeia:
    /// [0]=regalloc, [1]=x87, [2]=memória escrita, [3]=memória lida,
    /// [4]=plano.
    prof_natbk_ns: [u64; 5],
    /// Despachos amostrados por bucket (contagem crua da amostra).
    prof_natbk_n: [u64; 5],
    /// Instruções cobertas amostradas por bucket (p/ ns/insn).
    prof_natbk_cov: [u64; 5],
    /// Mix estático agregado de acessos explícitos à memória de TODOS os
    /// blocos traduzidos (ver `Block::mem_mix`): custo zero no caminho
    /// quente (só soma na tradução), despejado como `[memmix]`.
    mem_mix_total: [u64; 40],
    /// Total de palavras de código gerado (soma de `code.len()` na
    /// tradução): mede o efeito estático de mudanças de codegen.
    code_words_total: u64,
    /// Total de instruções x86 traduzidas (soma de `insn_count`): com
    /// `code_words_total` dá as palavras de host por insn x86 (estático,
    /// diagnóstico perf3) — a densidade do código gerado.
    translated_insn_total: u64,
    /// Contagem dinâmica de acessos à memória (`EMU_MEMCNT`, ver
    /// `W_MEMCNT` em `block.rs`): ligada por `set_memcnt`. O código
    /// gerado soma o mix empacotado no slot 118 a cada bloco/stub e o
    /// `try_run` acumula aqui por despacho. [L4, L12, S4, S12].
    memcnt: bool,
    memcnt_counts: [u64; 4],
    /// Contagem dinâmica de acessos ABSOLUTOS (`EMU_MEMCNT`, perf3 LABS):
    /// [LABS4, LABS12, SABS4, SABS12] — slots 120..=121
    /// (`W_MEMCNT_ABS` em `block.rs`).
    memcnt_abs_counts: [u64; 4],
    /// Contagem dinâmica dos loads absolutos por faixa de `disp`
    /// (`EMU_MEMCNT`, perf3 LABS): [NEG, R1, R2, R3] — slots 122..=123
    /// (`W_MEMCNT_ABS_RNG` em `block.rs`).
    memcnt_rng_counts: [u64; 4],
    /// Contagem dinâmica dos loads absolutos com `disp` > 0xFFFFFF
    /// (faixa R4 — slot 124..=125, `W_MEMCNT_ABS_R4` em `block.rs`).
    memcnt_r4_count: u64,
    /// Contagem dinâmica LNEG/LPOS_NO DOBRÁVEL (`EMU_MEMCNT`, perf4
    /// LNEG): [LNEG_FOLD_L, LPOS_FOLD_L, LNEG_FOLD_S, LPOS_FOLD_S] —
    /// slots 126..=127 (`W_MEMCNT_LNEG_FOLD` em `block.rs`).
    memcnt_lneg_fold_counts: [u64; 4],
    /// Contagem dinâmica LNEG/LPOS_NO FORA do alcance do fold
    /// (`EMU_MEMCNT`, perf4 LNEG): [LNEG_FAR_L, LPOS_FAR_L, LNEG_FAR_S,
    /// LPOS_FAR_S] — slots 128..=129 (`W_MEMCNT_LNEG_FAR`).
    memcnt_lneg_far_counts: [u64; 4],
    /// Contagem dinâmica movzx/movsx LNEG/LPOS_NO (`EMU_MEMCNT`, perf4
    /// LNEG): [ZX_LNEG_FOLD, ZX_LPOS_FOLD, ZX_LNEG_FAR, ZX_LPOS_FAR] —
    /// slots 130..=131 (`W_MEMCNT_ZX`).
    memcnt_zx_counts: [u64; 4],
    /// Histograma estático de endereços guest dos loads absolutos
    /// (sítios por endereço — ver `Block::labs_addrs`): concentração
    /// (poucos endereços quentes repetidos ou muitos?), despejado como
    /// `[labsaddrs]` (top 20) sob `EMU_PROF`.
    labs_addr_total: std::collections::HashMap<u32, u64>,
    /// Histograma dinâmico de execuções por bloco traduzido
    /// (`EMU_BLOCKHIST`, perf4 icache): ligado por `set_blockhist`.
    /// Cada bloco traduzido ganha um contador `u64` próprio (ver
    /// `blockhist_alloc`); o código gerado o incrementa no ponto de
    /// entrada comum (despachante E cadeia — ver `emit_blockhist_inc`
    /// em `block.rs`). Custo zero sem a env (nada é emitido).
    /// Despejado como `[blockhist]`.
    blockhist: bool,
    /// Contadores por bloco, em caixas fixas de 1024: o endereço de um
    /// contador nunca se move (a caixa é alocada uma vez), então o
    /// código gerado pode guardá-lo como imediato. `invalidate` zera
    /// todos e reinicia `blockhist_next`.
    blockhist_counts: Vec<Box<[u64; 1024]>>,
    /// Próximo slot livre de contador
    /// (`blockhist_counts[slot/1024][slot%1024]`).
    blockhist_next: u32,
}

/// Tamanho de cada chunk de código (1 MiB: cabe ~65 mil blocos pequenos).
#[cfg(target_arch = "aarch64")]
const CHUNK_SIZE: usize = 1 << 20;
/// Slot do array com o endereço do resolvedor (`chain_resolve`, 64 bits,
/// slots 18..=19; byte offset 72 — é o que o trampolim lê com
/// `ldr x9, [x0, #72]`). Ver `regs_to_array`.
const W_RESOLVER: usize = 18;
/// Slot 20 do array (`W_CHAIN_WROTE_MEM`, ver `block.rs`): flag pegajoso
/// que o epílogo/stub de cada bloco da cadeia grava quando o bloco escreve
/// na memória do guest. `run_block` lê depois da cadeia.
const W_CHAIN_WROTE_MEM: usize = 20;
/// Slot 118 do array (`W_MEMCNT`, u64 nos slots 118..=119, ver
/// `block.rs`): contador dinâmico de acessos à memória (`EMU_MEMCNT`),
/// empacotado em 4 pistas de 16 bits (L4 | L12<<16 | S4<<32 | S12<<48).
/// Deve bater com `block.rs`.
const W_MEMCNT: usize = 118;
/// Slots 120..=125 dos contadores dinâmicos absolutos (`EMU_MEMCNT`,
/// perf3 LABS — ver `block.rs`): 120..=121 = totais LABS/SABS por
/// tamanho, 122..=123 = faixas NEG/R1/R2/R3, 124..=125 = faixa R4.
/// Devem bater com `block.rs`.
const W_MEMCNT_ABS: usize = 120;
const W_MEMCNT_ABS_RNG: usize = 122;
const W_MEMCNT_ABS_R4: usize = 124;
/// Slots 126..=131 dos contadores dinâmicos LNEG/LPOS_NO (`EMU_MEMCNT`,
/// perf4 LNEG — ver `block.rs`): 126..=127 = FOLD loads/stores,
/// 128..=129 = FAR loads/stores, 130..=131 = movzx/movsx FOLD/FAR.
/// Devem bater com `block.rs`.
const W_MEMCNT_LNEG_FOLD: usize = 126;
const W_MEMCNT_LNEG_FAR: usize = 128;
const W_MEMCNT_ZX: usize = 130;
/// Slot 47 (`W_CHAIN_X87`): algum bloco da cadeia executou insn x87
/// (ver `block.rs`). Deve bater com `block.rs`.
#[allow(dead_code)]
const W_CHAIN_X87: usize = 47;
/// Slot 97 do array (`W_CF_IN`, ver `block.rs`): carry de entrada de um
/// `adc`/`sbb` (kinds `KIND_ADC`/`KIND_SBB`).
const W_CF_IN: usize = 97;
/// Slot 45 do array (`W_DYN_EXIT`, ver `block.rs`): saída dinâmica — o
/// resolvedor não remenda o elo (`bl` continua passando por ele).
const W_DYN_EXIT: usize = 45;
/// Slot 21 do array (`W_FLAG_SIZE`, ver `block.rs`): tamanho do operando
/// (1/2/4) do último flag-setter do despacho — escrito pelos emissores
/// cujos kinds leem o slot em `flags_to_x86` (adc/sbb e add/sub de 8/16
/// bits não o escrevem: o tamanho vem do kind). Não é zerado na
/// entrada; 0 ou outro valor = 4 na leitura (defesa).
const W_FLAG_SIZE: usize = 21;
/// Slot 10 do array (`W_KIND`, ver `block.rs`): kind do último
/// flag-setter do despacho (0 = nenhum executou). O `run_block` chama
/// `flags_to_x86` quando `sets_flags` do bloco de entrada é true OU o
/// slot é != 0; com kind 0 a conversão é um no-op (retorno cedo, sem
/// ler metadados) — tem que começar zerado.
const W_KIND: usize = 10;
/// Slot 13 do array (`W_FAULT_INFO`, ver `block.rs`): informação de
/// fault empacotada (não é mais escrita pelo guarda — o valor vem do
/// registro de sítios; o `run_block` só o lê como fallback defensivo
/// quando o PC do fault está antes do primeiro sítio, e 0 é o valor
/// documentado desse fallback). Tem que começar zerado.
const W_FAULT_INFO: usize = 13;
/// Slot 14 do array (`W_COUNT`, ver `block.rs`): contagem de instruções
/// executadas — o epílogo SOMA a contagem do bloco ao valor que já está
/// no slot, então tem que começar zerado.
const W_COUNT: usize = 14;
/// Slot 46 do array (`W_SAVED_MARK`, ver `block.rs`): ≠0 (0x100) = os
/// X19–X22 do chamador já foram salvos na pilha neste despacho. O
/// prólogo do bloco lê o slot e pula o save quando é diferente de 0 —
/// tem que começar zerado, senão o restore no RET leria lixo da pilha.
const W_SAVED_MARK: usize = 46;

/// Tamanho do array de estado que o código gerado recebe (`X0`).
///
/// Slots 0..=21: como antes (GPRs, eip, eflags, área de trabalho de flags,
/// `W_FLAG_SIZE`),
/// LR salvo, endereço do resolvedor, flag de escrita da cadeia).
/// Slots 22..=44: estado da FPU x87 (ver `fpu_to_array`/`array_to_fpu`).
/// Slots 45..=47: livres.
/// Slots 48..=79: registradores XMM (`xmm[i]` em 4 slots little-endian:
/// slot `48+4i+j` = palavra `j` de `xmm[i]`). A base 48 põe o byte 192
/// (múltiplo de 16) no início, então `LDR`/`STR Q` com imediato cobre
/// todos os XMM (192..=304) sem precisar de offset por registrador.
/// Slots 80..=95: registradores MMX (`mm[i]` em 2 slots little-endian:
/// baixo em `80+2i`, alto em `81+2i`).
/// Slot 96: `MXCSR`. Slot 97: `W_CF_IN` (carry de entrada adc/sbb;
/// remapeado de 21 no merge — 21 é `W_FLAG_SIZE`).
///
/// O XMM/MMX/MXCSR é sincronizado **sempre** (`regs_to_array`/
/// `array_to_regs`), ao contrário da FPU (só via `try_run_fpu`): um bloco
/// com SSE executa tanto pelo `try_run` quanto pelo `try_run_fpu`, e o
/// estado parcial num fault também volta certo.
/// Slots 118..=119: contador dinâmico de acessos à memória (`EMU_MEMCNT`,
/// perf3) — fora do layout original, p/ não colidir com nada (ver `W_MEMCNT`).
/// Slots 120..=125: contadores dinâmicos absolutos (`EMU_MEMCNT`, perf3
/// LABS — ver `W_MEMCNT_ABS*`): totais por tamanho + faixas de `disp`.
/// Slots 126..=131: contadores dinâmicos LNEG/LPOS_NO (`EMU_MEMCNT`,
/// perf4 LNEG — ver `W_MEMCNT_LNEG_FOLD`/`W_MEMCNT_LNEG_FAR`/
/// `W_MEMCNT_ZX`): FOLD/FAR loads/stores + movzx/movsx.
const REGARRAY_LEN: usize = 134;
/// Slots 104..=117: endereços das funções libm usadas pelas transcendentais
/// x87 (`emit_libm_call` em `block.rs`) e pelo `fprem` (`fmod`): sin, cos,
/// tan, atan2, log2, exp2, fmod — cada uma um `u64` em 2 slots
/// little-endian (baixo em `104+2i`, alto em `105+2i`). A base é PAR:
/// `ldr_x`/`str_x` exigem offset múltiplo de 8.
/// São os MESMOS `f64::sin`/`cos`/… que o interpretador chama:
/// a chamada é bit-idêntica por construção (mesma função, mesmo argumento,
/// mesma libm da plataforma — glibc aqui, bionic no Android).
const W_LIBM_SIN: usize = 104;
const W_LIBM_COS: usize = 106;
const W_LIBM_TAN: usize = 108;
const W_LIBM_ATAN2: usize = 110;
const W_LIBM_LOG2: usize = 112;
const W_LIBM_EXP2: usize = 114;
const W_LIBM_FMOD: usize = 116;
/// Slots 48..=79: os 8 registradores XMM, cada um em 4 slots.
const W_XMM_REGS: usize = 48;
/// Slots 80..=95: os 8 registradores MMX, cada um em 2 slots.
const W_MM_REGS: usize = 80;
/// Slot 96: `MXCSR`. Slot 97: `W_CF_IN` (carry de entrada adc/sbb;
/// remapeado de 21 no merge — 21 é `W_FLAG_SIZE`).
const W_MXCSR: usize = 96;
/// Slots 98..=102 (extensão p/ o sync lazy de XMM/MM no prólogo do
/// bloco SSE): flag "já sincronizado neste despacho" + ponteiros de
/// staging (XMM e MM) gravados pelo `run_block`.
const W_XMM_SYNCED: usize = 98;
const W_XMM_PTR_LO: usize = 99;
const W_XMM_PTR_HI: usize = 100;
const W_MM_PTR_LO: usize = 101;
const W_MM_PTR_HI: usize = 102;
/// Slot 103 (`W_FPU_SYNCED`, perf4-lazyfpu): flag "FPU já sincronizada
/// neste despacho" — o prólogo do bloco x87 chama o helper de sync lazy
/// quando está 0 e o helper o marca. Deve bater com `block.rs`.
const W_FPU_SYNCED: usize = 103;
/// Slots 16..=17 (`W_FPU_HELPER`, perf4-lazyfpu): endereço do helper do
/// sync lazy da FPU (`fpu_sync_lazy`, 64 bits), gravado pelo `run_block`
/// a cada despacho. Eram o LR salvo (`W_SAVED_LR`) no layout antigo do
/// `emit_chain` e estavam mortos desde então. Deve bater com `block.rs`.
const W_FPU_HELPER: usize = 16;
/// Slots 132..=133 (`W_EPOCH_TABLE`, Fase 4/ACHADO-012): ponteiro p/ a
/// tabela de épocas por página, gravado pelo `run_block` a cada
/// despacho (0 sem tabela); o prólogo do bloco o carrega em X24 e os
/// stores guest bumpam `epoch[ea>>12]` direto. Deve bater com
/// `block.rs`.
const W_EPOCH_TABLE: usize = 132;
/// Slots 22..=37: os 8 registradores físicos da FPU, cada um um `f64` em 2
/// slots little-endian (baixo em `22+2p`, alto em `23+2p`).
const W_FPU_REGS: usize = 22;
/// Slot 38: `top` da pilha x87 (0..=7).
const W_FPU_TOP: usize = 38;
/// Slot 39: máscara de tags — bit `p` = 1 se o registrador físico `p` está
/// vazio.
const W_FPU_TAGS: usize = 39;
/// Slot 40: control word. Slot 41: status word.
const W_FPU_CONTROL: usize = 40;
const W_FPU_STATUS: usize = 41;
/// Slots 42..=44: `data_ptr`, `ip`, `opcode` (para `fstenv`/`fldenv`; o
/// interpretador nunca os escreve hoje, mas o round-trip é completo).
const W_FPU_DATA_PTR: usize = 42;
const W_FPU_IP: usize = 43;
const W_FPU_OPCODE: usize = 44;

/// Tamanho do trampolim de encadeamento no início de cada chunk (2
/// instruções, alinhado a 16): os primeiros 16 bytes de cada chunk são
/// reservados para ele; nenhum bloco é alocado ali.
///
/// **Por que um trampolim:** o `bl` da sequência de encadeamento precisa
/// chamar o resolvedor (`chain_resolve`, no `.text` do binário), mas sob
/// QEMU o binário e os chunks ficam a **trilhões** de distância (medido
/// 2026-12-08: resolvedor em `0xaaaaaab0a8dc`, chunk em
/// `0x4001198520a0`) — muito além dos ±128 MiB de um `bl`. Sem o
/// trampolim, o `compile()` trocava todo `bl` por um `b` ao `ret` e
/// NENHUM encadeamento acontecia (o `chain_resolve` nunca era chamado;
/// os despachos medidos eram só blocos quentes mais longos). O trampolim
/// fica no MESMO chunk que o bloco (o `bl` até ele é sempre curto, <1
/// MiB) e salta para o resolvedor por um endereço lido do array
/// (`ldr x9, [x0, #72]` + `br x9`) — alcance ilimitado. O `br` não toca
/// em `X30` nem em `X3` (o endereço do `bl`, que o resolvedor usa para
/// remendar), então o resolvedor volta com `ret` para o bloco como se
/// tivesse sido chamado direto. `X9` é caller-saved e morto nesse ponto.
#[cfg(target_arch = "aarch64")]
const TRAMPOLINE_SIZE: usize = 16;
/// `ldr x9, [x0, #72]` — lê o endereço do resolvedor dos slots 18..=19
/// do array. Codificação conferida contra `aarch64-linux-gnu-as`.
#[cfg(target_arch = "aarch64")]
const TRAMPOLINE_LDR: u32 = 0xF940_2409;
/// `br x9` — salta para o resolvedor. Codificação conferida contra o as.
#[cfg(target_arch = "aarch64")]
const TRAMPOLINE_BR: u32 = 0xD61F_0120;
/// Alinhamento de cada bloco dentro do chunk.
#[cfg(target_arch = "aarch64")]
const BLOCK_ALIGN: usize = 16;
/// Teto de blocos vivos antes de limpar o cache.
///
/// Com ~2 instruções por bloco, o jogo gera milhões de blocos; sem teto o RSS
/// cresceria sem parar. Ao atingir o teto, o cache é invalidado (os chunks são
/// liberados e os blocos recompilados sob demanda) — mantém a memória limitada
/// com custo só de recompilação.
const MAX_BLOCKS: usize = 400_000;

/// Tamanho da tabela de cache direto (potência de 2). Era 16384: com
/// centenas de milhares de blocos distintos, colisões constantes faziam o
/// mesmo EIP recompilar a cada visita (o slot guardava outro bloco) e o
/// `Vec` crescia com duplicados até o teto — tempestade de recompilação
/// no meio da fase de render. 512k slots (2 MiB de tabela) cortam as
/// colisões por ~32×.
const CACHE_SLOTS: usize = 524288;
/// Valor sentinela "vazio" na tabela.
const CACHE_EMPTY: u32 = u32::MAX;

/// Contexto de retorno usado pelo handler de SIGSEGV: `jmp_save` grava aqui e
/// o handler faz `jmp_back` para cá. Só é válido durante `try_run`.
/// 512 bytes: folga para o `jmp_buf` do bionic (o da glibc tem 192).
#[cfg(target_arch = "aarch64")]
static mut JMP_BUF: [u8; 512] = [0; 512];
/// PC da instrução host que faltou (gravado pelo handler via ucontext;
/// lido pelo `run_block` p/ achar o sítio de fault — ver `fault_sites`).
static mut FAULT_PC: u64 = 0;
/// X23 (contador da cadeia) no momento do fault, capturado pelo handler
/// do ucontext — o `covered` do fault é este valor + o prefixo do bloco.
static mut FAULT_COUNT: u64 = 0;
/// Profundidade de execução JIT (o handler só age se > 0).
#[cfg(target_arch = "aarch64")]
static mut JIT_ACTIVE: u32 = 0;
/// O `Jit` cuja execução está em curso (só válido durante `run_block`).
/// O resolvedor de encadeamento (`chain_resolve`), chamado pelo código
/// gerado, lê o cache por aqui — o mesmo padrão dos estáticos acima
/// (execução single-thread; `run_block` seta antes de chamar o código e
/// limpa ao voltar).
#[cfg(target_arch = "aarch64")]
static mut CHAIN_JIT: *const Jit = core::ptr::null();
/// FPU do guest durante `run_block` (mesmo padrão do `CHAIN_JIT`): o
/// `chain_resolve` sincroniza os slots 22..=44 ao entrar no primeiro bloco
/// x87 de uma cadeia cujo bloco de entrada não tinha x87. Nulo quando o
/// chamador não forneceu FPU (`try_run` sem `try_run_fpu`) — nesse caso o
/// resolvedor recusa encadear para bloco x87.
#[cfg(target_arch = "aarch64")]
static mut CHAIN_FPU: *mut emu_cpu::x87::Fpu = core::ptr::null_mut();

/// Entrada do cache direto-mapeado do resolvedor (ver `Jit::resolve_cache`).
///
/// `kind` classifica o desfecho do caminho lento (p/ decompor o caminho
/// rápido por tipo — diagnóstico perf3-dispatch): 0 = vazio, 1 = recusa
/// (alvo nulo), 2 = saída dinâmica, 3 = alvo regalloc, 4 = x87 sem remendo
/// (veneno), 5 = `b` já remendado, 6 = sucesso (remendado ou fora de
/// alcance). `setup` é o endereço do SETUP da aresta (p/ o caminho rápido
/// dizer se o `b` em memória ainda aponta p/ o SETUP ou já foi remendado).
#[derive(Clone, Copy)]
struct ResolveEntry {
    bl: u64,
    eip: u32,
    epoch: u32,
    /// Época da página seguinte à do alvo (blocos que cruzam 4 KiB).
    epoch2: u32,
    gen: u64,
    target: *mut u8,
    writes: bool,
    has_x87: bool,
    is_dyn: bool,
    valid: bool,
    kind: u8,
    setup: u64,
}
const RK_REFUSE: u8 = 1;
const RK_DYN: u8 = 2;
const RK_REGALLOC: u8 = 3;
const RK_X87POISON: u8 = 4;
const RK_PATCHED: u8 = 5;
const RK_OK: u8 = 6;
impl ResolveEntry {
    const EMPTY: Self = ResolveEntry {
        bl: 0,
        eip: 0,
        epoch: 0,
        epoch2: 0,
        gen: 0,
        target: core::ptr::null_mut(),
        writes: false,
        has_x87: false,
        is_dyn: false,
        valid: false,
        kind: 0,
        setup: 0,
    };
}

/// Sync lazy da FPU (perf4-lazyfpu): chamado pelo prólogo de um bloco x87
/// quando o flag `W_FPU_SYNCED` (slot 103) ainda está 0 — no máximo 1×
/// por despacho. Copia o estado da FPU do guest (`CHAIN_FPU`) para os
/// slots 22..=44 do array e marca o flag. Sem FPU (`CHAIN_FPU` nulo) é
/// um no-op que só marca o flag (o prólogo só existe em blocos compilados
/// com FPU; o `try_run` sem FPU recusa blocos x87, mas um falso positivo
/// do pré-scan pode emitir o prólogo num bloco sem x87 — o no-op cobre
/// esse caso). Devolve o array (o prólogo usa X0 depois da chamada).
#[cfg(target_arch = "aarch64")]
unsafe extern "C" fn fpu_sync_lazy(array: *mut u32) -> *mut u32 {
    // SAFETY: chamado só pelo código gerado durante `run_block`, com o
    // array do despacho e `CHAIN_FPU` apontando para a FPU viva (ou nulo).
    unsafe {
        if !CHAIN_FPU.is_null() {
            fpu_to_array(&*CHAIN_FPU, array);
        }
        // Libm das transcendentais: só quem entra em x87 paga os 14
        // stores (antes: todo despacho, via `regs_to_array`).
        write_libm_slots(array);
        *array.add(W_FPU_SYNCED) = 1;
        array
    }
}

/// Resolve um elo de encadeamento: o código gerado chama com o EIP-alvo já
/// no slot 8 do array (`array[8]`) e o endereço do `bl` em `bl_addr`
/// (passado em `X3` pelo `adr` da sequência de encadeamento).
///
/// Devolve o endereço do código do bloco-alvo, ou nulo se não der para
/// encadear (alvo não compilado, página reescrita, último flag-setter que
/// preserva flags, ou encadeamento desligado). Quando o alvo é válido, o
/// `bl` é **remendado para um `b` direto** ao alvo — nas próximas execuções
/// a aresta não passa mais pelo Rust.
///
/// # Safety
/// Só pode ser chamado pelo código gerado durante `run_block` (quando
/// `CHAIN_JIT` aponta para o `Jit` vivo). `array` deve apontar para o array
/// de registradores e `bl_addr` para um `bl` emitido pela sequência de
/// encadeamento.
#[cfg(target_arch = "aarch64")]
unsafe extern "C" fn chain_resolve(
    array: *mut u32,
    _mem_base: *mut u8,
    _fs_ptr: *mut u8,
    bl_addr: u64,
    _save_fs: u64,
    _save_array: u64,
    _save_mem: u64,
    setup_addr: u64,
) -> *mut u8 {
    // Wrapper de perfil: amostra 1 a cada 1024 chamadas (mesmo padrão
    // dos syncs), descontando o custo de um par vazio de relógios p/
    // não inflar a estimativa com o overhead do próprio `Instant::now`
    // (viés = custo × nº de chamadas, ~1s em 57M chamadas sem desconto).
    unsafe {
        if !CHAIN_JIT.is_null() {
            let jit = &*CHAIN_JIT;
            if jit.prof && (jit.resolve_calls.get() & 1023) == 0 {
                let a = std::time::Instant::now();
                let b = std::time::Instant::now();
                let clock_cost = b.duration_since(a).as_nanos() as u64;
                let t0 = std::time::Instant::now();
                let r = chain_resolve_inner(
                    array, _mem_base, _fs_ptr, bl_addr, _save_fs, _save_array, _save_mem,
                    setup_addr,
                );
                let d = t0.elapsed().as_nanos() as u64;
                let extra = d.saturating_sub(clock_cost) * 1024;
                jit.prof_resolve_ns.set(jit.prof_resolve_ns.get() + extra);
                if jit.prof_last_fast.get() {
                    jit.prof_resolve_fast_ns
                        .set(jit.prof_resolve_fast_ns.get() + extra);
                } else {
                    jit.prof_resolve_slow_ns
                        .set(jit.prof_resolve_slow_ns.get() + extra);
                }
                return r;
            }
        }
        chain_resolve_inner(
            array, _mem_base, _fs_ptr, bl_addr, _save_fs, _save_array, _save_mem, setup_addr,
        )
    }
}

#[cfg(target_arch = "aarch64")]
unsafe fn chain_resolve_inner(
    array: *mut u32,
    _mem_base: *mut u8,
    _fs_ptr: *mut u8,
    bl_addr: u64,
    _save_fs: u64,
    _save_array: u64,
    _save_mem: u64,
    setup_addr: u64,
) -> *mut u8 {
    // SAFETY: chamado só pelo código gerado durante `run_block`.
    unsafe {
        if CHAIN_JIT.is_null() {
            return core::ptr::null_mut();
        }
        let jit = &*CHAIN_JIT;
        if jit.prof {
            jit.prof_last_fast.set(false);
        }
        jit.resolve_calls.set(jit.resolve_calls.get() + 1);
        if !jit.chaining {
            return core::ptr::null_mut();
        }
        let target_eip = *array.add(8);
        // Época atual da página do alvo (0 sem tabela, nos testes) — usada
        // pelo cache abaixo e pela checagem de época do caminho lento.
        let cur_epoch = jit.epoch_at(target_eip as usize / 4096);
        // Época da página seguinte (bloco-alvo pode cruzar 4 KiB).
        let cur_epoch2 = jit.epoch_at(target_eip as usize / 4096 + 1);
        let cache_idx = (((bl_addr >> 2) as u32) ^ target_eip.rotate_left(17)) as usize & 4095;
        {
            let cache = &mut *jit.resolve_cache.get();
            let ent = cache[cache_idx];
            if ent.valid
                && ent.gen == jit.resolve_gen.get()
                && ent.bl == bl_addr
                && ent.eip == target_eip
                && ent.epoch == cur_epoch
                && ent.epoch2 == cur_epoch2
            {
                // Caminho rápido: recusa permanente, saída dinâmica
                // repetida ou sucesso já validado pelo caminho lento
                // (alvo regalloc/fora de alcance/já remendado — a 1ª
                // passagem lenta grava a entrada; época+geração
                // invalidam como antes) — replica os efeitos laterais
                // do caminho lento.
                if *array.add(W_DYN_EXIT) != 0 {
                    *array.add(W_DYN_EXIT) = 0;
                }
                if ent.has_x87 {
                    if CHAIN_FPU.is_null() {
                        return core::ptr::null_mut();
                    }
                    jit.chain_has_x87.set(true);
                }
                if ent.writes {
                    jit.chain_wrote_mem.set(jit.chain_wrote_mem.get() | ent.writes);
                }
                jit.resolve_fast.set(jit.resolve_fast.get() + 1);
                if ent.target.is_null() {
                    jit.resolve_fast_null
                        .set(jit.resolve_fast_null.get() + 1);
                }
                match ent.kind {
                    RK_REFUSE => jit
                        .resolve_fast_refuse
                        .set(jit.resolve_fast_refuse.get() + 1),
                    RK_DYN => jit.resolve_fast_dyn.set(jit.resolve_fast_dyn.get() + 1),
                    RK_REGALLOC => jit
                        .resolve_fast_regalloc
                        .set(jit.resolve_fast_regalloc.get() + 1),
                    RK_X87POISON => jit
                        .resolve_fast_x87poison
                        .set(jit.resolve_fast_x87poison.get() + 1),
                    RK_PATCHED => jit
                        .resolve_fast_patched
                        .set(jit.resolve_fast_patched.get() + 1),
                    _ => {
                        jit.resolve_fast_ok.set(jit.resolve_fast_ok.get() + 1);
                        let mut ring = jit.resolve_fast_bl_ring.get();
                        ring[jit.resolve_fast_bl_idx.get() % 8] = bl_addr;
                        jit.resolve_fast_bl_ring.set(ring);
                        jit.resolve_fast_bl_idx
                            .set(jit.resolve_fast_bl_idx.get() + 1);
                    }
                }
                // Diagnóstico: o `b` em memória ainda aponta p/ o SETUP
                // (o remendo não aconteceu/não valeu) ou já foi remendado
                // (a chamada é espúria — a execução divergiu da memória)?
                let w = core::ptr::read_unaligned(bl_addr as *const u32);
                if (w >> 26) == 0b000101 {
                    let off = ((w & 0x03FF_FFFF) as i32) << 6 >> 6;
                    let cur = (bl_addr as isize).wrapping_add((off as isize) * 4) as u64;
                    if cur == ent.setup {
                        jit.resolve_fast_word_setup
                            .set(jit.resolve_fast_word_setup.get() + 1);
                    } else {
                        jit.resolve_fast_word_patched
                            .set(jit.resolve_fast_word_patched.get() + 1);
                    }
                } else {
                    jit.resolve_fast_word_other
                        .set(jit.resolve_fast_word_other.get() + 1);
                }
                if jit.prof {
                    jit.prof_last_fast.set(true);
                }
                return ent.target;
            }
        }
        // Classifica o miss do cache (diagnóstico perf3-dispatch): 1ª vez
        // (slot vazio/geração velha), colisão (outra aresta ocupa o slot)
        // ou época (mesma aresta, página reescrita desde o cache).
        {
            let cache = &*jit.resolve_cache.get();
            let prev = cache[cache_idx];
            let gen = jit.resolve_gen.get();
            if !prev.valid || prev.gen != gen {
                jit.resolve_slow_first
                    .set(jit.resolve_slow_first.get() + 1);
            } else if prev.bl == bl_addr && prev.eip == target_eip {
                jit.resolve_slow_epoch
                    .set(jit.resolve_slow_epoch.get() + 1);
            } else {
                jit.resolve_slow_collide
                    .set(jit.resolve_slow_collide.get() + 1);
            }
        }
        let s = slot(target_eip);
        let cached = jit.table[s];
        if cached == CACHE_EMPTY {
            jit.resolve_no_cache.set(jit.resolve_no_cache.get() + 1);
            return core::ptr::null_mut();
        }
        let c = &jit.blocks[cached as usize];
        if c.eip != target_eip {
            jit.resolve_null_eip.set(jit.resolve_null_eip.get() + 1);
            return core::ptr::null_mut();
        }
        if c.has_x87 {
            jit.resolve_target_x87
                .set(jit.resolve_target_x87.get() + 1);
        }
        // Remendo p/ o RET de um elo recusado (perf4-resolves): um elo
        // recusado volta ao despachante em TODA travessia — o resolvedor
        // só repetiria o mesmo "não". Em vez de pagar a chamada, remapeia
        // o `b` antecipado p/ o RET do próprio elo. No layout do
        // `emit_chain` o RET é a instrução seguinte ao `b`, logo
        // `ret_pos == bl_addr + 4` e o `b` remendado é `b +1`
        // (0x14000001). O RET descarrega o contador, grava o EIP
        // estático no slot 8 (ou preserva o dinâmico, já gravado pelo
        // braço de saída) e devolve ao despachante — exatamente o
        // desfecho do `null` do resolvedor, sem a chamada. Só em
        // travessia ESTÁTICA (`W_DYN_EXIT == 0`): numa saída dinâmica o
        // mesmo `bl` pode ir p/ alvos diferentes e um alvo futuro pode
        // ser encadeável — aí só cacheia a recusa (por eip), como antes.
        // O remendo é permanente p/ o elo: se o alvo for descartado e
        // recompilado encadeável, o elo continua voltando ao despachante
        // (correto — o despachante resolve o eip fresco — só perde o
        // encadeamento; `discard_epoch=0` em todos os runs medidos, e o
        // `unpatch_links_to` não o restaura porque o alvo do `b` é o RET
        // do próprio bloco, não o bloco descartado). Se o `b` já não
        // aponta p/ o SETUP, não toca em nada — só cacheia.
        let patch_ret = || {
            if *array.add(W_DYN_EXIT) == 0 {
                let word = core::ptr::read_unaligned(bl_addr as *const u32);
                if (word >> 26) == 0b000101 {
                    let off = ((word & 0x03FF_FFFF) as i32) << 6 >> 6;
                    let cur = (bl_addr as isize).wrapping_add((off as isize) * 4);
                    if cur as u64 == setup_addr {
                        let waddr = jit.write_ptr(bl_addr as *mut u8);
                        core::ptr::write_unaligned(waddr as *mut u32, 0x1400_0001u32);
                        jit.resolve_ret_patches
                            .set(jit.resolve_ret_patches.get() + 1);
                        flush_icache(bl_addr as *mut u8, 4);
                    }
                }
            }
            let cache = &mut *jit.resolve_cache.get();
            cache[cache_idx] = ResolveEntry {
                bl: bl_addr,
                eip: target_eip,
                epoch: cur_epoch,
                epoch2: cur_epoch2,
                gen: jit.resolve_gen.get(),
                target: core::ptr::null_mut(),
                writes: false,
                has_x87: false,
                is_dyn: false,
                valid: true,
                kind: RK_REFUSE,
                setup: setup_addr,
            };
        };
        // O alvo não pode ter `imul`/`inc`/`dec` como PRIMEIRO flag-setter:
        // essas instruções preservam parte das flags (SF/ZF/AF/PF no `imul`,
        // CF no `inc`/`dec`), e o `flags_to_x86` no fim da cadeia as
        // reconstruiria a partir das flags de entrada da cadeia (obsoletas).
        // Um bloco assim só é seguro como PRIMEIRO da cadeia (entrada pelo
        // despachante, com as flags corretas) — nunca como alvo. Como os
        // guardas do tradutor terminam o bloco antes de um `imul`/`inc`/`dec`
        // quando já houve flags no bloco, um `imul`/`inc`/`dec` é sempre o
        // primeiro flag-setter do seu bloco — recusar pelo primeiro fecha o
        // buraco também no caminho de fault.
        // `fcomi`/`fucomi` (rodada 11) entram na mesma lista: preservam
        // SF/AF, e o guarda do tradutor só commita quando o `fcomi` NÃO é
        // o primeiro flag-setter do bloco — como primeiro, o slot 9 no fim
        // da cadeia seria o de entrada (obsoleto se um bloco anterior
        // mexeu em SF/AF). (O `sahf` tem o mesmo buraco pré-existente e
        // não está na lista — follow-up, fora do escopo desta rodada.)
        if c.first_flag_kind == KIND_IMUL
            || c.first_flag_kind == KIND_INC
            || c.first_flag_kind == KIND_DEC
            || c.first_flag_kind == KIND_FCOMI
            || c.first_flag_kind == KIND_BT
            || c.first_flag_kind == KIND_BSF
            // `rol/ror` por CL preserva as flags quando n=0 (rodada 2):
            // como primeiro setter, o fim da cadeia reconstruiria do
            // slot 9 de entrada (obsoleto) — recusa como bt/bsf.
            || c.first_flag_kind == KIND_ROL_CL
            || c.first_flag_kind == KIND_ROR_CL
        {
            jit.resolve_refuse_flagkind
                .set(jit.resolve_refuse_flagkind.get() + 1);
            patch_ret();
            return core::ptr::null_mut();
        }
        // Idem para `jcc` decidido pelo slot de EFLAGS de entrada: numa
        // cadeia o slot 9 ainda guarda as flags de entrada da CADEIA, não
        // as do bloco anterior. Como primeiro da cadeia (despachante) o
        // slot é regenerado de `regs.eflags` a cada despacho — seguro.
        if c.entry_eflags {
            jit.resolve_refuse_entry_eflags
                .set(jit.resolve_refuse_entry_eflags.get() + 1);
            patch_ret();
            return core::ptr::null_mut();
        }
        // Época da página do alvo: se o jogo reescreveu o código desde a
        // compilação, o bloco está obsoleto (auto-patch). Sem tabela
        // (testes), pula a checagem — a arena é estática no teste.
        if c.dead
            || (!jit.epoch_table.is_null()
                && (cur_epoch != c.page_epoch
                    || c.page_epoch2.is_some_and(|e2| {
                        jit.epoch_at((c.eip as usize + c.x86_len as usize - 1) / 4096) != e2
                    })))
        {
            jit.resolve_null_epoch.set(jit.resolve_null_epoch.get() + 1);
            return core::ptr::null_mut();
        }
        // Alvo x87: os slots da FPU são sincronizados pelo `run_block` no
        // início de TODO despacho com FPU (custo aceito em troca de poder
        // remendar arestas x87 — antes cada salto para bloco x87 pagava
        // esta chamada ao resolvedor, ~12M vezes no Antz). Sem FPU
        // fornecida (`try_run` seco), recusa o elo: o bloco leria slots
        // zerados. `chain_has_x87` continua marcado p/ o caminho de volta
        // (o slot 47 W_CHAIN_X87 cobre os elos remendados).
        if c.has_x87 {
            if CHAIN_FPU.is_null() {
                return core::ptr::null_mut();
            }
            jit.chain_has_x87.set(true);
        }
        // Alvo regalloc SEMPRE entra pelo ptr (prólogo recarrega EAX–EBX
        // dos slots): assim nenhum estado "registradores vivos" precisa
        // ser mantido entre elos — arestas remendadas BL->B contornam este
        // resolvedor (ex.: regalloc->não-regalloc remendada), e um flag
        // stale fazia um elo não-regalloc->regalloc entrar pela chain_ptr
        // com X19–X22 velhos (corrupção de heap determinística no Antz,
        // 2026-12-10). O custo é 4 `ldr` no prólogo do alvo. Arestas p/
        // regalloc SÃO remendadas (abaixo, p/ o `ptr`) desde perf4-resolves:
        // o spill antes do `b` antecipado (2026-12-10) descarrega os sujos
        // com a mesma máscara do SETUP, então o prólogo recarrega valores
        // frescos; o alvo nunca lê flags de entrada (recusa por
        // `first_flag_kind`/`entry_eflags` acima), então o NZCV vivo no
        // caminho remendado (vs. clobberado pelo `bl` no caminho lento)
        // não muda nada.
        let target_is_regalloc = c.regalloc;
        let target = if target_is_regalloc { c.ptr } else { c.chain_ptr };
        // A cadeia pode escrever memória neste bloco — o verificador
        // (`skip_cmp`) precisa saber da cadeia inteira, não só do bloco de
        // entrada (falso positivo em 0x55acf9). `Cell`, então funciona por
        // referência compartilhada mesmo com `c` vivo.
        jit.chain_wrote_mem
            .set(jit.chain_wrote_mem.get() | c.writes_mem);
        // Saída dinâmica (`ret`/`jmp [mem]`): devolve o alvo DESTE despacho
        // sem remendar o `bl` — o mesmo local pode ir para alvos diferentes
        // (retornos de funções diferentes chamam o mesmo epílogo). O
        // marcador é limpo para o próximo elo (estático) poder remendar.
        if unsafe { *array.add(W_DYN_EXIT) != 0 } {
            unsafe { *array.add(W_DYN_EXIT) = 0 };
            jit.resolve_dynexit.set(jit.resolve_dynexit.get() + 1);
            let cache = &mut *jit.resolve_cache.get();
            cache[cache_idx] = ResolveEntry {
                bl: bl_addr,
                eip: target_eip,
                epoch: cur_epoch,
                epoch2: cur_epoch2,
                gen: jit.resolve_gen.get(),
                target,
                writes: c.writes_mem,
                has_x87: c.has_x87,
                is_dyn: true,
                valid: true,
                kind: RK_DYN,
                setup: setup_addr,
            };
            return target;
        }
        // O ponto remendável é o `b` ANTECIPADO (`bl_addr`): inicialmente
        // aponta para o SETUP; remendar = remapear esse `b` p/ o alvo (o
        // caminho quente vira só limite+`b`, sem os saves do SETUP). Se o
        // `b` já aponta p/ outro lugar, a aresta foi remendada antes
        // (defensivo: arestas remendadas não passam pelo resolvedor).
        let word = core::ptr::read_unaligned(bl_addr as *const u32);
        if c.has_x87 && jit.x87_patch_poisoned.get() {
            // x87 com despacho sem FPU já visto: devolve o alvo sem
            // remendar. Cacheia o sucesso: as próximas chamadas desta
            // aresta caem no caminho rápido (mesmo ponteiro devolvido).
            jit.resolve_x87_unpatched.set(jit.resolve_x87_unpatched.get() + 1);
            let cache = &mut *jit.resolve_cache.get();
            cache[cache_idx] = ResolveEntry {
                bl: bl_addr,
                eip: target_eip,
                epoch: cur_epoch,
                epoch2: cur_epoch2,
                gen: jit.resolve_gen.get(),
                target,
                writes: c.writes_mem,
                has_x87: c.has_x87,
                is_dyn: false,
                valid: true,
                kind: RK_X87POISON,
                setup: setup_addr,
            };
            return target;
        }
        // Alvo regalloc: cai no remendo normal abaixo, com `target` =
        // `c.ptr` (perf4-resolves — antes este braço retornava sem
        // remendar). O `unpatch_links_to` restaura o elo p/ o SETUP se o
        // alvo for descartado (o `b` aponta p/ dentro do bloco alvo).
        if (word >> 26) == 0b000101 {
            let off = ((word & 0x03FF_FFFF) as i32) << 6 >> 6;
            let cur = (bl_addr as isize).wrapping_add((off as isize) * 4);
            if cur as u64 != setup_addr {
                // Já remendado: devolve o alvo atual do `b` (e cacheia
                // p/ as próximas — ex.: após um unpatch por veneno x87).
                let cache = &mut *jit.resolve_cache.get();
                cache[cache_idx] = ResolveEntry {
                    bl: bl_addr,
                    eip: target_eip,
                    epoch: cur_epoch,
                    epoch2: cur_epoch2,
                    gen: jit.resolve_gen.get(),
                    target: cur as *mut u8,
                    writes: c.writes_mem,
                    has_x87: c.has_x87,
                    is_dyn: false,
                    valid: true,
                    kind: RK_PATCHED,
                setup: setup_addr,
                };
                return cur as *mut u8;
            }
            // Não remendado (aponta p/ o SETUP): remapeia p/ o alvo (mesmo
            // campo de offset de 26 bits, ±128 MiB). `bl_addr` é endereço
            // de EXECUÇÃO — escrita via mapeamento RW do chunk.
            let off = (target as isize - bl_addr as isize) / 4;
            if (-(1 << 25)..(1 << 25)).contains(&off) {
                let b = 0x1400_0000u32 | ((off as u32) & 0x03FF_FFFF);
                let waddr = jit.write_ptr(bl_addr as *mut u8);
                core::ptr::write_unaligned(waddr as *mut u32, b);
                if c.has_x87 {
                    jit.x87_patches.borrow_mut().push((bl_addr as usize, word));
                }
                jit.resolve_patches.set(jit.resolve_patches.get() + 1);
                flush_icache(bl_addr as *mut u8, 4);
            } else {
                jit.resolve_patch_oor
                    .set(jit.resolve_patch_oor.get() + 1);
            }
        } else {
            jit.resolve_null_word.set(jit.resolve_null_word.get() + 1);
            return core::ptr::null_mut();
        }
        // Sucesso (remendado ou fora do alcance do `b`): cacheia p/
        // as próximas chamadas caírem no caminho rápido.
        let cache = &mut *jit.resolve_cache.get();
        cache[cache_idx] = ResolveEntry {
            bl: bl_addr,
            eip: target_eip,
            epoch: cur_epoch,
            epoch2: cur_epoch2,
            gen: jit.resolve_gen.get(),
            target,
            writes: c.writes_mem,
            has_x87: c.has_x87,
            is_dyn: false,
            valid: true,
            kind: RK_OK,
            setup: setup_addr,
        };
        target
    }
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    // A glibc não exporta o símbolo `sigsetjmp`: no <setjmp.h> ele é uma
    // macro para `__sigsetjmp`, que é o símbolo real em libc.so.6. Sem o
    // link_name o link falha em AArch64 (só aparece lá, porque este bloco
    // é cfg(aarch64) — em x86_64 nem é compilado).
    // No Android este caminho NÃO é usado (ver `jmp_save`/`jmp_back`): o
    // bionic não exporta `__sigsetjmp` e a .so nem carrega no celular
    // (dlopen: cannot locate symbol "__sigsetjmp").
    #[cfg(not(target_os = "android"))]
    #[link_name = "__sigsetjmp"]
    fn sigsetjmp(env: *mut libc::c_void, savemask: libc::c_int) -> libc::c_int;
    #[cfg(not(target_os = "android"))]
    fn siglongjmp(env: *mut libc::c_void, val: libc::c_int) -> !;
    // Android: o bionic exporta `setjmp`/`longjmp` (símbolos simples), mas
    // não `__sigsetjmp` — ver `jmp_save`. (O crate `libc` não expõe
    // `setjmp`/`longjmp`, por isso são declarados aqui.)
    #[cfg(target_os = "android")]
    fn setjmp(env: *mut libc::c_void) -> libc::c_int;
    #[cfg(target_os = "android")]
    fn longjmp(env: *mut libc::c_void, val: libc::c_int) -> !;
}

/// Salva o contexto de retorno do handler de SIGSEGV (`sigsetjmp(jb, 0)`).
/// No Android usa o `setjmp` puro: o bionic não exporta `__sigsetjmp`, e
/// savemask=0 é exatamente a semântica do `setjmp` (não salva a máscara de
/// sinais). O buffer é zerado, então `siglongjmp` também nunca restauraria
/// máscara — `setjmp`/`longjmp` são semanticamente idênticos aqui.
#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn jmp_save(jb: *mut libc::c_void) -> libc::c_int {
    #[cfg(target_os = "android")]
    unsafe {
        setjmp(jb)
    }
    #[cfg(not(target_os = "android"))]
    unsafe {
        sigsetjmp(jb, 0)
    }
}

/// Retorna ao contexto salvo por `jmp_save` (`siglongjmp(jb, val)`; no
/// Android, `longjmp` — ver `jmp_save`).
#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn jmp_back(jb: *mut libc::c_void, val: libc::c_int) -> ! {
    #[cfg(target_os = "android")]
    unsafe {
        longjmp(jb, val)
    }
    #[cfg(not(target_os = "android"))]
    unsafe {
        siglongjmp(jb, val)
    }
}

/// Handler de SIGSEGV/SIGBUS durante a execução JIT.
#[cfg(target_arch = "aarch64")]
extern "C" fn jit_sigsegv(_sig: libc::c_int, _info: *mut libc::siginfo_t, ctx: *mut libc::c_void) {
    // SAFETY: `JMP_BUF`/`JIT_ACTIVE` são estáticos do processo; a leitura é
    // atômica o suficiente para um sinal síncrono na mesma thread.
    unsafe {
        if JIT_ACTIVE > 0 {
            JIT_ACTIVE = 0;
            if !ctx.is_null() {
                // PC da insn faulting: chave p/ o registro de sítios.
                let uctx = &*(ctx as *const libc::ucontext_t);
                FAULT_PC = uctx.uc_mcontext.pc;
                FAULT_COUNT = uctx.uc_mcontext.regs[23];
            }
            jmp_back(std::ptr::addr_of_mut!(JMP_BUF) as *mut libc::c_void, 1);
        }
    }
    // Fault fora do JIT: restaura o comportamento padrão (aborta).
    unsafe {
        libc::signal(libc::SIGSEGV, libc::SIG_DFL);
        libc::signal(libc::SIGBUS, libc::SIG_DFL);
    }
}

impl Default for Jit {
    fn default() -> Self {
        Self::new()
    }
}

/// Índice na tabela de cache para um `eip`.
fn slot(eip: u32) -> usize {
    // Mistura o `eip` para espalhar melhor (endereços alinhados).
    ((eip >> 1) ^ (eip >> 13)) as usize & (CACHE_SLOTS - 1)
}

/// Resultado detalhado da última sondagem do JIT.
///
/// O `eprintln` do probe não chega ao logcat no Android — o teste no
/// aparelho era cego. Pior: a única linha visível, o `readback` do app, é
/// logada ANTES do `nativeStart` rodar o probe, então sempre mostra o
/// valor inicial `effective=interpreter`. Por isso o probe guarda o
/// resultado aqui e o JNI o expõe por `nativeJitStatus()` para o app logar:
/// qual método funcionou (`memfd`/`ashmem`/`rwx`) ou o errno de cada
/// método que falhou.
static PROBE_DETAIL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn store_probe_detail(detail: &str) {
    let mut slot = PROBE_DETAIL.lock().unwrap_or_else(|e| e.into_inner());
    *slot = Some(detail.to_string());
}

/// Resultado detalhado da última sondagem (ver `PROBE_DETAIL`).
/// Devolve `"jit probe: ainda não executado"` se o probe nunca rodou.
pub fn probe_detail() -> String {
    let slot = PROBE_DETAIL.lock().unwrap_or_else(|e| e.into_inner());
    slot.clone()
        .unwrap_or_else(|| "jit probe: ainda não executado".to_string())
}

/// Sondagem com detalhe: `(ok, detalhe)`.
///
/// Em aarch64 testa **cada método num filho separado** (`fork` + pipe):
/// `memfd`, `ashmem` e `rwx`, nesta ordem, parando no primeiro que mapear
/// E executar o bloco mínimo (`mov x0, #1; ret`). Testar um método por
/// filho importa porque o método que mapeia pode não ser o que executa — se
/// o filho morrer por sinal, o pai sabe qual método matou e ainda testa os
/// seguintes. O detalhe traz o método que funcionou ou o errno de cada
/// método que falhou (ex.: `mmap-RX errno 13 (EACCES)`).
///
/// Muitos aparelhos Android bloqueiam JIT de apps (SELinux/execmem): mapear
/// memória RWX é negado (`mmap` falha com EACCES). Por isso o JIT usa
/// mapeamento duplo (W^X) — ver `map_exec_chunk` — e a sondagem testa esse
/// mesmo caminho num processo filho (`fork`): o filho tenta executar um
/// bloco mínimo; se ele morrer por sinal, o pai detecta no `waitpid` e
/// conclui que o JIT não é suportado.
#[cfg(target_arch = "aarch64")]
pub fn probe_exec_detail() -> (bool, String) {
    let mut summaries: Vec<String> = Vec::new();
    for method in ExecMethod::ALL {
        let (ok, detail) = probe_method_in_child(method);
        if ok {
            let d = format!("jit probe: OK — {detail}");
            store_probe_detail(&d);
            return (true, d);
        }
        summaries.push(detail);
    }
    let d = format!("jit probe: FALHOU — {}", summaries.join("; "));
    store_probe_detail(&d);
    (false, d)
}

/// Stub: outras arquiteturas não têm JIT AArch64.
#[cfg(not(target_arch = "aarch64"))]
pub fn probe_exec_detail() -> (bool, String) {
    let d = "jit probe: indisponível (JIT só existe em aarch64)".to_string();
    store_probe_detail(&d);
    (false, d)
}

/// `true` se este dispositivo/host permite executar memória gerada.
pub fn probe_exec_support() -> bool {
    probe_exec_detail().0
}

/// Testa UM método de mapeamento num processo filho e devolve
/// `(ok, resumo)`. O filho escreve o resultado num pipe; o pai lê até EOF
/// (o filho fecha a escrita no `_exit`, e o kernel a fecha se ele morrer
/// por sinal) e depois faz o `waitpid`. O resumo é uma linha só, ex.:
/// `memfd: OK (mapeado e executado)` ou
/// `ashmem: mmap-RX falhou errno 13 (EACCES); prot_mask=0x7`.
#[cfg(target_arch = "aarch64")]
fn probe_method_in_child(method: ExecMethod) -> (bool, String) {
    // SAFETY: pipe/fork/read/close/waitpid no processo pai; o filho só
    // faz mmap+call e `_exit`.
    unsafe {
        let mut fds = [0 as libc::c_int; 2];
        if libc::pipe(fds.as_mut_ptr()) != 0 {
            let e = last_errno();
            return (
                false,
                format!(
                    "{}: pipe falhou errno {} ({})",
                    method.name(),
                    e,
                    errno_name(e)
                ),
            );
        }
        let pid = libc::fork();
        if pid == 0 {
            // Processo filho: testa o método; `_exit` evita atexit/flush.
            libc::close(fds[0]);
            let ok = child_probe_method(method, fds[1]);
            libc::close(fds[1]);
            libc::_exit(if ok { 0 } else { 1 });
        }
        if pid < 0 {
            let e = last_errno();
            libc::close(fds[0]);
            libc::close(fds[1]);
            return (
                false,
                format!(
                    "{}: fork falhou errno {} ({})",
                    method.name(),
                    e,
                    errno_name(e)
                ),
            );
        }
        // Pai: fecha a escrita e lê até EOF (o filho escreve < 1 KiB, não
        // há risco de deadlock pelo buffer do pipe).
        libc::close(fds[1]);
        let mut out: Vec<u8> = Vec::new();
        let mut buf = [0u8; 512];
        loop {
            let n = libc::read(fds[0], buf.as_mut_ptr() as *mut libc::c_void, buf.len());
            if n == 0 {
                break;
            }
            if n < 0 {
                if last_errno() == 4 {
                    // EINTR: tenta de novo.
                    continue;
                }
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
        libc::close(fds[0]);
        let mut status: libc::c_int = 0;
        libc::waitpid(pid, &mut status, 0);
        let text = String::from_utf8_lossy(&out);
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        let last = lines.last().copied().unwrap_or("");
        let mapped = lines.iter().any(|l| l.contains("MAPEADO"));
        if libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0 {
            (
                true,
                if last.is_empty() {
                    format!("{}: OK", method.name())
                } else {
                    last.to_string()
                },
            )
        } else if libc::WIFSIGNALED(status) {
            let sig = libc::WTERMSIG(status);
            // O filho escreve "MAPEADO; executando..." antes de chamar o
            // bloco: se essa linha existe, o mapeamento funcionou e a
            // execução é que matou o filho.
            if mapped {
                (
                    false,
                    format!(
                        "{}: mapeado mas a execução matou o filho (sinal {} {})",
                        method.name(),
                        sig,
                        signal_name(sig)
                    ),
                )
            } else {
                (
                    false,
                    format!(
                        "{}: filho morreu por sinal {} {} (saída: {})",
                        method.name(),
                        sig,
                        signal_name(sig),
                        if last.is_empty() { "(nada)" } else { last }
                    ),
                )
            }
        } else {
            (
                false,
                if last.is_empty() {
                    format!("{}: falhou (exit={})", method.name(), libc::WEXITSTATUS(status))
                } else {
                    last.to_string()
                },
            )
        }
    }
}

/// Executa um bloco mínimo num processo filho, com UM método de mapeamento.
/// Devolve `true` se rodou. Escreve o resultado no pipe `wfd` (e no stderr,
/// para o uso local via `emu-cli`) — sempre em linhas montadas em pilha
/// (`StackLine`, sem alocação): após o `fork` o filho não pode confiar no
/// alocador (o lock do malloc pode estar preso por outra thread no momento
/// do fork).
#[cfg(target_arch = "aarch64")]
fn child_probe_method(method: ExecMethod, wfd: libc::c_int) -> bool {
    // SAFETY: mmap/munmap/close do próprio processo filho.
    unsafe {
        // Usa o MESMO caminho do alocador real (mapeamento duplo W^X): se o
        // dispositivo negar a execução aqui, negaria no JIT também.
        let chunk = match map_exec_chunk_method(method, 4096) {
            Ok(c) => c,
            Err(fail) => {
                let mut line = StackLine::new();
                let _ = core::fmt::write(&mut line, format_args!("{fail}\n"));
                write_line(wfd, &line);
                write_line(libc::STDERR_FILENO, &line);
                return false;
            }
        };
        // Linha de progresso ANTES de executar: se o filho morrer por
        // sinal, o pai vê que o mapeamento funcionou e a execução matou.
        let mut line = StackLine::new();
        let _ = core::fmt::write(
            &mut line,
            format_args!("{}: MAPEADO; executando...\n", method.name()),
        );
        write_line(wfd, &line);
        let w = chunk.write_base as *mut u32;
        std::ptr::write_unaligned(w, 0xD2800020); // mov x0, #1
        std::ptr::write_unaligned(w.add(1), 0xD65F03C0); // ret (X30)
        // No arm64 o `mprotect` **não** invalida o cache de instruções de forma
        // confiável; sem o flush I/D a execução é não-determinística
        // (SIGILL/SIGBUS intermitentes). Flushamos a faixa antes de chamar.
        flush_icache(chunk.exec_base, 4096);
        let f: unsafe extern "C" fn() -> u64 = std::mem::transmute(chunk.exec_base);
        let r = f();
        chunk.unmap();
        let mut line = StackLine::new();
        if r == 1 {
            let _ = core::fmt::write(
                &mut line,
                format_args!("{}: OK (mapeado e executado)\n", method.name()),
            );
            write_line(wfd, &line);
            write_line(libc::STDERR_FILENO, &line);
            true
        } else {
            let _ = core::fmt::write(
                &mut line,
                format_args!("{}: exec retornou {} (esperado 1)\n", method.name(), r),
            );
            write_line(wfd, &line);
            write_line(libc::STDERR_FILENO, &line);
            false
        }
    }
}

/// Nome curto de um errno (para o diagnóstico do probe).
#[cfg(target_arch = "aarch64")]
fn errno_name(e: i32) -> &'static str {
    match e {
        1 => "EPERM",
        2 => "ENOENT",
        4 => "EINTR",
        9 => "EBADF",
        11 => "EAGAIN",
        12 => "ENOMEM",
        13 => "EACCES",
        22 => "EINVAL",
        23 => "ENFILE",
        24 => "EMFILE",
        25 => "ENOTTY",
        28 => "ENOSPC",
        _ => "?",
    }
}

/// Nome curto de um sinal (para o diagnóstico do probe).
#[cfg(target_arch = "aarch64")]
fn signal_name(sig: i32) -> &'static str {
    match sig {
        4 => "SIGILL",
        6 => "SIGABRT",
        7 => "SIGBUS",
        11 => "SIGSEGV",
        _ => "?",
    }
}

/// Lê o errno da thread corrente — chamar IMEDIATAMENTE após a chamada
/// que falhou, antes de qualquer outra chamada libc. Não aloca, então é
/// seguro chamar no filho do probe (após o `fork`).
#[cfg(target_arch = "aarch64")]
fn last_errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// Métodos de mapeamento de memória executável, na ordem em que o probe
/// (e o alocador) os tenta.
#[cfg(target_arch = "aarch64")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum ExecMethod {
    Memfd,
    Ashmem,
    Rwx,
}

#[cfg(target_arch = "aarch64")]
impl ExecMethod {
    const ALL: [ExecMethod; 3] = [ExecMethod::Memfd, ExecMethod::Ashmem, ExecMethod::Rwx];

    fn name(self) -> &'static str {
        match self {
            ExecMethod::Memfd => "memfd",
            ExecMethod::Ashmem => "ashmem",
            ExecMethod::Rwx => "rwx",
        }
    }
}

/// Falha de um método de mapeamento (sem alocação: é construída no filho
/// do probe e formatada para o pipe). `prot_mask`/`set_prot_errno` só
/// valem para o ashmem (`-1`/`0` = não aplicável).
#[cfg(target_arch = "aarch64")]
#[derive(Clone, Copy)]
struct MapFail {
    method: &'static str,
    stage: &'static str,
    errno: i32,
    prot_mask: i32,
    set_prot_errno: i32,
}

#[cfg(target_arch = "aarch64")]
impl MapFail {
    const fn new(method: &'static str, stage: &'static str, errno: i32) -> Self {
        Self {
            method,
            stage,
            errno,
            prot_mask: -1,
            set_prot_errno: 0,
        }
    }
}

#[cfg(target_arch = "aarch64")]
impl core::fmt::Display for MapFail {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "{}: {} falhou errno {} ({})",
            self.method,
            self.stage,
            self.errno,
            errno_name(self.errno)
        )?;
        if self.prot_mask >= 0 {
            write!(f, "; prot_mask=0x{:x}", self.prot_mask)?;
        }
        if self.set_prot_errno != 0 {
            write!(
                f,
                "; SET_PROT_MASK errno {} ({})",
                self.set_prot_errno,
                errno_name(self.set_prot_errno)
            )?;
        }
        Ok(())
    }
}

/// Linha de diagnóstico em pilha (sem alocação). O filho do probe roda
/// após o `fork` num processo multithread e não pode confiar no alocador
/// (o lock do malloc pode estar preso por outra thread no momento do fork).
#[cfg(target_arch = "aarch64")]
struct StackLine {
    buf: [u8; 512],
    len: usize,
}

#[cfg(target_arch = "aarch64")]
impl StackLine {
    fn new() -> Self {
        Self { buf: [0; 512], len: 0 }
    }

    fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }
}

#[cfg(target_arch = "aarch64")]
impl core::fmt::Write for StackLine {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let b = s.as_bytes();
        let n = b.len().min(self.buf.len() - self.len);
        self.buf[self.len..self.len + n].copy_from_slice(&b[..n]);
        self.len += n;
        Ok(())
    }
}

/// Escreve todos os bytes no fd (ignora erros; `fd < 0` = não faz nada).
/// Re-tenta em EINTR.
#[cfg(target_arch = "aarch64")]
fn write_line(fd: libc::c_int, line: &StackLine) {
    if fd < 0 || line.is_empty() {
        return;
    }
    // SAFETY: `write` no fd do chamador, com o buffer da linha.
    unsafe {
        let mut off = 0;
        while off < line.as_bytes().len() {
            let n = libc::write(
                fd,
                line.as_bytes().as_ptr().add(off) as *const libc::c_void,
                line.as_bytes().len() - off,
            );
            if n < 0 {
                if last_errno() == 4 {
                    // EINTR: tenta de novo.
                    continue;
                }
                return;
            }
            if n == 0 {
                return;
            }
            off += n as usize;
        }
    }
}

/// Flush de coerência I/D da faixa `[p, p+len)` (`dc cvau` + `dsb ish` +
/// `ic ivau` + `dsb ish` + `isb`). Sem ele, código recém-escrito pode ser
/// buscado de um cache desatualizado — o que produz falhas intermitentes.
///
/// # Safety
/// `p` deve apontar para uma faixa mapeada com pelo menos `len` bytes que o
/// chamador possui.
#[cfg(target_arch = "aarch64")]
pub unsafe fn flush_icache(p: *mut u8, len: usize) {
    let start = p as usize & !63;
    let end = (p as usize + len + 63) & !63;
    // SAFETY: `dc cvau`/`ic ivau`/`dsb`/`isb` não acessam memória do host; o
    // chamador garante que a faixa é válida.
    unsafe {
        let mut a = start;
        while a < end {
            core::arch::asm!("dc cvau, {x}", x = in(reg) a, options(nostack, preserves_flags));
            a += 64;
        }
        core::arch::asm!("dsb ish", options(nostack, preserves_flags));
        let mut a = start;
        while a < end {
            core::arch::asm!("ic ivau, {x}", x = in(reg) a, options(nostack, preserves_flags));
            a += 64;
        }
        core::arch::asm!("dsb ish", options(nostack, preserves_flags));
        core::arch::asm!("isb", options(nostack, preserves_flags));
    }
}


/// Um chunk de código com mapeamento duplo (W^X): a mesma memória física
/// aparece duas vezes — uma RW (para o JIT escrever) e uma RX (para a CPU
/// executar). A memória nunca é RWX.
///
/// No Android, `mmap` RWX é negado pelo SELinux (`execmem` — apps não podem
/// executar memória que também é gravável). Era por isso que o JIT nunca
/// engajava no celular: o probe e o alocador (`alloc_code`)
/// usavam RWX, o `mmap` falhava com EACCES e o emulador caía sempre no
/// interpretador (`effective=interpreter` em todos os testes no aparelho,
/// mesmo com `requested=jit` e `jitSupported=true`).
#[cfg(target_arch = "aarch64")]
struct ExecChunk {
    /// Base do mapeamento RW (escrita do JIT).
    write_base: *mut u8,
    /// Base do mapeamento RX (execução). É este endereço que vai para
    /// `Compiled.ptr` e que o código gerado usa.
    exec_base: *mut u8,
    len: usize,
    /// fd do memfd/ashmem que ancora os dois mapeamentos (-1 no fallback
    /// RWX, que é um único mapeamento anônimo).
    fd: libc::c_int,
}

/// Tiers do placement PGO (perf4 icache): o perfil é ordenado por
/// execuções; os 20 primeiros eips vão p/ o tier 1, os 80 seguintes
/// (ranks 21..=100) p/ o tier 2 e o resto p/ o tier 3. Cada tier tem
/// seus próprios chunks: com tier único os 20 mais quentes ficavam
/// espalhados entre os 500 do perfil (medido: 13–16 páginas p/ o
/// top-20 com tier único vs ~6 com tiers — o top-20 é 54–90% das
/// execuções e cabe no L1i, 16–23 KiB). Os limites são ranks, não
/// bytes: o tier 1 cobre o conjunto que cabe no L1i e o tier 2 o
/// conjunto quente do L2.
#[cfg(target_arch = "aarch64")]
const HOT_TIER1_N: usize = 20;
#[cfg(target_arch = "aarch64")]
const HOT_TIER2_N: usize = 100;

/// Um tier de chunks quentes (PGO, perf4 icache): mesma estrutura do
/// par `chunks`/`chunk_used` frio, só que por tier.
#[cfg(target_arch = "aarch64")]
struct HotTier {
    chunks: Vec<ExecChunk>,
    used: usize,
}

/// Lê o perfil de blocos quentes (`EMU_BLOCKHIST_HOT`, perf4 icache):
/// um eip hexadecimal por linha, EM ORDEM DE EXECUÇÕES (formato da
/// linha `[blockhist-hot]` do dump — ver `mkprofile.py`). Devolve os
/// 3 conjuntos por tier (ver `HOT_TIER1_N`/`HOT_TIER2_N`); eips
/// repetidos (re-tradução do mesmo eip) contam uma vez. Arquivo
/// ausente, ilegível ou variável não setada = 3 conjuntos vazios
/// (sem PGO, sem erro): o placement guiado é opt-in e nunca quebra o
/// run. Lido uma vez no `Jit::new`; vale p/ toda a vida do `Machine`.
#[cfg(target_arch = "aarch64")]
fn load_hot_eips() -> [std::collections::HashSet<u32>; 3] {
    let mut sets: [std::collections::HashSet<u32>; 3] =
        std::array::from_fn(|_| std::collections::HashSet::new());
    let Ok(path) = std::env::var("EMU_BLOCKHIST_HOT") else {
        return sets;
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        eprintln!("[jit] hot profile: não consegui ler {path} (sem PGO)");
        return sets;
    };
    let mut seen = std::collections::HashSet::new();
    let mut rank = 0usize;
    for tok in text.split_whitespace() {
        let t = tok.strip_prefix("0x").unwrap_or(tok);
        let Ok(eip) = u32::from_str_radix(t, 16) else {
            continue;
        };
        if !seen.insert(eip) {
            continue;
        }
        let tier = if rank < HOT_TIER1_N {
            0
        } else if rank < HOT_TIER2_N {
            1
        } else {
            2
        };
        sets[tier].insert(eip);
        rank += 1;
    }
    eprintln!(
        "[jit] hot profile: {} eips de {path} (tiers {}/{}/{})",
        rank,
        sets[0].len(),
        sets[1].len(),
        sets[2].len()
    );
    sets
}

#[cfg(target_arch = "aarch64")]
impl ExecChunk {
    /// Desmapeia os dois mapeamentos e fecha o fd (se houver).
    fn unmap(self) {
        // SAFETY: os dois mapeamentos foram criados por nós com este tamanho.
        unsafe {
            libc::munmap(self.write_base as *mut libc::c_void, self.len);
            if self.exec_base != self.write_base {
                libc::munmap(self.exec_base as *mut libc::c_void, self.len);
            }
            if self.fd >= 0 {
                libc::close(self.fd);
            }
        }
    }
}

/// Mapeia `len` bytes de memória executável com mapeamento duplo (W^X).
///
/// Tenta, nesta ordem:
/// 1. **memfd** (via syscall — evita o símbolo `memfd_create` da libc, que
///    só existe na API 30+): `ftruncate` + dois `mmap` MAP_SHARED do mesmo
///    fd (um RW, um RX). É o caminho do ART/V8 no Android.
/// 2. **ashmem** (`/dev/ashmem`): funciona em todas as APIs do Android.
/// 3. **RWX anônimo** (o comportamento antigo): funciona em hosts Linux/
///    QEMU, onde o SELinux não bloqueia — preserva o comportamento local.
///
/// Devolve `None` se nenhum método funcionar (aí o probe falha e o JIT fica
/// desligado, como antes).
#[cfg(target_arch = "aarch64")]
fn map_exec_chunk(len: usize) -> Option<ExecChunk> {
    for method in ExecMethod::ALL {
        if let Ok(c) = map_exec_chunk_method(method, len) {
            return Some(c);
        }
    }
    None
}

/// Mapeia com UM método (o probe testa cada um separadamente).
#[cfg(target_arch = "aarch64")]
fn map_exec_chunk_method(method: ExecMethod, len: usize) -> Result<ExecChunk, MapFail> {
    match method {
        ExecMethod::Memfd => map_exec_chunk_memfd(len),
        ExecMethod::Ashmem => map_exec_chunk_ashmem(len),
        ExecMethod::Rwx => map_exec_chunk_rwx(len),
    }
}

/// Dois `mmap` MAP_SHARED do mesmo fd: um RW e um RX. `Err` se algum falhar
/// (desfaz o que já foi mapeado). MAP_SHARED é obrigatório: com MAP_PRIVATE
/// as escritas via RW não seriam visíveis no mapeamento RX (copy-on-write).
#[cfg(target_arch = "aarch64")]
fn map_fd_twice(
    fd: libc::c_int,
    len: usize,
    method: &'static str,
) -> Result<(*mut u8, *mut u8), MapFail> {
    // SAFETY: mmap/munmap de fd próprio.
    unsafe {
        let w = libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            fd,
            0,
        );
        if w == libc::MAP_FAILED {
            return Err(MapFail::new(method, "mmap-RW", last_errno()));
        }
        let x = libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_EXEC,
            libc::MAP_SHARED,
            fd,
            0,
        );
        if x == libc::MAP_FAILED {
            let e = last_errno();
            libc::munmap(w, len);
            return Err(MapFail::new(method, "mmap-RX", e));
        }
        Ok((w as *mut u8, x as *mut u8))
    }
}

/// memfd via syscall direta (`SYS_memfd_create` = 279 no aarch64).
#[cfg(target_arch = "aarch64")]
fn map_exec_chunk_memfd(len: usize) -> Result<ExecChunk, MapFail> {
    // SAFETY: syscall/ftruncate/mmap/close com fd próprio.
    unsafe {
        let name = b"mdgemu-jit\0";
        // MFD_EXEC (0x0010, Linux 6.3+): sem ele, kernels novos selam o memfd
        // como não-executável por padrão. Kernels antigos não conhecem o flag
        // (EINVAL) — nesse caso tenta sem ele. O EINVAL do MFD_EXEC é
        // esperado em kernels antigos e não entra no diagnóstico.
        let mut fd = libc::syscall(
            libc::SYS_memfd_create,
            name.as_ptr() as *const libc::c_char,
            0x0010u32,
        ) as libc::c_int;
        if fd < 0 {
            fd = libc::syscall(
                libc::SYS_memfd_create,
                name.as_ptr() as *const libc::c_char,
                0u32,
            ) as libc::c_int;
        }
        if fd < 0 {
            return Err(MapFail::new("memfd", "memfd_create", last_errno()));
        }
        if libc::ftruncate(fd, len as libc::off_t) != 0 {
            let e = last_errno();
            libc::close(fd);
            return Err(MapFail::new("memfd", "ftruncate", e));
        }
        let (w, x) = match map_fd_twice(fd, len, "memfd") {
            Ok(v) => v,
            Err(f) => {
                libc::close(fd);
                return Err(f);
            }
        };
        Ok(ExecChunk {
            write_base: w,
            exec_base: x,
            len,
            fd,
        })
    }
}

/// ashmem (`/dev/ashmem`) — o caminho clássico do Android, funciona em
/// todas as APIs.
#[cfg(target_arch = "aarch64")]
fn map_exec_chunk_ashmem(len: usize) -> Result<ExecChunk, MapFail> {
    // SAFETY: open/ioctl/mmap/close com fd próprio.
    unsafe {
        let fd = libc::open(
            b"/dev/ashmem\0".as_ptr() as *const libc::c_char,
            libc::O_RDWR,
        );
        if fd < 0 {
            return Err(MapFail::new("ashmem", "open", last_errno()));
        }
        // ASHMEM_SET_NAME = _IOW(0x77, 1, char[256]) = 0x41007701.
        // ASHMEM_SET_SIZE = _IOW(0x77, 3, size_t) = 0x40087703.
        let name = b"mdgemu-jit\0";
        libc::ioctl(fd, 0x41007701, name.as_ptr());
        // ASHMEM_SET_PROT_MASK = _IOW(0x77, 5, unsigned long). Em aarch64
        // `unsigned long` tem 8 bytes → 0x40087705. (O valor 0x40047705 que
        // aparece em docs é o encoding 32-bit e NÃO casa no aarch64 — o
        // driver devolveria ENOTTY.) O default do driver já é
        // PROT_READ|PROT_WRITE|PROT_EXEC (ver `ashmem_open`: `prot_mask =
        // PROT_MASK`), então isto é um no-op no kernel padrão — mas
        // documenta a intenção e protege contra variantes do driver com
        // default restrito. Não falha o método se der errado: os mmaps é
        // que decidem (o erro fica no diagnóstico).
        let prot = (libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC) as libc::c_ulong;
        let set_prot_errno = if libc::ioctl(fd, 0x40087705, prot) == 0 {
            0
        } else {
            last_errno()
        };
        // ASHMEM_GET_PROT_MASK = _IO(0x77, 6) = 0x7706: o retorno É a
        // máscara permitida (0x7 = RWX). Diagnóstico: se for 0x3, o
        // próprio driver bloqueia o exec.
        let prot_mask = libc::ioctl(fd, 0x7706);
        if libc::ioctl(fd, 0x40087703, len) != 0 {
            let e = last_errno();
            libc::close(fd);
            return Err(MapFail {
                method: "ashmem",
                stage: "SET_SIZE",
                errno: e,
                prot_mask,
                set_prot_errno,
            });
        }
        let (w, x) = match map_fd_twice(fd, len, "ashmem") {
            Ok(v) => v,
            Err(mut f) => {
                f.prot_mask = prot_mask;
                f.set_prot_errno = set_prot_errno;
                libc::close(fd);
                return Err(f);
            }
        };
        Ok(ExecChunk {
            write_base: w,
            exec_base: x,
            len,
            fd,
        })
    }
}

/// Fallback: um único mapeamento anônimo RWX (o comportamento antigo).
/// Funciona em hosts Linux/QEMU; no Android é negado pelo SELinux.
#[cfg(target_arch = "aarch64")]
fn map_exec_chunk_rwx(len: usize) -> Result<ExecChunk, MapFail> {
    // SAFETY: mmap anônimo próprio.
    unsafe {
        let p = libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        );
        if p == libc::MAP_FAILED {
            return Err(MapFail::new("rwx", "mmap", last_errno()));
        }
        let base = p as *mut u8;
        Ok(ExecChunk {
            write_base: base,
            exec_base: base,
            len,
            fd: -1,
        })
    }
}

/// Bump-allocator de blocos num conjunto de chunks (`alloc_code`):
/// aloca `bytes` (alinhado p/ `BLOCK_ALIGN`) no último chunk, ou num
/// chunk novo (com trampolim nos primeiros 16 bytes) quando não cabe.
/// O chamador escolhe o conjunto (frio ou um tier quente) — ver
/// `Jit::alloc_code`. Devolve (execução, escrita) do trecho.
#[cfg(target_arch = "aarch64")]
fn alloc_in(
    chunks: &mut Vec<ExecChunk>,
    used: &mut usize,
    bytes: usize,
) -> Result<(*mut u8, *mut u8), JitError> {
    let need = (bytes + BLOCK_ALIGN - 1) & !(BLOCK_ALIGN - 1);
    if *used + need > CHUNK_SIZE {
        // Novo chunk (mapeamento duplo: RW para escrever, RX para executar).
        let chunk = map_exec_chunk(CHUNK_SIZE).ok_or(JitError::Alloc)?;
        // Trampolim de encadeamento nos primeiros 16 bytes do chunk
        // (ver `TRAMPOLINE_*`): `ldr x9, [x0, #72]` + `br x9`. Nenhum
        // bloco é alocado ali (`used` começa em 16). Escreve via o
        // mapeamento RW; o flush é sobre o endereço de execução.
        unsafe {
            core::ptr::write_unaligned(chunk.write_base as *mut u32, TRAMPOLINE_LDR);
            core::ptr::write_unaligned((chunk.write_base as *mut u32).add(1), TRAMPOLINE_BR);
            flush_icache(chunk.exec_base, TRAMPOLINE_SIZE);
        }
        chunks.push(chunk);
        *used = TRAMPOLINE_SIZE;
    }
    let c = chunks.last().unwrap();
    let exec = unsafe { c.exec_base.add(*used) };
    let write = unsafe { c.write_base.add(*used) };
    *used += need;
    Ok((exec, write))
}

impl Jit {
    /// Cria o JIT desabilitado (ligado com [`Jit::enable`]).
    pub fn new() -> Self {
        Self {
            blocks: Vec::new(),
            table: vec![CACHE_EMPTY; CACHE_SLOTS],
            dead: vec![u32::MAX; CACHE_SLOTS],
            #[cfg(target_arch = "aarch64")]
            chunks: Vec::new(),
            #[cfg(target_arch = "aarch64")]
            chunk_used: CHUNK_SIZE,
            #[cfg(target_arch = "aarch64")]
            hot_chunks: std::array::from_fn(|_| HotTier {
                chunks: Vec::new(),
                used: CHUNK_SIZE,
            }),
            #[cfg(target_arch = "aarch64")]
            hot_eips: load_hot_eips(),
            enabled: false,
            #[cfg(target_arch = "aarch64")]
            epoch_table: core::ptr::null(),
            #[cfg(target_arch = "aarch64")]
            epoch_len: 0,
            #[cfg(target_arch = "aarch64")]
            chaining: true,
            dispatches: 0,
            resolve_calls: core::cell::Cell::new(0),
            resolve_fast: core::cell::Cell::new(0),
            fpu_sync_calls: core::cell::Cell::new(0),
            fpu_entry_x87: core::cell::Cell::new(0),
            fpu_chain_x87: core::cell::Cell::new(0),
            sse_touch_calls: core::cell::Cell::new(0),
            resolve_refuse_entry_eflags: core::cell::Cell::new(0),
            resolve_patches: core::cell::Cell::new(0),
            resolve_ret_patches: core::cell::Cell::new(0),
            resolve_x87_unpatched: core::cell::Cell::new(0),
            x87_patches: core::cell::RefCell::new(Vec::with_capacity(1 << 16)),
            x87_patch_poisoned: core::cell::Cell::new(false),
            resolve_cache: Box::new(core::cell::UnsafeCell::new([ResolveEntry::EMPTY; 4096])),
            resolve_gen: core::cell::Cell::new(1),
            fault_sites: Vec::new(),
            fault_blocks: Vec::new(),
            fault_sites_sorted: true,
            resolve_dynexit: core::cell::Cell::new(0),
            resolve_no_cache: core::cell::Cell::new(0),
            resolve_ok_unpatched_other: core::cell::Cell::new(0),
            resolve_null_eip: core::cell::Cell::new(0),
            resolve_null_epoch: core::cell::Cell::new(0),
            resolve_null_word: core::cell::Cell::new(0),
            resolve_refuse_flagkind: core::cell::Cell::new(0),
            resolve_regalloc_unpatched: core::cell::Cell::new(0),
            resolve_fast_null: core::cell::Cell::new(0),
            resolve_slow_first: core::cell::Cell::new(0),
            resolve_slow_collide: core::cell::Cell::new(0),
            resolve_slow_epoch: core::cell::Cell::new(0),
            resolve_target_x87: core::cell::Cell::new(0),
            resolve_patch_oor: core::cell::Cell::new(0),
            resolve_fast_refuse: core::cell::Cell::new(0),
            resolve_fast_dyn: core::cell::Cell::new(0),
            resolve_fast_regalloc: core::cell::Cell::new(0),
            resolve_fast_x87poison: core::cell::Cell::new(0),
            resolve_fast_patched: core::cell::Cell::new(0),
            resolve_fast_ok: core::cell::Cell::new(0),
            resolve_fast_word_setup: core::cell::Cell::new(0),
            resolve_fast_word_patched: core::cell::Cell::new(0),
            resolve_fast_word_other: core::cell::Cell::new(0),
            resolve_fast_bl_ring: core::cell::Cell::new([0; 8]),
            resolve_fast_bl_idx: core::cell::Cell::new(0),
            discard_epoch: core::cell::Cell::new(0),
            unpatch_restored: core::cell::Cell::new(0),
            max_blocks: std::env::var("EMU_JIT_MAX_BLOCKS")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .filter(|&n| n >= 16)
                .unwrap_or(MAX_BLOCKS),
            compiled_since_reset: 0,
            evictions: 0,
            evicted_blocks: 0,
            live_blocks: 0,
            dead_blocks: 0,
            dispatch_regalloc: core::cell::Cell::new(0),
            prof_regs_sync_entry_ns: 0,
            prof_regs_sync_exit_ns: 0,
            prof_last_fast: core::cell::Cell::new(false),
            prof_resolve_fast_ns: core::cell::Cell::new(0),
            prof_resolve_slow_ns: core::cell::Cell::new(0),
            chain_wrote_mem: core::cell::Cell::new(false),
            chain_has_x87: core::cell::Cell::new(false),
            prof: std::env::var("EMU_PROF").is_ok(),
            prof_translate_ns: 0,
            prof_native_ns: 0,
            prof_runblock_ns: 0,
            prof_fpu_sync_ns: 0,
            prof_regs_sync_ns: 0,
            prof_resolve_ns: core::cell::Cell::new(0),
            prof_natbk_ns: [0; 5],
            prof_natbk_n: [0; 5],
            prof_natbk_cov: [0; 5],
            mem_mix_total: [0; 40],
            code_words_total: 0,
            translated_insn_total: 0,
            memcnt: false,
            memcnt_counts: [0; 4],
            memcnt_abs_counts: [0; 4],
            memcnt_rng_counts: [0; 4],
            memcnt_r4_count: 0,
            memcnt_lneg_fold_counts: [0; 4],
            memcnt_lneg_far_counts: [0; 4],
            memcnt_zx_counts: [0; 4],
            labs_addr_total: std::collections::HashMap::new(),
            blockhist: false,
            blockhist_counts: Vec::new(),
            blockhist_next: 0,
        }
    }

    /// Aponta o resolvedor de encadeamento para a tabela de épocas de
    /// escrita do guest (`GuestArena::write_epoch_table`). O ponteiro é
    /// estável (o `Vec` nunca realoca) e vale pela vida do `Machine`.
    #[cfg(target_arch = "aarch64")]
    pub fn set_epoch_table(&mut self, ptr: *const u32, len: usize) {
        self.epoch_table = ptr;
        self.epoch_len = len;
    }

    /// Liga/desliga o encadeamento (padrão: ligado). Com ele desligado o
    /// resolvedor recusa todos os elos e os blocos voltam ao despachante.
    #[cfg(target_arch = "aarch64")]
    pub fn set_chaining(&mut self, on: bool) {
        self.chaining = on;
    }

    /// Liga/desliga a contagem dinâmica de acessos à memória
    /// (`EMU_MEMCNT`, diagnóstico perf3). Com ela ligada, o tradutor
    /// emite a soma do mix empacotado no epílogo/stub de cada bloco e o
    /// `try_run` acumula os totais (ver `memcnt_stats`). Custo zero sem
    /// ela: nada é emitido e nada é lido. A escolha vale para os blocos
    /// traduzidos depois da chamada (o cache é por processo).
    pub fn set_memcnt(&mut self, on: bool) {
        self.memcnt = on;
        crate::block::set_memcnt(on);
    }

    /// Liga/desliga o histograma de execuções por bloco (`EMU_BLOCKHIST`,
    /// diagnóstico perf4 icache). Com ele ligado, cada bloco traduzido
    /// ganha um contador próprio incrementado no ponto de entrada comum
    /// (ver `blockhist_stats`). Custo zero sem ele: nada é emitido.
    pub fn set_blockhist(&mut self, on: bool) {
        self.blockhist = on;
    }

    /// Aloca o contador de execuções de um bloco novo (`EMU_BLOCKHIST`):
    /// devolve (slot, endereço estável do `u64`). O endereço nunca se
    /// move (a caixa é alocada uma vez) — o código gerado o guarda como
    /// imediato (ver `emit_blockhist_inc` em `block.rs`).
    fn blockhist_alloc(&mut self) -> (u32, *const u64) {
        let slot = self.blockhist_next;
        self.blockhist_next += 1;
        let b = (slot / 1024) as usize;
        while self.blockhist_counts.len() <= b {
            self.blockhist_counts.push(Box::new([0u64; 1024]));
        }
        let ctr = &self.blockhist_counts[b][(slot % 1024) as usize] as *const u64;
        (slot, ctr)
    }

    /// Histograma dinâmico de execuções por bloco (`EMU_BLOCKHIST`):
    /// (eip, code_len em bytes, insn_count, execuções, ptr do código),
    /// ordenado por execuções (decrescente; desempate por eip). Inclui
    /// blocos com contador mas 0 execuções (frios — traduzidos e nunca
    /// executados); blocos traduzidos com a env desligada não têm
    /// contador e ficam fora. O `ptr` serve à análise de layout
    /// (dispersão do conjunto quente nos chunks — ver `blockhist-full`).
    pub fn blockhist_stats(&self) -> Vec<(u32, u32, u32, u64, u64)> {
        let mut v: Vec<(u32, u32, u32, u64, u64)> = Vec::new();
        for c in &self.blocks {
            if c.blockhist_slot == u32::MAX {
                continue;
            }
            let slot = c.blockhist_slot as usize;
            let n = self.blockhist_counts[slot / 1024][slot % 1024];
            v.push((c.eip, c.code_len, c.insn_count, n, c.ptr as u64));
        }
        v.sort_by(|a, b| b.3.cmp(&a.3).then(a.0.cmp(&b.0)));
        v
    }

    /// Totais dinâmicos de acessos explícitos à memória executados
    /// (`EMU_MEMCNT`): [L4, L12, S4, S12] — loads/stores de 4 bytes e de
    /// 1-2 bytes. Escopo = o do `[memmix]` (x87/SSE/string-ops fora).
    pub fn memcnt_stats(&self) -> [u64; 4] {
        self.memcnt_counts
    }

    /// Totais dinâmicos de acessos ABSOLUTOS executados (`EMU_MEMCNT`,
    /// perf3 LABS): [LABS4, LABS12, SABS4, SABS12] — loads/stores de
    /// endereço absoluto, por tamanho.
    pub fn memcnt_abs_stats(&self) -> [u64; 4] {
        self.memcnt_abs_counts
    }

    /// Totais dinâmicos dos loads absolutos por faixa de `disp`
    /// (`EMU_MEMCNT`, perf3 LABS): [NEG, R1, R2, R3] — ver `abs_range`
    /// em `block.rs` (R4 sai em `memcnt_r4_stat`).
    pub fn memcnt_rng_stats(&self) -> [u64; 4] {
        self.memcnt_rng_counts
    }

    /// Total dinâmico dos loads absolutos com `disp` > 0xFFFFFF
    /// (faixa R4 — `EMU_MEMCNT`, perf3 LABS).
    pub fn memcnt_r4_stat(&self) -> u64 {
        self.memcnt_r4_count
    }

    /// Totais dinâmicos LNEG/LPOS_NO DOBRÁVEIS (`EMU_MEMCNT`, perf4
    /// LNEG): [LNEG_FOLD_L, LPOS_FOLD_L, LNEG_FOLD_S, LPOS_FOLD_S] —
    /// loads/stores de `load_op`/`store_op` dentro do alcance do fold
    /// `ADD`/`SUB` imediato.
    pub fn memcnt_lneg_fold_stats(&self) -> [u64; 4] {
        self.memcnt_lneg_fold_counts
    }

    /// Totais dinâmicos LNEG/LPOS_NO FORA do alcance do fold
    /// (`EMU_MEMCNT`, perf4 LNEG): [LNEG_FAR_L, LPOS_FAR_L, LNEG_FAR_S,
    /// LPOS_FAR_S].
    pub fn memcnt_lneg_far_stats(&self) -> [u64; 4] {
        self.memcnt_lneg_far_counts
    }

    /// Totais dinâmicos movzx/movsx LNEG/LPOS_NO (`EMU_MEMCNT`, perf4
    /// LNEG): [ZX_LNEG_FOLD, ZX_LPOS_FOLD, ZX_LNEG_FAR, ZX_LPOS_FAR].
    pub fn memcnt_zx_stats(&self) -> [u64; 4] {
        self.memcnt_zx_counts
    }

    /// Histograma estático de endereços guest dos loads absolutos
    /// (sítios por endereço — ver `Block::labs_addrs`). O chamador
    /// ordena (top 20) p/ o despejo `[labsaddrs]`.
    pub fn labs_addr_stats(&self) -> &std::collections::HashMap<u32, u64> {
        &self.labs_addr_total
    }

    /// Liga/desliga o JIT em tempo de execução.
    ///
    /// Ao ligar, antes disso faz uma **sondagem**: se o dispositivo não permitir
    /// executar memória gerada (JIT bloqueado por SELinux/execmem), o JIT fica
    /// desligado e o interpretador assume — sem travar o processo.
    pub fn enable(&mut self, on: bool) {
        self.enabled = on && probe_exec_support();
    }

    /// Força o estado do JIT sem sondar (testes/diagnóstico).
    pub fn set_enabled_raw(&mut self, on: bool) {
        self.enabled = on;
    }

    /// Se o JIT está ativo.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Número de blocos compilados (estatística).
    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    /// Nº de despachos ao código gerado (ver o campo `dispatches`).
    /// Tempos de perfil acumulados (translate+compile, execução nativa `f()`,
    /// `run_block` inteiro) em nanossegundos — só coletam com `EMU_PROF=1`.
    pub fn prof_timings(&self) -> (u64, u64, u64, u64, u64) {
        (
            self.prof_translate_ns,
            self.prof_native_ns,
            self.prof_runblock_ns,
            self.prof_fpu_sync_ns,
            self.prof_regs_sync_ns,
        )
    }

    /// Tempo amostrado (x1024) do resolvedor de encadeamento.
    pub fn prof_resolve_ns(&self) -> u64 {
        self.prof_resolve_ns.get()
    }

    /// Split rápido/lento do tempo amostrado do resolvedor.
    pub fn prof_resolve_split(&self) -> (u64, u64) {
        (
            self.prof_resolve_fast_ns.get(),
            self.prof_resolve_slow_ns.get(),
        )
    }

    /// Buckets de `native` por tipo do bloco de entrada (ns extrapolados
    /// x1024 + contagens cruas da amostra + instruções cobertas).
    pub fn prof_native_buckets(&self) -> ([u64; 5], [u64; 5], [u64; 5]) {
        (
            self.prof_natbk_ns,
            self.prof_natbk_n,
            self.prof_natbk_cov,
        )
    }

    /// Mix estático agregado de acessos explícitos à memória de todos os
    /// blocos traduzidos: [L4ok L4no L12ok L12no S4ok S4no S12ok S12no
    /// Lidx Sidx LDR4 LDR2 LDR1 LPOS_NO LNEG LABS
    /// ABS4_NEG ABS4_R1 ABS4_R2 ABS4_R3 ABS4_R4
    /// ABS12_NEG ABS12_R1 ABS12_R2 ABS12_R3 ABS12_R4 SABS4 SABS12
    /// LNEG_FOLD LNEG_FAR LPOS_FOLD LPOS_FAR
    /// SLNEG_FOLD SLNEG_FAR SLPOS_FOLD SLPOS_FAR
    /// ZX_LNEG_FOLD ZX_LNEG_FAR ZX_LPOS_FOLD ZX_LPOS_FAR]
    /// (ver `Block::mem_mix`).
    pub fn mem_mix_stats(&self) -> [u64; 40] {
        self.mem_mix_total
    }

    /// Total de palavras de código gerado (ver `code_words_total`).
    pub fn code_words_total(&self) -> u64 {
        self.code_words_total
    }

    /// Total de instruções x86 traduzidas (ver `translated_insn_total`).
    pub fn translated_insn_total(&self) -> u64 {
        self.translated_insn_total
    }

    /// (syncs lazy de FPU executados, despachos com x87 na entrada,
    /// despachos que entraram em x87 só pela cadeia) — diagnóstico.
    pub fn fpu_sync_stats(&self) -> (u64, u64, u64, u64) {
        (
            self.fpu_sync_calls.get(),
            self.fpu_entry_x87.get(),
            self.fpu_chain_x87.get(),
            self.sse_touch_calls.get(),
        )
    }

    pub fn dispatch_count(&self) -> u64 {
        self.dispatches
    }

    /// (chamadas, recusas entry_eflags, remendos, x87 sem remendo, saídas
    /// dinâmicas, sem cache, acertos rápidos, nulls: eip/época/bl-não-B)
    /// — diagnóstico.
    pub fn resolve_stats(&self) -> (u64, u64, u64, u64, u64, u64, u64, u64, u64, u64) {
        (
            self.resolve_calls.get(),
            self.resolve_refuse_entry_eflags.get(),
            self.resolve_patches.get(),
            self.resolve_x87_unpatched.get(),
            self.resolve_dynexit.get(),
            self.resolve_no_cache.get(),
            self.resolve_fast.get(),
            self.resolve_null_eip.get(),
            self.resolve_null_epoch.get(),
            self.resolve_null_word.get(),
        )
    }

    /// Elos recusados remendados p/ o RET (perf4-resolves) — diagnóstico.
    pub fn resolve_ret_patches(&self) -> u64 {
        self.resolve_ret_patches.get()
    }

    /// Decomposição perf3-dispatch do resolvedor: (fast_null, refuse_fk,
    /// slow_regalloc, slow_first, slow_collide, slow_epoch, target_x87,
    /// patch_oor, dispatch_regalloc) — diagnóstico.
    pub fn resolve_decomp(&self) -> (u64, u64, u64, u64, u64, u64, u64, u64, u64) {
        (
            self.resolve_fast_null.get(),
            self.resolve_refuse_flagkind.get(),
            self.resolve_regalloc_unpatched.get(),
            self.resolve_slow_first.get(),
            self.resolve_slow_collide.get(),
            self.resolve_slow_epoch.get(),
            self.resolve_target_x87.get(),
            self.resolve_patch_oor.get(),
            self.dispatch_regalloc.get(),
        )
    }

    /// Caminho rápido por tipo de entrada cacheada: (refuse, dyn,
    /// regalloc, x87poison, patched, ok) — diagnóstico.
    pub fn resolve_fast_kinds(&self) -> (u64, u64, u64, u64, u64, u64) {
        (
            self.resolve_fast_refuse.get(),
            self.resolve_fast_dyn.get(),
            self.resolve_fast_regalloc.get(),
            self.resolve_fast_x87poison.get(),
            self.resolve_fast_patched.get(),
            self.resolve_fast_ok.get(),
        )
    }

    /// Caminho rápido por estado do `b` em memória: (ainda SETUP,
    /// já remendado, outro) — diagnóstico.
    pub fn resolve_fast_words(&self) -> (u64, u64, u64) {
        (
            self.resolve_fast_word_setup.get(),
            self.resolve_fast_word_patched.get(),
            self.resolve_fast_word_other.get(),
        )
    }

    /// Anel com os bl_addr dos últimos fast hits de elo remendado —
    /// diagnóstico (qual elo repete).
    pub fn resolve_fast_bl_ring(&self) -> [u64; 8] {
        self.resolve_fast_bl_ring.get()
    }

    /// Descartes de bloco por época e elos desfeitos — diagnóstico.
    pub fn discard_stats(&self) -> (u64, u64) {
        (self.discard_epoch.get(), self.unpatch_restored.get())
    }

    /// Evicção incremental (Fase 4): (evicções parciais, blocos
    /// evictados, blocos vivos, blocos mortos retidos).
    pub fn eviction_stats(&self) -> (u64, u64, usize, usize) {
        // O(1): contadores incrementais (ver campo). O assert só em
        // debug pega dessincronia sem custo no caminho quente.
        debug_assert_eq!(self.live_blocks + self.dead_blocks, self.blocks.len());
        debug_assert_eq!(
            self.dead_blocks,
            self.blocks.iter().filter(|b| b.dead).count()
        );
        (
            self.evictions,
            self.evicted_blocks,
            self.live_blocks,
            self.dead_blocks,
        )
    }

    /// Split amostrado (x1024) do regsync: (entrada, saída) em ns.
    pub fn regsync_split(&self) -> (u64, u64) {
        (self.prof_regs_sync_entry_ns, self.prof_regs_sync_exit_ns)
    }

    /// Diagnóstico perf3-dispatch: (eip, ptr, chain_ptr, chain_links) de
    /// cada bloco compilado.
    pub fn debug_blocks(&self) -> Vec<(u32, usize, usize, Vec<(usize, usize, usize, usize)>)> {
        self.blocks
            .iter()
            .map(|b| {
                (
                    b.eip,
                    b.ptr as usize,
                    b.chain_ptr as usize,
                    b.chain_links.clone(),
                )
            })
            .collect()
    }

    /// Número de chunks de código (estatística; deve ficar pequeno).
    #[cfg(target_arch = "aarch64")]
    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
            + self
                .hot_chunks
                .iter()
                .map(|t| t.chunks.len())
                .sum::<usize>()
    }

    /// Stub em outras arquiteturas: sem chunks de código, mas o método precisa
    /// existir para o teste de alocação compilar em x86_64 (ele só executa
    /// sob `MDG_JIT_EXEC=1` num host aarch64).
    #[cfg(not(target_arch = "aarch64"))]
    pub fn chunk_count(&self) -> usize {
        0
    }

    /// Média de instruções x86 por bloco (eficiência da tradução).
    pub fn average_insn_per_block(&self) -> f64 {
        if self.blocks.is_empty() {
            return 0.0;
        }
        let total: u64 = self.blocks.iter().map(|b| b.insn_count as u64).sum();
        total as f64 / self.blocks.len() as f64
    }

    /// O bloco que começa em `eip` (se já compilado) escreve memória?
    ///
    /// Usado pelo verificador diferencial: blocos que escrevem não podem ser
    /// comparados reexecutando o interpretador sobre a memória já alterada.
    pub fn entry_touches_mem(&self, eip: u32) -> bool {
        let s = slot(eip);
        let cached = self.table[s];
        if cached == CACHE_EMPTY {
            return false;
        }
        let c = &self.blocks[cached as usize];
        c.eip == eip && c.touches_mem
    }

    /// O bloco que começa em `eip` (se já compilado) escreve memória?
    pub fn entry_writes_mem(&self, eip: u32) -> bool {
        let s = slot(eip);
        let cached = self.table[s];
        if cached == CACHE_EMPTY {
            return false;
        }
        let c = &self.blocks[cached as usize];
        c.eip == eip && !c.dead && c.writes_mem
    }

    /// A cadeia executada pelo último `run_block` escreveu na memória do
    /// guest? (OR do `writes_mem` de todos os blocos da cadeia — ver o
    /// campo.) Só é válido logo após um `try_run` que executou (`ran`).
    pub fn chain_wrote_mem(&self) -> bool {
        self.chain_wrote_mem.get()
    }

    /// Época atual da página `page` na tabela (0 sem tabela/fora).
    #[cfg(target_arch = "aarch64")]
    fn epoch_at(&self, page: usize) -> u32 {
        if self.epoch_table.is_null() || page >= self.epoch_len {
            0
        } else {
            // SAFETY: tabela estável pela vida do Machine (ver campo).
            unsafe { *self.epoch_table.add(page) }
        }
    }

    /// O bloco continua válido nas épocas atuais? (1ª página vs
    /// `page_epoch` do chamador; 2ª página, se cruza, vs a tabela.)
    fn epochs_valid(&self, c: &Compiled, page_epoch: u32) -> bool {
        if c.dead || c.page_epoch != page_epoch {
            return false;
        }
        match c.page_epoch2 {
            None => true,
            Some(e2) => {
                #[cfg(target_arch = "aarch64")]
                {
                    self.epoch_table.is_null()
                        || self.epoch_at((c.eip as usize + c.x86_len as usize - 1) / 4096) == e2
                }
                #[cfg(not(target_arch = "aarch64"))]
                {
                    let _ = e2;
                    true
                }
            }
        }
    }

    /// O bloco em `eip` já está compilado e válido para esta `page_epoch`?
    ///
    /// Permite que o chamador **pule a cópia de 64 bytes** de código x86 no
    /// caminho quente: se já está em cache, os bytes não são usados.
    pub fn is_cached(&self, eip: u32, page_epoch: u32) -> bool {
        let s = slot(eip);
        let cached = self.table[s];
        if cached == CACHE_EMPTY {
            return false;
        }
        let c = &self.blocks[cached as usize];
        c.eip == eip && self.epochs_valid(c, page_epoch)
    }

    /// Limpa o cache (invalidação: memória executável foi modificada).
    pub fn invalidate(&mut self) {
        self.fault_sites.clear();
        self.fault_blocks.clear();
        self.fault_sites_sorted = true;
        self.resolve_gen.set(self.resolve_gen.get().wrapping_add(1));
        self.x87_patches.borrow_mut().clear();
        self.x87_patch_poisoned.set(false);
        for v in self.table.iter_mut() {
            *v = CACHE_EMPTY;
        }
        for v in self.dead.iter_mut() {
            *v = u32::MAX;
        }
        #[cfg(target_arch = "aarch64")]
        {
            for chunk in self.chunks.drain(..) {
                chunk.unmap();
            }
            self.chunk_used = CHUNK_SIZE;
            for tier in self.hot_chunks.iter_mut() {
                for chunk in tier.chunks.drain(..) {
                    chunk.unmap();
                }
                tier.used = CHUNK_SIZE;
            }
        }
        // (O perfil quente sobrevive ao invalidate: os eips não mudam.)
        // Histograma de blocos (`EMU_BLOCKHIST`): os contadores morrem
        // com os blocos (o código que os incrementava foi desmapeado);
        // zera tudo e reinicia os slots p/ a próxima geração de blocos.
        for b in self.blockhist_counts.iter_mut() {
            b.fill(0);
        }
        self.blockhist_next = 0;
        self.compiled_since_reset = 0;
        self.blocks.clear();
        self.live_blocks = 0;
        self.dead_blocks = 0;
    }

    /// Tenta executar o bloco em `eip`. Devolve `true` se executou (e o número
    /// de bytes x86 cobertos em `covered`).
    /// # Safety
    /// `mem_base` deve ser a base da memória do guest e o JIT precisa ter sido
    /// habilitado com sucesso (`probe_exec_support`).
    #[cfg(target_arch = "aarch64")]
    pub unsafe fn try_run(
        &mut self,
        regs: &mut Registers,
        mem_base: *mut u8,
        bytes: &[u8],
        covered: &mut u32,
        bailout: &mut bool,
        page_epoch: u32,
    ) -> Result<bool, JitError> {
        // SAFETY: mesma do `try_run_inner`.
        unsafe { self.try_run_inner(regs, mem_base, bytes, covered, bailout, page_epoch, None) }
    }

    /// Como `try_run`, mas com o estado da FPU x87: os blocos podem traduzir
    /// instruções x87 (o estado é sincronizado para dentro/fora do array a
    /// cada despacho — ver `fpu_to_array`/`array_to_fpu`).
    ///
    /// É o ponto de entrada que o `Machine` deve usar quando a FPU está
    /// disponível (o estado vive em `Interpreter.fpu`, fora de `Registers`).
    /// # Safety
    /// Igual à do `try_run`; `fpu` deve ser o estado vivo da FPU do guest.
    #[cfg(target_arch = "aarch64")]
    pub unsafe fn try_run_fpu(
        &mut self,
        regs: &mut Registers,
        mem_base: *mut u8,
        bytes: &[u8],
        covered: &mut u32,
        bailout: &mut bool,
        page_epoch: u32,
        fpu: &mut emu_cpu::x87::Fpu,
    ) -> Result<bool, JitError> {
        // SAFETY: mesma do `try_run_inner`.
        unsafe {
            self.try_run_inner(
                regs,
                mem_base,
                bytes,
                covered,
                bailout,
                page_epoch,
                Some(fpu),
            )
        }
    }

    /// Corpo comum de `try_run`/`try_run_fpu`.
    ///
    /// `fpu = None` desliga o x87 (o tradutor termina o bloco antes de
    /// qualquer instrução x87, como antes); `Some` liga (o tradutor pode
    /// incluí-las e o estado é sincronizado).
    #[cfg(target_arch = "aarch64")]
    #[allow(clippy::too_many_arguments)]
    unsafe fn try_run_inner(
        &mut self,
        regs: &mut Registers,
        mem_base: *mut u8,
        bytes: &[u8],
        covered: &mut u32,
        bailout: &mut bool,
        page_epoch: u32,
        mut fpu: Option<&mut emu_cpu::x87::Fpu>,
    ) -> Result<bool, JitError> {
        *bailout = false;
        if !self.enabled {
            return Ok(false);
        }
        // Teto de memória (evicção incremental, Fase 4/ACHADO-013):
        // ao atingir `max_blocks` vivos, evicta a metade mais antiga
        // (ordem de compilação) em vez do reset total — o custo de
        // recompilação se espalha e o conjunto quente recente fica.
        // O teto duro (2× compilados desde o reset) libera os chunks
        // via `invalidate`, limitando a memória de código. Chamado
        // entre blocos, antes de executar: nenhum ponteiro em uso.
        if self.compiled_since_reset >= 2 * self.max_blocks as u64 {
            self.invalidate();
        } else if self.live_blocks >= self.max_blocks {
            self.evict_oldest_half();
        }
        // Acerto no cache: mesmo `eip` → executa sem re-traduzir.
        //
        // Não revalidamos os bytes a cada execução (o custo dominaria o ganho).
        // Automodificação de `.text` é rara e o `Jit::invalidate` cobre o caso
        // controlado; o verificador diferencial (EMU_JIT_VERIFY) pega qualquer
        // divergência.
        let s = slot(regs.eip);
        let cached = self.table[s];
        if cached != CACHE_EMPTY {
            let c = &self.blocks[cached as usize];
            if c.eip == regs.eip {
                // Revalida por *época de escrita da página*: o jogo instala
                // rotinas que **se autopatcham** em tempo de execução. Sem esta
                // checagem o cache executaria código velho (fault em 0x5614e4).
                // O contador é barato (uma leitura por acerto de cache) e só
                // invalida quando a página realmente recebeu escrita.
                if self.epochs_valid(c, page_epoch) {
                    // Bloco com x87 sem FPU disponível: não executa (o
                    // código gerado leria os slots da FPU, zerados) — o
                    // interpretador assume. Só acontece se o bloco foi
                    // compilado via `try_run_fpu` e a chamada atual é o
                    // `try_run` sem FPU.
                    if c.has_x87 && fpu.is_none() {
                        return Ok(false);
                    }
                    let ptr = c.ptr;
                    let insn_count = c.insn_count;
                    let sets_flags = c.sets_flags;
                    let writes_mem = c.writes_mem;
                    let touches_mem = c.touches_mem;
                    let block_has_x87 = c.has_x87;
                    let block_regalloc = c.regalloc;
                    return unsafe {
                        self.run_block(
                            ptr,
                            insn_count,
                            sets_flags,
                            writes_mem,
                            touches_mem,
                            block_has_x87,
                            block_regalloc,
                            regs,
                            mem_base,
                            covered,
                            bailout,
                            fpu.as_deref_mut(),
                        )
                    };
                }
                // Código mudou: descarta a entrada do cache e traduz de novo.
                // Antes, desfaz os remendos de encadeamento que apontam para
                // este bloco (senão uma cadeia continuaria executando o código
                // velho sem passar pelo despachante) — ver `unpatch_links_to`.
                self.discard_epoch.set(self.discard_epoch.get() + 1);
                let (dptr, dlen) = (c.ptr, c.code_len);
                self.unpatch_links_to(dptr, dlen);
                self.table[s] = CACHE_EMPTY;
                // Poda (ACHADO-013): marca morto e remove sítios/faixas
                // de fault do bloco descartado (antes vazavam p/ sempre
                // e o lookup de fault podia cair num sítio velho).
                if !self.blocks[cached as usize].dead {
                    self.blocks[cached as usize].dead = true;
                    self.live_blocks -= 1;
                    self.dead_blocks += 1;
                }
                self.prune_fault_ranges(&[(dptr as usize, dptr as usize + dlen as usize)]);
            }
        }
        // Cache negativo: este `eip` já falhou na tradução nesta época de
        // página/variante de FPU — nem tenta de novo (o interpretador, que
        // é a referência, executa a instrução). Sem isto, cada visita a
        // uma instrução não traduzível repetia a tradução inteira.
        let dead_key = page_epoch
            .wrapping_mul(2)
            .wrapping_add(if fpu.is_some() { 1 } else { 0 })
            ^ self
                .epoch_at(regs.eip as usize / 4096 + 1)
                .wrapping_mul(0x9E37_79B1);
        if self.dead[s] == dead_key {
            return Ok(false);
        }
        // Erro na tradução → interpretador (e marca o slot como morto).
        let prof_t0 = if self.prof {
            Some(std::time::Instant::now())
        } else {
            None
        };
        // Histograma de execuções por bloco (`EMU_BLOCKHIST`, perf4
        // icache): aloca o contador deste bloco e aponta o global p/
        // ele antes de traduzir; o tradutor emite o incremento no ponto
        // de entrada comum. Se a tradução falhar, o slot fica sem uso
        // (só um buraco na sequência — o dump itera sobre os blocos,
        // não sobre os slots).
        let bh_slot = if self.blockhist {
            let (slot, ctr) = self.blockhist_alloc();
            crate::block::set_blockhist_ctr(ctr as u64);
            slot
        } else {
            u32::MAX
        };
        let blk = match translate(bytes, regs.eip, regs, fpu.is_some()) {
            Ok(b) => b,
            Err(_) => {
                crate::block::set_blockhist_ctr(0);
                self.dead[s] = dead_key;
                return Ok(false);
            }
        };
        crate::block::set_blockhist_ctr(0);
        if blk.code.is_empty() {
            self.dead[s] = dead_key;
            return Ok(false);
        }
        let idx = self.compile(
            &blk.code,
            regs.eip,
            blk.insn_count,
            blk.x86_len,
            blk.writes_mem,
            blk.touches_mem,
            page_epoch,
            blk.sets_flags,
            blk.last_flag_kind,
            blk.first_flag_kind,
            blk.has_x87,
            blk.entry_eflags,
            blk.chain_offset,
            blk.regalloc,
            &blk.chain_links,
            blk.mem_mix,
            &blk.labs_addrs,
            bh_slot,
            &blk.fault_sites,
        )?;
        if let Some(t) = prof_t0 {
            self.prof_translate_ns += t.elapsed().as_nanos() as u64;
        }
        self.table[s] = idx as u32;
        let (ptr, insn_count, sets_flags, writes_mem, touches_mem, block_has_x87, block_regalloc) = {
            let c = &self.blocks[idx];
            (
                c.ptr,
                c.insn_count,
                c.sets_flags,
                c.writes_mem,
                c.touches_mem,
                c.has_x87,
                c.regalloc,
            )
        };
        unsafe {
            self.run_block(
                ptr,
                insn_count,
                sets_flags,
                writes_mem,
                touches_mem,
                block_has_x87,
                block_regalloc,
                regs,
                mem_base,
                covered,
                bailout,
                fpu.as_deref_mut(),
            )
        }
    }

    /// Executa um bloco já compilado e sincroniza os registradores.
    #[cfg(target_arch = "aarch64")]
    #[allow(clippy::too_many_arguments)]
    unsafe fn run_block(
        &mut self,
        ptr: *mut u8,
        insn_count: u32,
        sets_flags: bool,
        writes_mem: bool,
        touches_mem: bool,
        block_has_x87: bool,
        block_regalloc: bool,
        regs: &mut Registers,
        mem_base: *mut u8,
        covered: &mut u32,
        bailout: &mut bool,
        mut fpu: Option<&mut emu_cpu::x87::Fpu>,
    ) -> Result<bool, JitError> {
        // Cada chamada aqui é UM despacho ao código gerado — e executa uma
        // cadeia inteira. Contar despachos (não blocos) é o que mede o
        // efeito do encadeamento (ver `dispatches`).
        self.dispatches += 1;
        if block_regalloc {
            self.dispatch_regalloc
                .set(self.dispatch_regalloc.get() + 1);
        }
        let prof_sample = self.prof && (self.dispatches & 1023) == 0;
        let prof_t0 = if self.prof {
            Some(std::time::Instant::now())
        } else {
            None
        };
        // `chain_wrote_mem` começa com o flag do bloco de entrada; o
        // resolvedor faz OR com o de cada alvo encadeado (ver
        // `chain_resolve`). Sem isso o verificador usaria só o primeiro
        // bloco e daria falso positivo quando a cadeia escreve memória.
        self.chain_wrote_mem.set(writes_mem);
        let regs_t0 = if prof_sample {
            Some(std::time::Instant::now())
        } else {
            None
        };
        let mut regarray = regs_to_array(regs);
        if let Some(t) = regs_t0 {
            let ns = t.elapsed().as_nanos() as u64 * 1024;
            self.prof_regs_sync_ns += ns;
            self.prof_regs_sync_entry_ns += ns;
        }
        // Staging do sync lazy de XMM/MM (o prólogo do bloco SSE lê daqui;
        // o slot W_XMM_SYNCED fica 0 pelo zero seletivo em
        // `regs_to_array`).
        // O array é `MaybeUninit` (ver `regs_to_array`): escrita e
        // leitura são sempre por slot, via ponteiro — nunca um
        // `assume_init` do array inteiro.
        let regptr = regarray.as_mut_ptr().cast::<u32>();
        // SAFETY: índices dentro de REGARRAY_LEN; os slots lidos foram
        // escritos por `regs_to_array`, aqui ou pelo código gerado
        // (auditoria em `regs_to_array`).
        let slot = |i: usize| unsafe { regptr.add(i).read() };
        let put = |i: usize, v: u32| unsafe { regptr.add(i).write(v) };
        let xmm_ptr = regs.xmm.as_ptr() as usize;
        put(W_XMM_PTR_LO, xmm_ptr as u32);
        put(W_XMM_PTR_HI, (xmm_ptr >> 32) as u32);
        let mm_ptr = regs.mm.as_ptr() as usize;
        put(W_MM_PTR_LO, mm_ptr as u32);
        put(W_MM_PTR_HI, (mm_ptr >> 32) as u32);
        // Estado da FPU — sync LAZY (perf4-lazyfpu): o `run_block` NÃO
        // copia mais a FPU em todo despacho com FPU (81% desperdiçado no
        // Antz 500M, 99,7% no Batman). O prólogo do primeiro bloco x87 da
        // cadeia chama `fpu_sync_lazy` (endereço nos slots 16..=17, ver
        // `W_FPU_HELPER`) quando o flag do slot 103 ainda está 0 — vale
        // p/ a entrada pelo despachante e p/ elos remendados, sem passar
        // pelo resolvedor. O slot 103 começa 0 (zero seletivo em
        // `regs_to_array`) e o helper o marca; o contador `fpusync` é
        // lido dele depois da cadeia (abaixo). O caminho sem FPU continua
        // envenenando os remendos x87 como antes.
        let entry_has_x87 = block_has_x87 && fpu.is_some();
        if entry_has_x87 {
            self.fpu_entry_x87.set(self.fpu_entry_x87.get() + 1);
        }
        if fpu.is_none() {
            // Despacho sem FPU: desfaz remendos x87 (um elo remendado leria
            // slots zerados) e impede novos remendos x87 neste Jit.
            self.x87_patch_poisoned.set(true);
            let patches = std::mem::take(&mut *self.x87_patches.borrow_mut());
            for (bl_addr, orig) in patches {
                let waddr = self.write_ptr(bl_addr as *mut u8);
                unsafe {
                    core::ptr::write_unaligned(waddr as *mut u32, orig);
                    flush_icache(bl_addr as *mut u8, 4);
                }
            }
        }
        self.chain_has_x87.set(entry_has_x87);
        let _ = block_regalloc;
        let fpu_ptr = fpu
            .as_deref_mut()
            .map(|f| f as *mut emu_cpu::x87::Fpu)
            .unwrap_or(core::ptr::null_mut());
        // Endereço do resolvedor de encadeamento (slots 18..=19, 64 bits):
        // o trampolim de cada chunk o lê daqui (`ldr x9, [x0, #72]`).
        // O array não é zerado por inteiro (`regs_to_array` só zera os
        // slots que precisam — ver lá), então grava aqui, a cada despacho.
        let resolver_addr = chain_resolve as *const () as usize;
        put(W_RESOLVER, resolver_addr as u32);
        put(W_RESOLVER + 1, (resolver_addr >> 32) as u32);
        // Endereço do helper do sync lazy da FPU (slots 16..=17, 64 bits):
        // o prólogo do bloco x87 o lê daqui (`ldr x9, [x0, #64]` +
        // `blr x9`). Mesmo padrão do resolvedor, a cada despacho.
        let fpu_helper_addr = fpu_sync_lazy as *const () as usize;
        put(W_FPU_HELPER, fpu_helper_addr as u32);
        put(W_FPU_HELPER + 1, (fpu_helper_addr >> 32) as u32);
        // Base da tabela de épocas (SMC): o prólogo carrega em X24;
        // 0 sem tabela (bump pula via cbz).
        let epoch_addr = self.epoch_table as usize;
        put(W_EPOCH_TABLE, epoch_addr as u32);
        put(W_EPOCH_TABLE + 1, (epoch_addr >> 32) as u32);
        // `X1` = base da memória do guest; `X2` = ponteiro para o `fs_base`
        // (endereço da base de memória + `fs_base` do guest).
        let fs_ptr = unsafe { mem_base.add(regs.fs_base as usize) };
        // SAFETY: `ptr` é código AArch64 válido já compilado; os ponteiros
        // apontam para memória viva do processo.
        let f: unsafe extern "C" fn(*mut u32, *mut u8, *mut u8) =
            unsafe { std::mem::transmute(ptr) };
        let jb = std::ptr::addr_of_mut!(JMP_BUF) as *mut libc::c_void;
        // O resolvedor de encadeamento (chamado pelo código gerado) lê o
        // cache por este estático. Só vale durante a chamada a `f`.
        unsafe {
            CHAIN_JIT = self as *const Jit;
            CHAIN_FPU = fpu_ptr;
        }
        // Só precisa do `setjmp` (e do contador global) se o bloco acessa
        // memória do guest; blocos puramente de registrador/imediato não podem
        // gerar SIGSEGV. Isso evita o custo do `sigsetjmp` no caminho quente.
        let prof_native_t0 = if self.prof {
            Some(std::time::Instant::now())
        } else {
            None
        };
        let faulted = if touches_mem {
            // SAFETY: o buffer é estático e só usado nesta thread; o handler faz
            // `jmp_back` para cá se o código gerado tocar memória inválida.
            unsafe {
                JIT_ACTIVE = 1;
                if jmp_save(jb) != 0 {
                    JIT_ACTIVE = 0;
                    true
                } else {
                    f(regptr, mem_base, fs_ptr);
                    JIT_ACTIVE = 0;
                    false
                }
            }
        } else {
            unsafe { f(regptr, mem_base, fs_ptr) };
            false
        };
        unsafe {
            CHAIN_JIT = core::ptr::null();
            CHAIN_FPU = core::ptr::null_mut();
        }
        // Sync lazy da FPU: o flag do slot 103 diz se o helper rodou
        // neste despacho (vale no caminho com fault e sem fault).
        if slot(W_FPU_SYNCED) != 0 {
            self.fpu_sync_calls.set(self.fpu_sync_calls.get() + 1);
        }
        if let Some(t) = prof_native_t0 {
            let ns = t.elapsed().as_nanos() as u64;
            self.prof_native_ns += ns;
            if prof_sample {
                // Bucket pelo tipo do bloco de ENTRADA (a cadeia mistura
                // tipos; é a atribuição disponível sem instrumentar o
                // código gerado).
                let b = if block_regalloc {
                    0
                } else if block_has_x87 {
                    1
                } else if touches_mem && writes_mem {
                    2
                } else if touches_mem {
                    3
                } else {
                    4
                };
                self.prof_natbk_ns[b] += ns * 1024;
                self.prof_natbk_n[b] += 1;
            }
        }
        if faulted {
            // Precise resume (§2 do design em
            // `out/validate-render/jit-speed-findings.md`): o código gerado
            // já gravou no array o estado parcial — os registradores das
            // instruções anteriores ao acesso que faltou e o slot 13
            // (`W_FAULT_INFO`) com `(delta << 6) | count`: `delta` = offset
            // em bytes da instrução que faltou a partir do início do bloco,
            // `count` = instruções já completadas antes dela. Sincroniza
            // tudo e devolve `bailout`; o chamador conta o prefixo e o
            // interpretador retoma na instrução exata (levantando o
            // `MemoryFault` se ela mesma for inválida). As flags vêm dos
            // metadados do array (nunca do `NZCV`, perdido no `longjmp`); se
            // nenhum flag-setter executou ainda, o tipo é 0 e a conversão é
            // um no-op.
            // `regs.eip` após `array_to_regs` é o eip de entrada do bloco
            // (slot 8 — ver `block.rs`: o epílogo e os alvos dinâmicos só
            // escrevem o slot 8 após o acesso que poderia faltar), então o
            // eip da instrução que faltou é entrada + delta.
            // **Encadeamento:** o fault pode acontecer num bloco que NÃO é o
            // primeiro da cadeia — o slot 14 (`W_COUNT`) guarda a contagem
            // acumulada dos blocos anteriores, e o prefixo deste bloco vem
            // do valor empacotado. `covered` = soma dos dois. Sem cadeia o
            // slot 14 é 0 no fault, então o resultado é o mesmo de antes.
            // SAFETY: contrato de `array_to_regs` (slots escritos).
            unsafe { array_to_regs(regptr, regs, slot(W_CHAIN_X87) & 2 != 0) };
            if entry_has_x87 || slot(W_CHAIN_X87) & 1 != 0 || self.chain_has_x87.get() {
                if let Some(f) = fpu.as_deref_mut() {
                    unsafe { array_to_fpu(regptr, f) };
                }
            }
            if sets_flags || slot(10) != 0 {
                regs.eflags = unsafe { flags_to_x86(regptr, regs.eflags) };
            }
            // A cadeia pode ter escrito memória (o flag do slot 20 é
            // gravado pelo epílogo/stub de cada bloco que escreve — cobre
            // também elos já remendados para `b`, que não passam pelo
            // resolvedor). Só vale no caminho sem fault; com fault o
            // `try_run` devolve `bailout` e o verificador não compara.
            self.chain_wrote_mem
                .set(writes_mem || slot(W_CHAIN_WROTE_MEM) != 0);
            // (delta,count) pelo PC do fault no registro de sítios (o
            // slot 13 não é mais escrito — fallback defensivo p/ 0).
            let packed = {
                if !self.fault_sites_sorted {
                    self.fault_sites.sort_unstable();
                    self.fault_blocks.sort_unstable();
                    self.fault_sites_sorted = true;
                }
                let pc = unsafe { FAULT_PC } as usize;
                match self.fault_sites.binary_search_by(|(addr, _)| addr.cmp(&pc)) {
                    Ok(i) => self.fault_sites[i].1,
                    Err(0) => slot(13),
                    Err(i) => self.fault_sites[i - 1].1,
                }
            };
            let delta = packed >> 8;
            let count = packed & 255;
            // EIP da instrução que faltou: faixa do bloco pelo PC
            // (o slot 8 não acompanha mais os saltos remendados).
            let pc = unsafe { FAULT_PC } as usize;
            let block_eip = self
                .fault_blocks
                .binary_search_by(|&(start, end, _)| {
                    if pc < start {
                        core::cmp::Ordering::Greater
                    } else if pc >= end {
                        core::cmp::Ordering::Less
                    } else {
                        core::cmp::Ordering::Equal
                    }
                })
                .ok()
                .map(|i| self.fault_blocks[i].2);
            regs.eip = match block_eip {
                Some(be) => be.wrapping_add(delta),
                None => regs.eip.wrapping_add(delta),
            };
            *covered = (unsafe { FAULT_COUNT } as u32).wrapping_add(count);
            *bailout = true;
            if let Some(t) = prof_t0 {
                self.prof_runblock_ns += t.elapsed().as_nanos() as u64;
            }
            return Ok(false);
        }
        let regs_t0 = if prof_sample {
            Some(std::time::Instant::now())
        } else {
            None
        };
        // SAFETY: contrato de `array_to_regs` (slots escritos).
        unsafe { array_to_regs(regptr, regs, slot(W_CHAIN_X87) & 2 != 0) };
        if let Some(t) = regs_t0 {
            let ns = t.elapsed().as_nanos() as u64 * 1024;
            self.prof_regs_sync_ns += ns;
            self.prof_regs_sync_exit_ns += ns;
        }
        if slot(W_CHAIN_X87) & 2 != 0 {
            self.sse_touch_calls.set(self.sse_touch_calls.get() + 1);
        }
        if entry_has_x87 || slot(W_CHAIN_X87) & 1 != 0 || self.chain_has_x87.get() {
            if !entry_has_x87 {
                self.fpu_chain_x87.set(self.fpu_chain_x87.get() + 1);
            }
            if let Some(f) = fpu.as_deref_mut() {
                unsafe { array_to_fpu(regptr, f) };
            }
        }
        // Converte as flags ARM (NZCV) para o formato x86 (EFLAGS).
        // `sets_flags` é do PRIMEIRO bloco da cadeia; `W_KIND != 0` diz se
        // ALGUM bloco da cadeia mexeu em flags (o slot 10 só é escrito por
        // flag-setters e começa em 0). Sem isso, um bloco posterior que
        // mexesse em flags teria as flags perdidas.
        if sets_flags || slot(10) != 0 {
            regs.eflags = unsafe { flags_to_x86(regptr, regs.eflags) };
        }
        // Flag de escrita da cadeia (slot 20, ver o comentário no caminho
        // de fault): o epílogo/stub de cada bloco que escreve grava 1.
        self.chain_wrote_mem
            .set(writes_mem || slot(W_CHAIN_WROTE_MEM) != 0);
        // Instruções x86 **executadas**: o código gerado grava a contagem no
        // slot 14 (`W_COUNT` em `block.rs`) — total no epílogo, parcial num
        // stub de `jcc` tomado (o caminho reto após o salto não executou).
        // `insn_count` (total traduzido) só serve de fallback defensivo.
        let executed = slot(14);
        *covered = if executed != 0 { executed } else { insn_count };
        // Contagem dinâmica de acessos (`EMU_MEMCNT`): o código gerado
        // somou o mix empacotado no slot 118 (u64, slots 118..=119) a
        // cada bloco/stub da cadeia; o array é zerado a cada despacho
        // (`regs_to_array`), então o valor é o total deste despacho.
        if self.memcnt {
            let packed = slot(W_MEMCNT) as u64 | ((slot(W_MEMCNT + 1) as u64) << 32);
            self.memcnt_counts[0] += packed & 0xFFFF;
            self.memcnt_counts[1] += (packed >> 16) & 0xFFFF;
            self.memcnt_counts[2] += (packed >> 32) & 0xFFFF;
            self.memcnt_counts[3] += (packed >> 48) & 0xFFFF;
            // Contadores absolutos (perf3 LABS): totais por tamanho,
            // faixas de `disp` e R4 — ver `block.rs` (`pack_mem_mix_abs*`).
            let abs = slot(W_MEMCNT_ABS) as u64
                | ((slot(W_MEMCNT_ABS + 1) as u64) << 32);
            self.memcnt_abs_counts[0] += abs & 0xFFFF;
            self.memcnt_abs_counts[1] += (abs >> 16) & 0xFFFF;
            self.memcnt_abs_counts[2] += (abs >> 32) & 0xFFFF;
            self.memcnt_abs_counts[3] += (abs >> 48) & 0xFFFF;
            let rng = slot(W_MEMCNT_ABS_RNG) as u64
                | ((slot(W_MEMCNT_ABS_RNG + 1) as u64) << 32);
            self.memcnt_rng_counts[0] += rng & 0xFFFF;
            self.memcnt_rng_counts[1] += (rng >> 16) & 0xFFFF;
            self.memcnt_rng_counts[2] += (rng >> 32) & 0xFFFF;
            self.memcnt_rng_counts[3] += (rng >> 48) & 0xFFFF;
            self.memcnt_r4_count += slot(W_MEMCNT_ABS_R4) as u64;
            // Contadores LNEG/LPOS_NO (perf4 LNEG): FOLD/FAR
            // loads/stores + movzx/movsx — ver `block.rs`
            // (`pack_mem_mix_lneg_fold`/`pack_mem_mix_lneg_far`/
            // `pack_mem_mix_zx`).
            let lfold = slot(W_MEMCNT_LNEG_FOLD) as u64
                | ((slot(W_MEMCNT_LNEG_FOLD + 1) as u64) << 32);
            self.memcnt_lneg_fold_counts[0] += lfold & 0xFFFF;
            self.memcnt_lneg_fold_counts[1] += (lfold >> 16) & 0xFFFF;
            self.memcnt_lneg_fold_counts[2] += (lfold >> 32) & 0xFFFF;
            self.memcnt_lneg_fold_counts[3] += (lfold >> 48) & 0xFFFF;
            let lfar = slot(W_MEMCNT_LNEG_FAR) as u64
                | ((slot(W_MEMCNT_LNEG_FAR + 1) as u64) << 32);
            self.memcnt_lneg_far_counts[0] += lfar & 0xFFFF;
            self.memcnt_lneg_far_counts[1] += (lfar >> 16) & 0xFFFF;
            self.memcnt_lneg_far_counts[2] += (lfar >> 32) & 0xFFFF;
            self.memcnt_lneg_far_counts[3] += (lfar >> 48) & 0xFFFF;
            let zx = slot(W_MEMCNT_ZX) as u64
                | ((slot(W_MEMCNT_ZX + 1) as u64) << 32);
            self.memcnt_zx_counts[0] += zx & 0xFFFF;
            self.memcnt_zx_counts[1] += (zx >> 16) & 0xFFFF;
            self.memcnt_zx_counts[2] += (zx >> 32) & 0xFFFF;
            self.memcnt_zx_counts[3] += (zx >> 48) & 0xFFFF;
        }
        if prof_sample {
            let b = if block_regalloc {
                0
            } else if block_has_x87 {
                1
            } else if touches_mem && writes_mem {
                2
            } else if touches_mem {
                3
            } else {
                4
            };
            self.prof_natbk_cov[b] += *covered as u64;
        }
        // `writes_mem` é lido pelo chamador via `block_writes_mem` antes de
        // rodar; aqui só mantemos o parâmetro para simetria do cache.
        let _ = writes_mem;
        if let Some(t) = prof_t0 {
            self.prof_runblock_ns += t.elapsed().as_nanos() as u64;
        }
        Ok(true)
    }

    /// Stub em outras arquiteturas: sempre *bailout* para o interpretador.
    #[cfg(not(target_arch = "aarch64"))]
    pub fn try_run(
        &mut self,
        _regs: &mut Registers,
        _mem_base: *mut u8,
        _bytes: &[u8],
        _covered: &mut u32,
        _bailout: &mut bool,
        _page_epoch: u32,
    ) -> Result<bool, JitError> {
        Ok(false)
    }

    /// Stub em outras arquiteturas: sempre *bailout* para o interpretador.
    #[cfg(not(target_arch = "aarch64"))]
    pub fn try_run_fpu(
        &mut self,
        _regs: &mut Registers,
        _mem_base: *mut u8,
        _bytes: &[u8],
        _covered: &mut u32,
        _bailout: &mut bool,
        _page_epoch: u32,
        _fpu: &mut emu_cpu::x87::Fpu,
    ) -> Result<bool, JitError> {
        Ok(false)
    }

    /// Instala (uma vez por processo) o tratamento de SIGSEGV que recupera de
    /// acessos inválidos feitos pelo código JIT.
    ///
    /// Quando o código gerado acessa um endereço fora do espaço de 4 GB do
    /// guest, o host leva SIGSEGV. O handler `longjmp`a de volta para
    /// [`Jit::try_run`], que retorna `Ok(false)` e deixa o interpretador
    /// levantar `MemoryFault` — idêntico ao comportamento sem JIT.
    #[cfg(target_arch = "aarch64")]
    pub fn install_fault_handler() {
        use std::sync::Once;
        static ONCE: Once = Once::new();
        ONCE.call_once(|| unsafe {
            // Buffer alternativo: o handler roda sobre a pilha do sinal.
            static mut ALTSTACK: [u8; 64 * 1024] = [0; 64 * 1024];
            let mut ss: libc::stack_t = std::mem::zeroed();
            ss.ss_sp = std::ptr::addr_of_mut!(ALTSTACK) as *mut libc::c_void;
            ss.ss_size = 64 * 1024;
            ss.ss_flags = 0;
            libc::sigaltstack(&ss, std::ptr::null_mut());

            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = jit_sigsegv as *const () as usize;
            sa.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK | libc::SA_NODEFER;
            libc::sigemptyset(&mut sa.sa_mask);
            libc::sigaction(libc::SIGSEGV, &sa, std::ptr::null_mut());
            libc::sigaction(libc::SIGBUS, &sa, std::ptr::null_mut());
        });
    }

    /// Stub: outras arquiteturas não instalam handler (não há acesso direto).
    #[cfg(not(target_arch = "aarch64"))]
    pub fn install_fault_handler() {}

    /// Aloca `bytes` de código executável dentro de um chunk (W^X).
    ///
    /// Devolve `(exec, write)`: `exec` é o endereço que vai para
    /// `Compiled.ptr` (e que o código gerado usa); `write` é o endereço do
    /// mapeamento RW, por onde o JIT escreve o código. Os chunks permanecem
    /// vivos até o `Jit` cair (ou `invalidate`). O `flush_icache` é feito
    /// pelo chamador, por bloco (sobre o endereço de execução).
    ///
    /// PGO (perf4 icache): `tier` 0 = chunk frio (comportamento de
    /// antes); 1..=3 = tiers quentes (`hot_chunks`), um por tier — é o
    /// que empacota cada conjunto quente em poucas páginas. Com o
    /// perfil vazio todo bloco cai no tier 0.
    #[cfg(target_arch = "aarch64")]
    fn alloc_code(&mut self, bytes: usize, tier: u8) -> Result<(*mut u8, *mut u8), JitError> {
        match tier {
            0 => alloc_in(&mut self.chunks, &mut self.chunk_used, bytes),
            1 => alloc_in(
                &mut self.hot_chunks[0].chunks,
                &mut self.hot_chunks[0].used,
                bytes,
            ),
            2 => alloc_in(
                &mut self.hot_chunks[1].chunks,
                &mut self.hot_chunks[1].used,
                bytes,
            ),
            _ => alloc_in(
                &mut self.hot_chunks[2].chunks,
                &mut self.hot_chunks[2].used,
                bytes,
            ),
        }
    }

    /// Trampolim de encadeamento do chunk que contém `addr` (a base do
    /// chunk). O `bl` da sequência de encadeamento aponta para ele (sempre
    /// ao alcance, <1 MiB), nunca direto para o resolvedor.
    #[cfg(target_arch = "aarch64")]
    fn trampoline_for(&self, addr: *mut u8) -> *mut u8 {
        let a = addr as usize;
        let all = self
            .chunks
            .iter()
            .chain(self.hot_chunks.iter().flat_map(|t| t.chunks.iter()));
        for c in all {
            let b = c.exec_base as usize;
            if a >= b && a < b + c.len {
                return c.exec_base;
            }
        }
        // Não achou (não deveria acontecer): usa o último chunk.
        self.chunks
            .last()
            .or_else(|| self.hot_chunks.iter().rev().find_map(|t| t.chunks.last()))
            .map(|c| c.exec_base)
            .unwrap_or(addr)
    }

    /// Converte um endereço de EXECUÇÃO (mapeamento RX) para o endereço de
    /// ESCRITA correspondente (mapeamento RW do mesmo chunk). No fallback RWX
    /// os dois são o mesmo endereço, então devolver `exec` é correto.
    #[cfg(target_arch = "aarch64")]
    fn write_ptr(&self, exec: *mut u8) -> *mut u8 {
        let a = exec as usize;
        let all = self
            .chunks
            .iter()
            .chain(self.hot_chunks.iter().flat_map(|t| t.chunks.iter()));
        for c in all {
            let b = c.exec_base as usize;
            if a >= b && a < b + c.len {
                // SAFETY: mesmo chunk, mesmo offset.
                return unsafe { c.write_base.add(a - b) };
            }
        }
        exec
    }

    /// Remove sítios/faixas de fault dentro das faixas mortas
    /// (ordenadas, sem sobreposição) — poda do ACHADO-013.
    fn prune_fault_ranges(&mut self, ranges: &[(usize, usize)]) {
        if ranges.is_empty() {
            return;
        }
        let inside = |addr: usize| {
            ranges
                .binary_search_by(|&(lo, hi)| {
                    if addr < lo {
                        core::cmp::Ordering::Greater
                    } else if addr >= hi {
                        core::cmp::Ordering::Less
                    } else {
                        core::cmp::Ordering::Equal
                    }
                })
                .is_ok()
        };
        self.fault_sites.retain(|&(addr, _)| !inside(addr));
        self.fault_blocks.retain(|&(lo, _, _)| !inside(lo));
        self.fault_sites_sorted = false;
    }

    /// Evicção incremental (Fase 4, ACHADO-013): evicta a metade mais
    /// antiga dos blocos vivos (ordem de compilação = ordem do Vec).
    /// Limpa os slots da table, desfaz elos remendados p/ os evictados
    /// num scan único pelos `chain_links` dos vivos (o
    /// `unpatch_links_to` por bloco seria O(n²)), poda
    /// fault_sites/fault_blocks e marca mortos. Preserva o cache
    /// negativo (`dead`) e os chunks (liberados só no teto duro).
    /// `resolve_gen` sobe: entradas cacheadas do resolvedor que
    /// apontam p/ evictados morrem juntas.
    #[cfg(target_arch = "aarch64")]
    fn evict_oldest_half(&mut self) {
        let live = self.live_blocks;
        if live == 0 {
            return;
        }
        let target = live / 2;
        let mut evicted = 0usize;
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        for i in 0..self.blocks.len() {
            if evicted >= target {
                break;
            }
            if self.blocks[i].dead {
                continue;
            }
            self.blocks[i].dead = true;
            self.live_blocks -= 1;
            self.dead_blocks += 1;
            evicted += 1;
            let b = &self.blocks[i];
            ranges.push((b.ptr as usize, b.ptr as usize + b.code_len as usize));
            let s = slot(b.eip);
            if self.table[s] == i as u32 {
                self.table[s] = CACHE_EMPTY;
            }
        }
        if evicted == 0 {
            return;
        }
        ranges.sort_unstable();
        // Unpatch em lote: só o `b` antecipado de cada elo pode apontar
        // p/ outro bloco; restaura p/ o SETUP do próprio elo.
        let inside = |addr: usize| {
            ranges
                .binary_search_by(|&(lo, hi)| {
                    if addr < lo {
                        core::cmp::Ordering::Greater
                    } else if addr >= hi {
                        core::cmp::Ordering::Less
                    } else {
                        core::cmp::Ordering::Equal
                    }
                })
                .is_ok()
        };
        let mut restored = 0usize;
        for b in &self.blocks {
            if b.dead {
                continue;
            }
            for &(early_pos, setup_pos, _, _) in &b.chain_links {
                // SAFETY: dentro do chunk do bloco vivo.
                let addr = unsafe { (b.ptr as *const u32).add(early_pos) };
                let w = unsafe { core::ptr::read_unaligned(addr) };
                if (w >> 26) != 0b000101 {
                    continue;
                }
                let off = ((w & 0x03FF_FFFF) as i32) << 6 >> 6;
                let tgt = (addr as isize).wrapping_add((off as isize) * 4) as usize;
                if inside(tgt) {
                    let noff = (setup_pos as i32 - early_pos as i32) as u32 & 0x03FF_FFFF;
                    unsafe {
                        let waddr = self.write_ptr(addr as *mut u8);
                        core::ptr::write_unaligned(waddr as *mut u32, 0x1400_0000u32 | noff);
                        flush_icache(addr as *mut u8, 4);
                    }
                    restored += 1;
                }
            }
        }
        self.unpatch_restored
            .set(self.unpatch_restored.get() + restored as u64);
        // Remendos x87 dentro de blocos evictados: fora da lista
        // (restaurá-los escreveria em código morto; inócuo mas sujo).
        self.x87_patches.borrow_mut().retain(|&(bl, _)| !inside(bl));
        self.prune_fault_ranges(&ranges);
        self.resolve_gen.set(self.resolve_gen.get().wrapping_add(1));
        self.evictions += 1;
        self.evicted_blocks += evicted as u64;
    }

    /// Desfaz os remendos de encadeamento que apontam para o bloco em
    /// `[ptr, ptr+code_len)`.
    ///
    /// Quando um bloco é descartado (a página do código foi reescrita —
    /// auto-patch), uma cadeia remendada continuaria saltando direto para o
    /// código velho sem passar pelo despachante (que é quem revalida a
    /// época). A varredura restaura cada `b` remendado para o `bl` original
    /// ao TRAMPOLIM do chunk — na próxima execução da aresta o resolvedor
    /// revalida o alvo (e remenda de novo se ainda for válido). (O `bl`
    /// nunca aponta direto para o resolvedor: ele pode estar a mais de
    /// ±128 MiB — ver o trampolim.)
    ///
    /// O tradutor nunca emite `b` incondicional (só `b_cond` nos `jcc`),
    /// então todo `b` no código gerado é um remendo de cadeia. A varredura
    /// só toca em `b`s cujo alvo cai dentro deste bloco. É O(código total)
    /// e só roda num descarte por época (auto-patch, raro).
    #[cfg(target_arch = "aarch64")]
    fn unpatch_links_to(&self, ptr: *mut u8, code_len: u32) {
        let start = ptr as usize;
        let end = start + code_len as usize;
        let mut restored = 0usize;
        for b in &self.blocks {
            // O próprio bloco descartado não precisa (seu código está morto).
            if b.ptr == ptr {
                continue;
            }
            let nwords = (b.code_len / 4) as usize;
            for i in 0..nwords {
                // SAFETY: dentro do chunk do bloco.
                let addr = unsafe { (b.ptr as *const u32).add(i) };
                let w = unsafe { core::ptr::read_unaligned(addr) };
                if (w >> 26) != 0b000101 {
                    continue;
                }
                // `b`: decodifica o alvo (offset de 26 bits com sinal).
                let off = ((w & 0x03FF_FFFF) as i32) << 6 >> 6;
                let target = (addr as isize).wrapping_add((off as isize) * 4) as usize;
                if target < start || target >= end {
                    continue;
                }
                // `b` antecipado de um elo deste bloco remendado p/ o bloco
                // invalidado: restaura-o p/ o SETUP do próprio elo (a
                // próxima execução volta a passar pelo resolvedor).
                let idx = (addr as usize - b.ptr as usize) / 4;
                if let Some(&(_, setup_pos, _, _)) = b.chain_links.iter().find(|&&(e, _, _, _)| e == idx) {
                    let off = (setup_pos as i32 - idx as i32) as u32 & 0x03FF_FFFF;
                    unsafe {
                        let waddr = self.write_ptr(addr as *mut u8);
                        core::ptr::write_unaligned(waddr as *mut u32, 0x1400_0000u32 | off);
                        flush_icache(addr as *mut u8, 4);
                    }
                    restored += 1;
                    continue;
                }
                // Restaura o `bl` ao trampolim do chunk deste bloco. `addr`
                // é um endereço de EXECUÇÃO — escreve via o mapeamento RW.
                let trampoline = self.trampoline_for(addr as *mut u8) as usize;
                let bl_off = (trampoline as isize - addr as isize) / 4;
                if (-(1 << 25)..(1 << 25)).contains(&bl_off) {
                    let bl = 0x9400_0000u32 | ((bl_off as u32) & 0x03FF_FFFF);
                    unsafe {
                        let waddr = self.write_ptr(addr as *mut u8);
                        core::ptr::write_unaligned(waddr as *mut u32, bl);
                        flush_icache(addr as *mut u8, 4);
                    }
                    restored += 1;
                }
            }
        }
        self.unpatch_restored
            .set(self.unpatch_restored.get() + restored as u64);
        if restored > 0 && std::env::var("JIT_DEBUG").is_ok() {
            eprintln!("[jit] unpatch: {restored} elo(s) para {ptr:p} desfeito(s)");
        }
    }

    #[cfg(target_arch = "aarch64")]
    #[allow(clippy::too_many_arguments)]
    fn compile(
        &mut self,
        code: &[u32],
        eip: u32,
        insn_count: u32,
        x86_len: u32,
        writes_mem: bool,
        touches_mem: bool,
        page_epoch: u32,
        sets_flags: bool,
        last_flag_kind: u32,
        first_flag_kind: u32,
        has_x87: bool,
        entry_eflags: bool,
        chain_offset: u32,
        regalloc: bool,
        chain_links: &[(usize, usize, usize, usize)],
        mem_mix: [u64; 40],
        labs_addrs: &[u32],
        blockhist_slot: u32,
        fault_sites: &[(usize, u32)],
    ) -> Result<usize, JitError> {
        let bytes = code.len() * 4;
        self.code_words_total += code.len() as u64;
        self.translated_insn_total += insn_count as u64;
        for (i, v) in mem_mix.iter().enumerate() {
            self.mem_mix_total[i] += *v;
        }
        // Histograma estático de endereços absolutos (perf3 LABS).
        for &a in labs_addrs {
            *self.labs_addr_total.entry(a).or_insert(0) += 1;
        }
        // Aloca o bloco num *chunk* grande (bump allocator, mapeamento duplo
        // W^X), em vez de um `mmap` por bloco. Isso mantém o RSS baixo
        // (poucos chunks) mesmo com centenas de milhares de blocos.
        // `ptr` é o endereço de EXECUÇÃO (vai para `Compiled.ptr`);
        // `dst` é o endereço de ESCRITA do mesmo trecho (mapeamento RW).
        // PGO (perf4 icache): blocos do perfil quente vão para o tier
        // do seu rank, contíguos — o resto segue no chunk frio.
        let tier = if self.hot_eips[0].contains(&eip) {
            1
        } else if self.hot_eips[1].contains(&eip) {
            2
        } else if self.hot_eips[2].contains(&eip) {
            3
        } else {
            0
        };
        let (ptr, write_ptr) = self.alloc_code(bytes, tier)?;
        let dst = write_ptr as *mut u32;
        for (i, w) in code.iter().enumerate() {
            // SAFETY: dentro do chunk recém-alocado.
            unsafe { std::ptr::write_unaligned(dst.add(i), *w) };
        }
        // Preenche os `bl`s dos pontos de encadeamento com o endereço do
        // TRAMPOLIM do chunk (`trampoline_for`), não do resolvedor direto:
        // o resolvedor (no `.text`) pode estar a mais de ±128 MiB dos
        // chunks (medido: trilhões sob QEMU), fora do alcance do `bl`. O
        // trampolim fica no mesmo chunk (<1 MiB, sempre ao alcance) e
        // salta para o resolvedor por endereço lido do array. O tradutor
        // emitiu um placeholder (offset 0) porque não sabia onde o bloco
        // seria alocado. Se por algum motivo o trampolim estiver fora do
        // alcance (não acontece — mesmo chunk), o `bl` vira um `b` para o
        // `ret` da sequência e a aresta volta ao despachante (correto, só
        // sem encadear).
        // Registra os sítios de fault pelo endereço absoluto — o
        // lookup por PC no fault os usa. Vêm do tradutor (mapa
        // host-PC→eip, Fase 4): sem marcador no código gerado e sem
        // varredura do bloco aqui.
        for &(pos, packed) in fault_sites {
            self.fault_sites.push((ptr as usize + pos * 4, packed));
        }
        self.fault_blocks.push((ptr as usize, ptr as usize + bytes, eip));
        self.fault_sites_sorted = false;
        let trampoline = self.trampoline_for(ptr) as usize;
        for &(early_pos, _setup_pos, bl_pos, ret_pos) in chain_links {
            // O offset do `bl` é relativo ao endereço de EXECUÇÃO do `bl`
            // (`ptr` + posição); a escrita vai para o endereço de ESCRITA
            // (`dst` + posição) — os dois mapeamentos têm bases diferentes,
            // então não podem ser misturados no cálculo do offset.
            let bl_exec = unsafe { (ptr as *mut u32).add(bl_pos) };
            let off = (trampoline as isize - bl_exec as isize) / 4;
            let word = if (-(1 << 25)..(1 << 25)).contains(&off) {
                0x9400_0000u32 | ((off as u32) & 0x03FF_FFFF)
            } else {
                // Fora do alcance (não acontece — mesmo chunk): remapeia o
                // `b` antecipado direto p/ o `ret` (sem encadear) e pula o
                // `bl` (fica placeholder, nunca executado neste caminho).
                let b_off = (ret_pos as i32 - early_pos as i32) as u32 & 0x03FF_FFFF;
                let early_addr = unsafe { dst.add(early_pos) };
                unsafe { std::ptr::write_unaligned(early_addr, 0x1400_0000u32 | b_off) };
                continue;
            };
            let bl_addr = unsafe { dst.add(bl_pos) };
            unsafe { std::ptr::write_unaligned(bl_addr, word) };
        }
        // No ARM o kernel invalida o cache de instruções ao conceder PROT_EXEC
        // (via mprotect), mas isso **não é confiável** em todos os kernels/
        // aparelhos. Flushamos I/D explicitamente para evitar SIGILL/SIGBUS
        // intermitentes ao executar o bloco gerado.
        // SAFETY: `ptr..ptr+bytes` é a região que acabamos de escrever.
        unsafe { flush_icache(ptr, bytes) };
        if std::env::var("JIT_DEBUG").is_ok() {
            eprintln!(
                "[jit] code at {ptr:p} len={bytes} words={:08x?}",
                &code[..code.len().min(6)]
            );
        }
        self.compiled_since_reset += 1;
        let page_epoch2 = if x86_len > 0
            && (eip as usize) / 4096 != (eip as usize + x86_len as usize - 1) / 4096
        {
            Some(self.epoch_at((eip as usize + x86_len as usize - 1) / 4096))
        } else {
            None
        };
        self.blocks.push(Compiled {
            ptr,
            code_len: bytes as u32,
            insn_count,
            x86_len,
            writes_mem,
            touches_mem,
            eip,
            page_epoch,
            page_epoch2,
            dead: false,
            sets_flags,
            last_flag_kind,
            first_flag_kind,
            has_x87,
            entry_eflags,
            chain_ptr: unsafe { ptr.add(chain_offset as usize) },
            regalloc,
            chain_links: chain_links.to_vec(),
            blockhist_slot,
        });
        self.live_blocks += 1;
        Ok(self.blocks.len() - 1)
    }
}

impl Drop for Jit {
    fn drop(&mut self) {
        self.invalidate();
    }
}

/// Converte os registradores x86 no array que o código gerado espera.
///
/// O array NÃO é zerado por inteiro: `[0u32; 120]` custava ~19 insns de
/// host por despacho (stores Q0 cobrindo os slots 10..=119 — ver
/// `out/perf3-regsync/codegen/run_block.txt`, base a70105a), e só 16
/// slots precisam começar em 0 (10 do regsync + 6 dos contadores
/// absolutos, perf3 LABS). O resto é escrito sempre abaixo, ou
/// nunca é lido sem escrita prévia — auditado slot a slot
/// (perf3-regsync; o relatório tem a tabela completa):
///
/// * 0..=9, 96, 99..=102, 104..=117: escritos abaixo, todo despacho
///   (GPRs/eip/eflags, MXCSR, ponteiros de staging XMM/MM, libm).
/// * 18..=19: escritos pelo `run_block` (endereço do resolvedor).
/// * 11, 12, 15, 21 (meta de flags): NÃO zerados e nem sempre
///   escritos — auditados os ~20 emissores de `W_KIND` em `block.rs`,
///   cada um escreve só os slots que o seu kind lê em `flags_to_x86`,
///   e a leitura lá é preguiçosa por braço (lógica/teste, COMIS/FCOMI,
///   SAHF e POPF nunca escrevem 11/12; mul/imul de 1 operando nunca
///   escrevem 15; adc/sbb e add/sub de 8/16 bits nunca escrevem 21).
///   `W_KIND == 0` (nenhum setter executou — possível com o
///   `sets_flags` do bloco de entrada, ex.: fault antes do setter)
///   retorna cedo em `flags_to_x86`, sem ler meta alguma. O DCE só
///   pula a meta de um setter quando a próxima instrução a sobrescreve
///   (kind + os slots que o kind dela lê; ver
///   `insn_overwrites_flag_meta`). 97 (`W_CF_IN`) é escrito
///   incondicionalmente pelo emissor adc/sbb antes de qualquer leitura.
/// * 16, 17 (`W_FPU_HELPER`): escritos pelo `run_block` a cada despacho
///   (endereço do helper do sync lazy da FPU); o prólogo x87 os lê.
///   Eram o LR salvo (`W_SAVED_LR`), mortos desde o layout novo do
///   `emit_chain` (2026-12-10), que salva o LR na pilha.
/// * 22..=44 (FPU): escritos por `fpu_to_array` quando há FPU; nunca
///   lidos sem FPU (o tradutor termina o bloco antes de qualquer x87
///   quando `has_fpu=false`, o resolvedor recusa alvos x87 com
///   `CHAIN_FPU` nulo, o caminho sem FPU des-remenda as arestas x87
///   antes de executar, e o `try_run_inner` recusa o bloco de entrada
///   x87 sem FPU).
/// * 48..=95 (XMM/MM): só lidos depois de `W_XMM_SYNCED` (slot 98,
///   zerado aqui) — o prólogo SSE os carrega dos ponteiros de staging
///   antes de qualquer leitura.
/// * 103 (`W_FPU_SYNCED`): zerado aqui — o prólogo x87 o usa como flag
///   de sync lazy (o helper o marca; sem o zero, um despacho sem x87
///   herdaria o flag 1 do anterior, pularia o sync e o contador
///   `fpusync` contaria um sync que não aconteceu).
/// * 118..=119 (`W_MEMCNT`): zerados aqui — o epílogo/stub SOMA o mix
///   empacotado (lê antes de escrever; ver `emit_memcnt_add`).
/// * 120..=125 (contadores absolutos, perf3 LABS — `W_MEMCNT_ABS`,
///   `W_MEMCNT_ABS_RNG`, `W_MEMCNT_ABS_R4`): zerados aqui pelo mesmo
///   motivo — o epílogo/stub soma as palavras empacotadas
///   (`emit_memcnt_add_at`); sem o zero, o contador acumularia o
///   valor obsoleto do despacho anterior (o quadro de pilha é
///   reutilizado) e os `[memcnt2]`/`[memcnt3]` viriam errados.
/// * 126..=131 (contadores LNEG/LPOS_NO, perf4 LNEG —
///   `W_MEMCNT_LNEG_FOLD`, `W_MEMCNT_LNEG_FAR`, `W_MEMCNT_ZX`):
///   zerados aqui pelo mesmo motivo (os `[memcnt4]`/`[memcnt5]`/
///   `[memcnt6]` viriam errados).
///
/// Como o array é `MaybeUninit<[u32; REGARRAY_LEN]>` de ponta a ponta
/// (sem `assume_init`), um slot esquecido aqui leria o valor
/// obsoleto do despacho anterior (o mesmo quadro de pilha é reutilizado)
/// — é por isso que a lista acima é exaustiva e qualquer slot novo que
/// o código gerado leia sem escrever antes PRECISA entrar nela (o
/// `EMU_JIT_VERIFY` + os testes diferenciais são a rede de segurança).
fn regs_to_array(regs: &Registers) -> core::mem::MaybeUninit<[u32; REGARRAY_LEN]> {
    // O array viaja como `MaybeUninit` até o fim do despacho: nenhum
    // `assume_init` (que afirmaria os 132 slots inicializados — falso,
    // e o rustc emite `invalid_value`/UB por isso). Cada leitura
    // posterior é de um slot específico, escrito aqui, pelo
    // `run_block`, pelo código gerado ou pelo helper de sync da FPU,
    // conforme a auditoria acima; os slots nunca escritos nunca são
    // lidos. Zerar os 132 slots por despacho é custo medível no
    // celular, por isso o zero seletivo.
    let mut a = core::mem::MaybeUninit::<[u32; REGARRAY_LEN]>::uninit();
    let base = a.as_mut_ptr().cast::<u32>();
    // SAFETY: `base` aponta para os REGARRAY_LEN slots do array acima;
    // todos os índices escritos estão dentro dele (constantes W_* e
    // literais auditados).
    let put = |i: usize, v: u32| unsafe { base.add(i).write(v) };
    // Os 23 slots que precisam começar em 0 (o LLVM os empacota em
    // ~7 insns: STP p/ (13,14) e (45,46), STR p/ 10/20/47/98/103, STR XZR
    // p/ 118..=119 — mais os 6 dos contadores absolutos, perf3 LABS,
    // e os 6 dos contadores LNEG/LPOS_NO, perf4 LNEG,
    // que o epílogo/stub também lê antes de escrever).
    put(W_KIND, 0);
    put(W_FAULT_INFO, 0);
    put(W_COUNT, 0);
    put(W_CHAIN_WROTE_MEM, 0);
    put(W_DYN_EXIT, 0);
    put(W_SAVED_MARK, 0);
    put(W_CHAIN_X87, 0);
    put(W_XMM_SYNCED, 0);
    put(W_FPU_SYNCED, 0);
    put(W_MEMCNT, 0);
    put(W_MEMCNT + 1, 0);
    put(W_MEMCNT_ABS, 0);
    put(W_MEMCNT_ABS + 1, 0);
    put(W_MEMCNT_ABS_RNG, 0);
    put(W_MEMCNT_ABS_RNG + 1, 0);
    put(W_MEMCNT_ABS_R4, 0);
    put(W_MEMCNT_ABS_R4 + 1, 0);
    put(W_MEMCNT_LNEG_FOLD, 0);
    put(W_MEMCNT_LNEG_FOLD + 1, 0);
    put(W_MEMCNT_LNEG_FAR, 0);
    put(W_MEMCNT_LNEG_FAR + 1, 0);
    put(W_MEMCNT_ZX, 0);
    put(W_MEMCNT_ZX + 1, 0);
    put(0, regs.eax);
    put(1, regs.ecx);
    put(2, regs.edx);
    put(3, regs.ebx);
    put(4, regs.esp);
    put(5, regs.ebp);
    put(6, regs.esi);
    put(7, regs.edi);
    put(8, regs.eip);
    put(9, regs.eflags);
    // XMM/MMX: NÃO copiados aqui (sync lazy no prólogo do bloco SSE via
    // ponteiros de staging gravados pelo run_block). MXCSR segue sempre.
    put(W_MXCSR, regs.mxcsr);
    // Endereços libm das transcendentais x87: NÃO são gravados aqui
    // (Fase 4, ACHADO-017 — eram 14 stores por despacho, mesmo sem
    // x87 nenhum). Quem grava é o `fpu_sync_lazy`, uma vez por
    // despacho que de fato entra em bloco x87 (o único consumidor).
    a
}

/// Grava os endereços libm nos slots `W_LIBM_*` do array.
fn write_libm_slots(array: *mut u32) {
    for (i, addr) in libm_addrs().iter().enumerate() {
        let slot = W_LIBM_SIN + 2 * i;
        // SAFETY: slots dentro de REGARRAY_LEN; `array` é o do despacho.
        unsafe {
            array.add(slot).write(*addr as u32);
            array.add(slot + 1).write((*addr >> 32) as u32);
        }
    }
}

/// Endereços das funções libm que o interpretador usa nas transcendentais
/// x87 e no `fprem`, na ordem dos slots `W_LIBM_*`: sin, cos, tan, atan2,
/// log2, exp2, fmod.
/// `f64::sin` etc. como ponteiro de função é o wrapper do `core` sobre o
/// intrínseco — o mesmo caminho que o interpretador (`st(0).sin()`).
/// `<f64 as Rem>::rem` é o mesmo `x % y` do interpretador no `fprem`.
fn libm_addrs() -> [u64; 7] {
    [
        f64::sin as fn(f64) -> f64 as u64,
        f64::cos as fn(f64) -> f64 as u64,
        f64::tan as fn(f64) -> f64 as u64,
        f64::atan2 as fn(f64, f64) -> f64 as u64,
        f64::log2 as fn(f64) -> f64 as u64,
        f64::exp2 as fn(f64) -> f64 as u64,
        <f64 as std::ops::Rem>::rem as fn(f64, f64) -> f64 as u64,
    ]
}

/// Devolve o array para os registradores x86.
/// # Safety
/// `a` aponta para o array do despacho (`MaybeUninit`, ver
/// `regs_to_array`); só slots escritos são lidos: 0..=9 sempre, e
/// XMM/MM/MXCSR apenas com `copy_xmm` (o prólogo SSE os carregou).
unsafe fn array_to_regs(a: *const u32, regs: &mut Registers, copy_xmm: bool) {
    // SAFETY: ver contrato acima.
    let a = |i: usize| unsafe { a.add(i).read() };
    regs.eax = a(0);
    regs.ecx = a(1);
    regs.edx = a(2);
    regs.ebx = a(3);
    regs.esp = a(4);
    regs.ebp = a(5);
    regs.esi = a(6);
    regs.edi = a(7);
    regs.eip = a(8);
    regs.eflags = a(9);
    // XMM/MMX/MXCSR: só copia de volta se algum bloco da cadeia executou
    // SSE (bit 1 do slot 47) — sem SSE os slots são idênticos aos de
    // entrada e pular a cópia é inócuo. A cópia de IDA continua sempre.
    if !copy_xmm {
        return;
    }
    for i in 0..8usize {
        for j in 0..4usize {
            regs.xmm[i][j] = a(W_XMM_REGS + 4 * i + j);
        }
        regs.mm[i] = (a(W_MM_REGS + 2 * i) as u64) | ((a(W_MM_REGS + 2 * i + 1) as u64) << 32);
    }
    regs.mxcsr = a(W_MXCSR);
}

/// Copia o estado da FPU (`Interpreter.fpu`) para os slots 22..=44 do array.
///
/// Cópia em ordem FÍSICA (`regs_phys`/`tags_phys`): os slots são
/// indexados pelo físico `p` (22+2p) e o laço antigo — lógico `i` com
/// `p = (top+i) & 7` — visitava cada físico exatamente uma vez, então o
/// resultado é idêntico, sem a aritmética de índice por elemento
/// (perf3-regsync: ~97 -> ~35 insns de host por despacho; o `st(i)` /
/// `is_empty(i)` com índice dependente de `top` impedia o desenrolar
/// com offsets constantes). Um registrador vazio sempre vale 0.0 no
/// interpretador (`pop`/`free` zeram), então o round-trip preserva o
/// invariante.
/// # Safety
/// `a` aponta para o array do despacho; escreve só os slots 22..=44.
unsafe fn fpu_to_array(fpu: &emu_cpu::x87::Fpu, a: *mut u32) {
    // SAFETY: ver contrato acima.
    let put = |i: usize, v: u32| unsafe { a.add(i).write(v) };
    let regs = fpu.regs_phys();
    let tags = fpu.tags_phys();
    let mut tagbits = 0u32;
    for p in 0..8usize {
        let bits = regs[p].to_bits();
        put(W_FPU_REGS + 2 * p, bits as u32);
        put(W_FPU_REGS + 2 * p + 1, (bits >> 32) as u32);
        if tags[p] {
            tagbits |= 1 << p;
        }
    }
    put(W_FPU_TOP, fpu.top as u32);
    put(W_FPU_TAGS, tagbits);
    put(W_FPU_CONTROL, fpu.control as u32);
    put(W_FPU_STATUS, fpu.status as u32);
    put(W_FPU_DATA_PTR, fpu.data_ptr);
    put(W_FPU_IP, fpu.ip);
    put(W_FPU_OPCODE, fpu.opcode as u32);
}

/// Devolve os slots 22..=44 do array para o estado da FPU.
///
/// O `top` é restaurado primeiro; depois cada registrador físico `p` é
/// escrito via `set_st`/`free` com o índice lógico `i = (p - top) mod 8`
/// (o `free` zera o valor, como no interpretador — um registrador vazio
/// sempre vale 0.0).
/// # Safety
/// `a` aponta para o array do despacho; os slots 22..=44 foram escritos
/// pelo `fpu_to_array` (sync lazy) e/ou pelo código gerado x87 — só é
/// chamado quando o despacho tocou x87.
unsafe fn array_to_fpu(a: *const u32, fpu: &mut emu_cpu::x87::Fpu) {
    // SAFETY: ver contrato acima.
    let a = |i: usize| unsafe { a.add(i).read() };
    fpu.top = (a(W_FPU_TOP) & 7) as u8;
    for p in 0..8usize {
        let i = (p + 8 - fpu.top as usize) & 7;
        let bits = (a(W_FPU_REGS + 2 * p) as u64) | ((a(W_FPU_REGS + 2 * p + 1) as u64) << 32);
        if (a(W_FPU_TAGS) >> p) & 1 != 0 {
            fpu.free(i as u8);
        } else {
            fpu.set_st(i as u8, f64::from_bits(bits));
        }
    }
    fpu.control = a(W_FPU_CONTROL) as u16;
    fpu.status = a(W_FPU_STATUS) as u16;
    fpu.data_ptr = a(W_FPU_DATA_PTR);
    fpu.ip = a(W_FPU_IP);
    fpu.opcode = a(W_FPU_OPCODE) as u16;
}

/// Calcula as flags x86 a partir do que o bloco devolveu, usando **as mesmas
/// funções do interpretador** (garante igualdade exata).
///
/// * `a[10]` = tipo (`KIND_*` em `block.rs`; 0 = nenhum flag-setter
///   executou neste despacho).
/// * `a[11]` = operando `a`; `a[12]` = operando `b`; `a[15]` = resultado
///   cru; `a[21]` = tamanho do operando (só os kinds sem tamanho fixo
///   no nome o leem).
#[cfg(target_arch = "aarch64")]
/// # Safety
/// `a` aponta para o array do despacho; lê o slot 10 (zerado na
/// entrada) e, conforme o kind, só os metadados que o emissor desse
/// kind escreveu (auditoria em `regs_to_array`).
unsafe fn flags_to_x86(a: *const u32, old_flags: u32) -> u32 {
    // SAFETY: ver contrato acima.
    let a = |i: usize| unsafe { a.add(i).read() };
    use emu_api::cpu::EFlags;
    use emu_cpu::flags::{set_add_sub_flags, set_imul_flags, set_logic_flags, set_shift_flags};
    let kind = a(10);
    if kind == 0 {
        // Nenhum flag-setter executou (o chamador chama mesmo assim
        // quando `sets_flags` do bloco de entrada é true — ex.: fault
        // antes do setter, ou setter num elo da cadeia não alcançado):
        // as flags de entrada valem e nenhum metadado foi escrito.
        return old_flags;
    }
    // Leituras preguiçosas: cada slot só é lido no braço que o usa.
    // O array é `MaybeUninit` e nem todo emissor escreve todos os
    // slots — lógica/teste, COMIS/FCOMI, SAHF e POPF não escrevem
    // `W_OPA`/`W_OPB`; mul/imul de 1 operando não escrevem `W_RES`;
    // adc/sbb e add/sub de 8/16 bits não escrevem `W_FLAG_SIZE` —
    // ler um slot não-escrito seria UB, mesmo sem usar o valor.
    let aa = || a(11);
    let bb = || a(12);
    let r = || a(15);
    // Tamanho do operando do último flag-setter (slot 21); 0 ou outro
    // valor = 4 (o comportamento antigo).
    let size = || match a(W_FLAG_SIZE) {
        v @ (1 | 2) => v as u8,
        _ => 4,
    };
    let mut f = old_flags;
    match kind {
        KIND_ADD => {
            set_add_sub_flags(&mut f, aa(), bb(), r(), size(), false);
        }
        KIND_SUB => {
            set_add_sub_flags(&mut f, aa(), bb(), r(), size(), true);
        }
        // ALU de 8 bits: metadados sem deslocar, reconstrução com size=1.
        KIND_ADD8 => {
            set_add_sub_flags(&mut f, aa(), bb(), r(), 1, false);
        }
        KIND_SUB8 => {
            set_add_sub_flags(&mut f, aa(), bb(), r(), 1, true);
        }
        KIND_LOGIC => {
            set_logic_flags(&mut f, r(), size());
        }
        KIND_LOGIC8 => {
            set_logic_flags(&mut f, r(), 1);
        }
        KIND_INC | KIND_DEC => {
            // inc/dec preservam CF.
            let cf = f & EFlags::CF.bits();
            set_add_sub_flags(&mut f, aa(), bb(), r(), size(), kind == KIND_DEC);
            f = (f & !EFlags::CF.bits()) | cf;
        }
        KIND_INC8 | KIND_DEC8 => {
            let cf = f & EFlags::CF.bits();
            set_add_sub_flags(&mut f, aa(), bb(), r(), 1, kind == KIND_DEC8);
            f = (f & !EFlags::CF.bits()) | cf;
        }
        KIND_ADD16 => {
            set_add_sub_flags(&mut f, aa(), bb(), r(), 2, false);
        }
        KIND_SUB16 => {
            set_add_sub_flags(&mut f, aa(), bb(), r(), 2, true);
        }
        KIND_LOGIC16 => {
            set_logic_flags(&mut f, r(), 2);
        }
        KIND_INC16 | KIND_DEC16 => {
            let cf = f & EFlags::CF.bits();
            set_add_sub_flags(&mut f, aa(), bb(), r(), 2, kind == KIND_DEC16);
            f = (f & !EFlags::CF.bits()) | cf;
        }
        KIND_ADC | KIND_SBB | KIND_ADC8 | KIND_SBB8 | KIND_ADC16 | KIND_SBB16 => {
            // `adc`/`sbb`: operandos crus + carry de entrada (slot `W_CF_IN`). O
            // `set_add_sub_flags` mascara o B antes do CF — com B+carry
            // podendo estourar a largura (0xFF+1), o CF/OF seriam errados;
            // refazemos a conta em u64 com o B efetivo completo.
            let size = if kind == KIND_ADC || kind == KIND_SBB {
                4u32
            } else if kind == KIND_ADC8 || kind == KIND_SBB8 {
                1u32
            } else {
                2u32
            };
            let is_adc = kind == KIND_ADC || kind == KIND_ADC8 || kind == KIND_ADC16;
            let mask: u64 = match size {
                1 => 0xFF,
                2 => 0xFFFF,
                _ => 0xFFFF_FFFF,
            };
            let sign: u64 = 1u64 << (size * 8 - 1);
            let a_m = aa() as u64 & mask;
            let b_full = (bb() as u64 & mask) + (a(W_CF_IN) as u64 & 1);
            let r_m = r() as u64 & mask;
            let cf = if is_adc {
                a_m + b_full > mask
            } else {
                a_m < b_full
            };
            let of = if is_adc {
                ((a_m ^ r_m) & (b_full ^ r_m) & sign) != 0
            } else {
                ((a_m ^ b_full) & (a_m ^ r_m) & sign) != 0
            };
            let af = ((a_m ^ b_full ^ r_m) & 0x10) != 0;
            let zf = r_m == 0;
            let sf = (r_m & sign) != 0;
            let pf = ((r_m as u32) & 0xFF).count_ones().is_multiple_of(2);
            const CLEAR: u32 = EFlags::CF.bits()
                | EFlags::PF.bits()
                | EFlags::AF.bits()
                | EFlags::ZF.bits()
                | EFlags::SF.bits()
                | EFlags::OF.bits();
            let mut bits = 0u32;
            if cf {
                bits |= EFlags::CF.bits();
            }
            if pf {
                bits |= EFlags::PF.bits();
            }
            if af {
                bits |= EFlags::AF.bits();
            }
            if zf {
                bits |= EFlags::ZF.bits();
            }
            if sf {
                bits |= EFlags::SF.bits();
            }
            if of {
                bits |= EFlags::OF.bits();
            }
            f = (f & !CLEAR) | bits;
        }
        KIND_SHIFT_SHL | KIND_SHIFT_SHR | KIND_SHIFT_SAR => {
            // shift: `aa` = valor original, `bb` = contagem, `r` = resultado.
            let dir = (kind - KIND_SHIFT_SHL) as u8; // 0=shl, 1=shr, 2=sar
            set_shift_flags(&mut f, aa(), bb(), r(), size(), dir);
        }
        KIND_IMUL => {
            // imul: `aa`/`bb` = operandos; só CF/OF mudam. 2/3 operandos
            // sao sempre size4; o de 1 operando usa W_FLAG_SIZE (1/2):
            // overflow = produto nao cabe em i8/i16/i32 com sinal.
            let size = size();
            let ovf = match size {
                1 => {
                    let p = (aa() as u8 as i8 as i64) * (bb() as u8 as i8 as i64);
                    p != p as i8 as i64
                }
                2 => {
                    let p = (aa() as u16 as i16 as i64) * (bb() as u16 as i16 as i64);
                    p != p as i16 as i64
                }
                _ => {
                    set_imul_flags(&mut f, aa(), bb());
                    false
                }
            };
            if size != 4 {
                if ovf {
                    f |= EFlags::CF.bits() | EFlags::OF.bits();
                } else {
                    f &= !(EFlags::CF.bits() | EFlags::OF.bits());
                }
            }
        }
        KIND_MUL => {
            // mul 1-operando: CF=OF=(produto nao cabe na largura).
            let mask: u64 = match size() {
                1 => 0xFF,
                2 => 0xFFFF,
                _ => 0xFFFF_FFFF,
            };
            let ovf = (aa() as u64 & mask) * (bb() as u64 & mask) > mask;
            if ovf {
                f |= EFlags::CF.bits() | EFlags::OF.bits();
            } else {
                f &= !(EFlags::CF.bits() | EFlags::OF.bits());
            }
        }
        KIND_COMIS => {
            // comis: `W_RES` guarda os bits CF=1, PF=4, ZF=64 já
            // computados pelo código gerado (via `FCMP` + `CSEL`s);
            // OF/SF/AF são sempre 0. O interpretador (`exec_sse`,
            // `Comis`) limpa os mesmos 6 bits e seta os mesmos 3.
            const COMIS_CLEAR: u32 = EFlags::CF.bits()
                | EFlags::PF.bits()
                | EFlags::AF.bits()
                | EFlags::ZF.bits()
                | EFlags::SF.bits()
                | EFlags::OF.bits();
            f = (f & !COMIS_CLEAR) | (r() & 0x45);
        }
        KIND_FCOMI => {
            // fcomi/fucomi: `W_RES` guarda CF=1, ZF=64 já computados pelo
            // código gerado (via `FCMP` + `CSEL`s); PF e OF são sempre 0.
            // Diferente do COMIS, SF e AF são PRESERVADOS: o interpretador
            // (`CompareInt`) só escreve CF/OF/ZF/PF. O NaN já vem mapeado
            // para `Less` no `W_RES` (CF=1, ZF=0) — não é o unordered do
            // hardware (CF=ZF=PF=1).
            const FCOMI_CLEAR: u32 = EFlags::CF.bits()
                | EFlags::PF.bits()
                | EFlags::ZF.bits()
                | EFlags::OF.bits();
            f = (f & !FCOMI_CLEAR) | (r() & 0x41);
        }
        KIND_SAHF => {
            // sahf: `W_RES` guarda o byte baixo novo (AH & 0xD5) já
            // computado pelo código gerado; só os bits 0..7 mudam —
            // OF (bit 11) e os demais bits altos são preservados (o
            // interpretador faz `eflags = (eflags & !0xFF) | (ah & 0xD5)`).
            // Sem este braço, o `flags_to_x86` caía no default (`_ => {}`)
            // e mantinha as flags do flag-setter anterior (ex.: o `cmpw`
            // do `sin` do CRT, PF=1) por cima do slot 9 do `sahf`.
            f = (f & !0xFF) | (r() & 0xD5);
        }
        KIND_POPF => {
            // popf: `W_RES` guarda o EFLAGS desempilhado. 32 bits:
            // o valor inteiro substitui as flags (o interpretador faz
            // `eflags = pop32()`). 16 bits (`W_FLAG_SIZE` == 2): só os
            // 16 bits baixos mudam (`eflags = (eflags & 0xFFFF0000) | v`).
            if size() == 2 {
                f = (f & 0xFFFF_0000) | (r() & 0xFFFF);
            } else {
                f = r();
            }
        }
        KIND_BT => {
            // bt*: só CF muda (W_RES = 0/1).
            f = (f & !EFlags::CF.bits()) | (r() & 1);
        }
        KIND_BSF => {
            // bsf/bsr: só ZF muda (W_RES = 64 ou 0).
            f = (f & !EFlags::ZF.bits()) | (r() & EFlags::ZF.bits());
        }
        KIND_ROL | KIND_ROR | KIND_ROL_CL | KIND_ROR_CL => {
            // rol/ror: lógica do resultado + CF (OF=0 via lógica).
            // Os kinds _CL só são gravados quando n != 0 (n=0 preserva
            // a meta anterior), então a reconstrução é a mesma.
            set_logic_flags(&mut f, r(), 4);
            let cf = if kind == KIND_ROL || kind == KIND_ROL_CL {
                r() & 1
            } else {
                r() >> 31
            };
            f = (f & !EFlags::CF.bits()) | cf;
        }
        _ => {}
    }
    f
}
