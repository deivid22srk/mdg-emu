//! Um bloco básico x86 decodificado e traduzido para AArch64.
//!
//! O tradutor cobre um subconjunto das instruções que o interpretador entende.
//! O bloco **sempre** termina com `ret` para o host, gravando antes o `eip`
//! x86 da próxima instrução no array de registradores (índice 8). Assim o
//! `Machine` retoma exatamente onde o bloco nativo parou — em particular
//! quando encontra uma instrução que o JIT ainda não suporta.
//!
//! Convenção do código gerado (AArch64 `extern "C"`):
//!   * `X0` = ponteiro para o array de registradores x86 (`u32`):
//!     `eax[0] ecx[1] edx[2] ebx[3] esp[4] ebp[5] esi[6] edi[7] eip[8]
//!      eflags[9]` — slots `10..=15` são área de trabalho.
//!   * `X1` = base da memória do guest (endereço do byte `0x0000_0000`).
//!   * `X2` = base do segmento FS (TEB).
//!   * `X3..X7` = rascunho do tradutor.

use emu_api::cpu::Registers;
use emu_cpu::decode::{decode, Insn, MemOperand, Operand, ShiftCount};
use emu_cpu::flags::Cond;
use emu_cpu::sse::Sse;
use emu_cpu::x87::{BinOp, X87MemKind, X87};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::aarch64::*;

/// Tipo da última operação que deixou as flags **diretamente** em `NZCV`.
///
/// O JIT não recalcula EFLAGS no código gerado: as instruções que mexem em
/// flags emitem `ADDS`/`SUBS`/`ANDS`, que deixam `N=SF`, `Z=ZF`, `V=OF` e o
/// carry do ARM. Um `jcc` só pode ser decidido nativamente se as flags que ele
/// consome estiverem vivas em `NZCV` — por isso guardamos de que *tipo* foi a
/// última operação (o mapeamento de `CF` difere entre soma e subtração).
#[derive(Clone, Copy, PartialEq, Eq)]
enum FlagOp {
    /// `ADD`: carry do ARM == `CF` do x86.
    Add,
    /// `SUB`/`CMP`: carry do ARM == `!CF` do x86 (ARM usa "no borrow").
    Sub,
    /// `AND`/`TEST`: `CF=OF=0`; só `N`/`Z` importam.
    Logic,
    /// `INC`/`DEC`: o `ADDS`/`SUBS` do host deixa `N`/`Z`/`V` como os do x86,
    /// mas o `C` do host é o carry da soma/subtração — o x86 **preserva** o
    /// CF. Só decidem condições que não dependem de CF.
    IncDec,
}

/// Resultado da tradução de um bloco.
pub struct Block {
    /// Código AArch64 (palavras de 32 bits).
    pub code: Vec<u32>,
    /// Número de bytes x86 cobertos pelo bloco.
    pub x86_len: u32,
    /// Número de instruções x86 cobertas pelo bloco (contabilidade do orçamento).
    pub insn_count: u32,
    /// `true` se alguma instrução escreve na memória do guest.
    ///
    /// O verificador diferencial (`EMU_JIT_VERIFY`) reexecuta o interpretador
    /// sobre a **mesma** memória; um bloco que escreve deixaria a comparação
    /// assimétrica, então esses blocos são pulados na verificação.
    pub writes_mem: bool,
    /// `true` se alguma instrução lê **ou** escreve memória do guest.
    ///
    /// Blocos assim também são pulados na verificação diferencial: a memória já
    /// pode ter sido modificada por um bloco anterior que escreveu, então
    /// reexecutar o interpretador daria um estado diferente por construção. A
    /// correção desses acessos é coberta pelos testes com arenas separadas.
    pub touches_mem: bool,
    /// `true` se o bloco produziu flags que o host precisa converter para x86.
    pub sets_flags: bool,
    /// Kind (`W_KIND`) da ÚLTIMA instrução do bloco que mexeu em flags
    /// (0 = nenhuma). Informação de diagnóstico; o resolvedor usa o
    /// PRIMEIRO flag-setter (ver `first_flag_kind`).
    pub last_flag_kind: u32,
    /// Kind (`W_KIND`) da PRIMEIRA instrução do bloco que mexeu em flags
    /// (0 = nenhuma). Usado pelo encadeamento: um bloco cujo primeiro
    /// flag-setter preserva flags (`imul`/`inc`/`dec`) nunca é alvo de
    /// cadeia. Como os guardas do tradutor terminam o bloco antes de um
    /// `imul`/`inc`/`dec` quando já houve flags no bloco, um
    /// `imul`/`inc`/`dec` num bloco é SEMPRE o seu primeiro flag-setter —
    /// então recusar pelo primeiro fecha o buraco tanto no caminho normal
    /// (o `flags_to_x86` no fim da cadeia reconstruiria as flags
    /// preservadas a partir das flags de entrada da cadeia, obsoletas)
    /// quanto no caminho de fault (um fault entre o `imul` e um flag-setter
    /// posterior usaria as mesmas flags obsoletas). Ver
    /// `jit-speed3-findings.md` §3.
    pub first_flag_kind: u32,
    /// `true` se alguma instrução traduzida é x87. O `Jit` só executa um
    /// bloco assim com o estado da FPU (via `try_run_fpu`).
    pub has_x87: bool,
    /// `true` se alguma instrução traduzida é SSE/MMX (o prólogo faz o
    /// sync lazy de XMM/MM uma vez por despacho).
    pub has_sse: bool,
    /// `true` se algum `jcc` do bloco foi decidido pelos bits do slot de
    /// EFLAGS de ENTRADA (slot 9 do array). Esse slot só é válido na entrada
    /// pelo despachante: numa cadeia, o bloco anterior mexeu em NZCV sem
    /// atualizar o slot. O `chain_resolve` recusa encadear PARA um bloco
    /// assim (como faz com `imul`/`inc`/`dec` como primeiro flag-setter).
    pub entry_eflags: bool,
    /// Offset (em bytes desde o início do bloco) da entrada pela CADEIA:
    /// pula o prólogo que recarrega os GPRs alocados do array (só existe
    /// quando o regalloc está ligado p/ este bloco; senão 0).
    pub chain_offset: u32,
    /// Bloco traduzido com regalloc de GPRs (prólogo carrega EAX–EBX).
    pub regalloc: bool,
    /// Mix estático de acessos explícitos à memória deste bloco
    /// (`load_op`/`store_op` — ver `Asm::mem_mix` em `aarch64.rs`).
    pub mem_mix: [u64; 40],
    /// Endereços guest de cada load absoluto deste bloco (ver
    /// `Asm::labs_addrs` em `aarch64.rs`).
    pub labs_addrs: Vec<u32>,
    /// `(posição do `bl`, posição do `ret`)` de cada ponto de encadeamento
    /// (epílogo + stubs de `jcc`), em palavras. O `bl` é um placeholder
    /// (offset 0) que `compile` (em `jit.rs`) preenche com o endereço do
    /// resolvedor (`chain_resolve`), ou com um `b` para o `ret` se o
    /// resolvedor estiver fora do alcance do `bl` (±128 MiB).
    /// Elos de encadeamento: (pos do `b` antecipado, pos do SETUP, pos do
    /// `bl` do SETUP, pos do `ret`) — ver `emit_chain`.
    pub chain_links: Vec<(usize, usize, usize, usize)>,
    /// Sítios de fault `(posição em palavras, packed)` — mapa
    /// host-PC→(delta,count) p/ o precise resume (ver `Asm::fault_sites`).
    pub fault_sites: Vec<(usize, u32)>,
}

/// Erro da tradução.
#[derive(Debug)]
pub enum BlockError {
    /// Nenhuma instrução pôde ser traduzida (use o interpretador).
    Empty,
}

// Slots de trabalho no array de registradores.
const W_OPA: u32 = 11;
const W_OPB: u32 = 12;
const W_KIND: u32 = 10;
const W_RES: u32 = 15;

/// Slot 21 (`W_FLAG_SIZE`): tamanho do operando (1/2/4) do último
/// flag-setter do despacho — lido (preguiçosamente, só nos braços que
/// o usam) por `flags_to_x86` (`jit.rs`) para passar o tamanho às
/// funções de flags. NÃO é zerado em `regs_to_array`: emissor cujo
/// kind lê o slot deve escrevê-lo junto com o `W_KIND` (ver
/// `store_flag_size`), antes do `store_op`; adc/sbb e add/sub de 8/16
/// bits não o escrevem (o tamanho vem do kind) e os braços deles não
/// o leem. Na leitura, 0 ou outro valor = 4 (defesa).
const W_FLAG_SIZE: u32 = 21;

/// Grava o tamanho do operando no slot 21 (`W_FLAG_SIZE`), logo após o
/// `W_KIND`. Custo: 2 instruções de host (`movz` + `str`).
fn store_flag_size(asm: &mut Asm, size: u32) {
    asm.mov_imm_w(X10, size);
    asm.str_w(X10, X0, W_FLAG_SIZE * 4);
}

/// Slot de recuperação: informação de fault empacotada, gravada antes de
/// cada acesso à memória do guest.
///
/// A memória do guest é acessada **diretamente** pelo código gerado para os
/// operandos de 32 bits. Se o endereço cair fora do espaço mapeado, o host
/// levaria SIGSEGV — o tratamento de sinal (em `jit.rs`) retoma no
/// interpretador **na instrução exata** (precise resume): `run_block` lê
/// este slot, sincroniza os registradores parciais e devolve `bailout`.
///
/// O valor é `(delta << 6) | count`, onde `delta` = offset em bytes da
/// instrução que vai acessar, a partir do início do bloco (0..1023, 10
/// bits), e `count` = instruções já completadas antes dela (0..63, 6
/// bits). Cabe num único `movz` (16 bits), então o guarda custa 2
/// instruções de host (`movz` + `str`) em vez de 5 — ver
/// `emit_fault_guard` e `jit-speed2-findings.md`. No fault, `run_block`
/// desempacota e retoma em `eip_de_entrada + delta` com o prefixo `count`.
/// O `eip` de entrada está no slot 8 (`regs.eip` após `array_to_regs`):
/// as únicas escritas nele são do epílogo e de alvos dinâmicos
/// (`call [mem]`/`jmp [mem]`/`ret`), sempre APÓS o acesso que poderia
/// faltar — logo, no instante do fault, o slot 8 ainda guarda a entrada.
///
/// Invariante (ver o documento de design em
/// `out/validate-render/jit-speed-findings.md` §2): no instante do acesso,
/// o array contém exatamente o estado arquitetural do interpretador logo
/// antes da instrução que falta — os registradores das instruções anteriores
/// já foram gravados nele, e a instrução que falta ainda não teve efeito
/// (exceto `push`/`call`, cujo `esp` só é atualizado DEPOIS do store, para
/// a instrução ser reexecutável).
const W_FAULT_INFO: u32 = 13;

/// Slot da contagem de instruções **executadas** pelo bloco.
///
/// O `run_block` (em `jit.rs`) lê este slot como `covered` para o orçamento:
/// no epílogo ele recebe o total traduzido; num stub de `jcc` tomado, só as
/// instruções até o salto — as do caminho reto após ele não executaram, então
/// contá-las inflaria o orçamento (e o `guard` do verificador diferencial).
/// **Num fault**, a contagem do prefixo vem do valor empacotado no slot 13
/// (`W_FAULT_INFO`), não daqui — o guarda de fault não escreve mais neste
/// slot (ver `emit_fault_guard`).
/// O slot 14 estava livre na área de trabalho (10..=15).
///
/// **Encadeamento:** o epílogo SOMA a contagem do bloco ao valor que já
/// está no slot (em vez de sobrescrever), então ao fim de uma cadeia o slot
/// guarda o total de instruções executadas por TODOS os blocos da cadeia —
/// é o `covered` que o `run_block` devolve. No caminho sem cadeia o slot
/// começa em 0 (`regs_to_array`), então somar é igual a escrever.
const W_COUNT: u32 = 14;
/// Registrador host do contador de instruções da cadeia (W23): zerado no
/// prólogo do despacho, somado a cada epílogo/stub e descarregado no slot
/// `W_COUNT` a cada bloco (p/ o caminho de fault). Salvo/restaurado junto
/// com X19–X22 (frame de 48B no prólogo/RET). O teste de limite da cadeia
/// compara direto nele (sem o `ldr` do slot a cada salto).
const X_COUNT: u32 = 23;
/// Slots 118..=119 (`W_MEMCNT`, u64, byte offset 472): contador
/// dinâmico de acessos explícitos à memória do guest, p/ o diagnóstico
/// `EMU_MEMCNT` (perf3). O epílogo de cada bloco (e cada stub de `jcc`
/// tomado) SOMA o mix estático do bloco/prefixo empacotado em 4 pistas de
/// 16 bits (L4/L12/S4/S12 — ver `pack_mem_mix`); o `run_block` (`jit.rs`)
/// lê e acumula por despacho. Os slots vivem DEPOIS do fim do array
/// original (`REGARRAY_LEN` 118 -> 120): os slots 42/43 pareciam livres
/// mas são `W_FPU_DATA_PTR`/`W_FPU_IP` (o `fpu_to_array` os sobrescreve
/// a cada bloco x87 — e o contador os corromperia de volta). O limite da
/// cadeia (1024 insn) garante que nenhuma pista estoura 16 bits num
/// despacho. Custo zero sem a env (`MEMCNT_ENABLED` desligado: nada é
/// emitido). Escopo = o mesmo do `[memmix]` (operandos `Mem` de
/// `load_op`/`store_op`); acessos de x87, SSE e string-ops NÃO entram.
/// Em fault no meio do bloco, os acessos do bloco que faltou não são
/// contados (o caminho de fault não lê o slot). Liga/desliga em tempo de
/// tradução; blocos já traduzidos guardam a escolha do momento em que
/// foram traduzidos (o cache é por processo, então um run com a env
/// ligada conta tudo e um sem ela não emite nada).
pub static MEMCNT_ENABLED: AtomicBool = AtomicBool::new(false);

/// Liga/desliga a contagem dinâmica de acessos à memória (`EMU_MEMCNT`).
pub fn set_memcnt(on: bool) {
    MEMCNT_ENABLED.store(on, Ordering::Relaxed);
}

/// Endereço do contador de execuções do bloco sendo traduzido
/// (diagnóstico `EMU_BLOCKHIST`, perf4 icache): 0 = desligado.
/// O `Jit::try_run_inner` escreve aqui o endereço do contador do bloco
/// antes de cada `translate` e zera depois; o tradutor lê no momento da
/// emissão (mesmo padrão do `MEMCNT_ENABLED`: a escolha vale p/ os
/// blocos traduzidos enquanto o valor está setado). O contador é um
/// `u64` num array de caixas fixas do `Jit` (o endereço nunca se move —
/// ver `blockhist_alloc` em `jit.rs`), então o código gerado pode
/// guardá-lo como imediato sem risco de stale.
pub static BLOCKHIST_CTR: AtomicU64 = AtomicU64::new(0);

/// Seta o endereço do contador do bloco sendo traduzido (0 = desliga).
pub fn set_blockhist_ctr(addr: u64) {
    BLOCKHIST_CTR.store(addr, Ordering::Relaxed);
}

/// Incrementa o contador de execuções do bloco (`BLOCKHIST_CTR`).
/// Só emite com o contador setado. X10/X11 são rascunho morto no ponto
/// de entrada comum (o sync lazy de XMM logo abaixo usa os mesmos) e
/// nenhuma das (até 7) instruções toca NZCV (`add` sem `S`, `movz`/
/// `movk`, `ldr`/`str` não mexem em flags) — seguro tanto na entrada
/// pelo despachante quanto pela cadeia.
fn emit_blockhist_inc(asm: &mut Asm) {
    let ctr = BLOCKHIST_CTR.load(Ordering::Relaxed);
    if ctr == 0 {
        return;
    }
    asm.mov_imm_x64(X10, ctr);
    asm.ldr_x(X11, X10, 0);
    asm.add_imm_x(X11, X11, 1);
    asm.str_x(X11, X10, 0);
}

/// Slot 118 (`W_MEMCNT`, u64 nos slots 118..=119 — ver `MEMCNT_ENABLED`).
const W_MEMCNT: u32 = 118;

/// Empacota o mix estático de acessos de um bloco/prefixo em 4 pistas de
/// 16 bits: L4 | L12<<16 | S4<<32 | S12<<48 (tamanhos 4 / 1-2 bytes;
/// L/S = load/store). Saturado em 0xFFFF por pista (um bloco não chega
/// nem perto: o limite da cadeia é 1024 insn por despacho).
fn pack_mem_mix(mix: &[u64; 40]) -> u64 {
    let sat = |v: u64| v.min(0xFFFF);
    let l4 = sat(mix[MIX_L4_OK] + mix[MIX_L4_NO]);
    let l12 = sat(mix[MIX_L12_OK] + mix[MIX_L12_NO]);
    let s4 = sat(mix[MIX_S4_OK] + mix[MIX_S4_NO]);
    let s12 = sat(mix[MIX_S12_OK] + mix[MIX_S12_NO]);
    l4 | (l12 << 16) | (s4 << 32) | (s12 << 48)
}

/// Empacota os totais absolutos de um bloco/prefixo em 4 pistas de
/// 16 bits: LABS4 | LABS12<<16 | SABS4<<32 | SABS12<<48 (diagnóstico
/// perf3 LABS — o volume dinâmico de acessos absolutos por tamanho;
/// despejado como `[memcnt2]`).
fn pack_mem_mix_abs(mix: &[u64; 40]) -> u64 {
    let sat = |v: u64| v.min(0xFFFF);
    let labs4 = sat(mix[MIX_ABS4_NEG]
        + mix[MIX_ABS4_R1]
        + mix[MIX_ABS4_R2]
        + mix[MIX_ABS4_R3]
        + mix[MIX_ABS4_R4]);
    let labs12 = sat(mix[MIX_ABS12_NEG]
        + mix[MIX_ABS12_R1]
        + mix[MIX_ABS12_R2]
        + mix[MIX_ABS12_R3]
        + mix[MIX_ABS12_R4]);
    let sabs4 = sat(mix[MIX_SABS4]);
    let sabs12 = sat(mix[MIX_SABS12]);
    labs4 | (labs12 << 16) | (sabs4 << 32) | (sabs12 << 48)
}

/// Empacota a distribuição dinâmica dos loads absolutos por faixa de
/// `disp` em 5 pistas de 16 bits: NEG | R1<<16 | R2<<32 | R3<<48 (R4
/// vai na palavra seguinte — ver `pack_mem_mix_abs_r4`). Faixas iguais
/// às dos baldes estáticos (`MIX_ABS*_R*`): é o que decide qual forma
/// do fix cobre qual fração do volume executado (não só dos sítios).
/// Despejado como `[memcnt3]`.
fn pack_mem_mix_abs_rng(mix: &[u64; 40]) -> u64 {
    let sat = |v: u64| v.min(0xFFFF);
    let neg = sat(mix[MIX_ABS4_NEG] + mix[MIX_ABS12_NEG]);
    let r1 = sat(mix[MIX_ABS4_R1] + mix[MIX_ABS12_R1]);
    let r2 = sat(mix[MIX_ABS4_R2] + mix[MIX_ABS12_R2]);
    let r3 = sat(mix[MIX_ABS4_R3] + mix[MIX_ABS12_R3]);
    neg | (r1 << 16) | (r2 << 32) | (r3 << 48)
}

/// Quinta faixa (R4, `disp` > 0xFFFFFF) dos loads absolutos, numa pista
/// só (o resto da palavra fica 0 — reserva p/ faixas futuras).
fn pack_mem_mix_abs_r4(mix: &[u64; 40]) -> u64 {
    (mix[MIX_ABS4_R4] + mix[MIX_ABS12_R4]).min(0xFFFF)
}

/// Empacota o volume LNEG/LPOS_NO DOBRÁVEL de um bloco/prefixo em 4
/// pistas de 16 bits: LNEG_FOLD_L | LPOS_FOLD_L<<16 | LNEG_FOLD_S<<32 |
/// LPOS_FOLD_S<<48 (loads/stores de `load_op`/`store_op` dentro do
/// alcance do fold `ADD`/`SUB` imediato — diagnóstico perf4 LNEG).
/// Despejado como `[memcnt4]`.
fn pack_mem_mix_lneg_fold(mix: &[u64; 40]) -> u64 {
    let sat = |v: u64| v.min(0xFFFF);
    sat(mix[MIX_LNEG_FOLD])
        | (sat(mix[MIX_LPOS_FOLD]) << 16)
        | (sat(mix[MIX_SLNEG_FOLD]) << 32)
        | (sat(mix[MIX_SLPOS_FOLD]) << 48)
}

/// Empacota o volume LNEG/LPOS_NO FORA do alcance do fold em 4 pistas
/// de 16 bits: LNEG_FAR_L | LPOS_FAR_L<<16 | LNEG_FAR_S<<32 |
/// LPOS_FAR_S<<48 (o fold de 2 insns não alcança; fica no EA completo).
/// Despejado como `[memcnt5]`.
fn pack_mem_mix_lneg_far(mix: &[u64; 40]) -> u64 {
    let sat = |v: u64| v.min(0xFFFF);
    sat(mix[MIX_LNEG_FAR])
        | (sat(mix[MIX_LPOS_FAR]) << 16)
        | (sat(mix[MIX_SLNEG_FAR]) << 32)
        | (sat(mix[MIX_SLPOS_FAR]) << 48)
}

/// Empacota o volume movzx/movsx LNEG/LPOS_NO em 4 pistas de 16 bits:
/// ZX_LNEG_FOLD | ZX_LPOS_FOLD<<16 | ZX_LNEG_FAR<<32 | ZX_LPOS_FAR<<48.
/// Despejado como `[memcnt6]`.
fn pack_mem_mix_zx(mix: &[u64; 40]) -> u64 {
    let sat = |v: u64| v.min(0xFFFF);
    sat(mix[MIX_ZX_LNEG_FOLD])
        | (sat(mix[MIX_ZX_LPOS_FOLD]) << 16)
        | (sat(mix[MIX_ZX_LNEG_FAR]) << 32)
        | (sat(mix[MIX_ZX_LPOS_FAR]) << 48)
}

/// As 7 palavras empacotadas de uma vez (p/ os stubs de `jcc`: o
/// snapshot do prefixo até o salto vale p/ todas).
fn pack_memcnt_all(mix: &[u64; 40]) -> (u64, u64, u64, u64, u64, u64, u64) {
    (
        pack_mem_mix(mix),
        pack_mem_mix_abs(mix),
        pack_mem_mix_abs_rng(mix),
        pack_mem_mix_abs_r4(mix),
        pack_mem_mix_lneg_fold(mix),
        pack_mem_mix_lneg_far(mix),
        pack_mem_mix_zx(mix),
    )
}

/// Soma `packed` ao contador do slot 118 (`W_MEMCNT`). Só emite com
/// `MEMCNT_ENABLED` e `packed != 0`. X10/X11 são rascunho morto no
/// epílogo/stub (só X0/X1/X2/X23 vivem no ponto de encadeamento).
fn emit_memcnt_add(asm: &mut Asm, packed: u64) {
    emit_memcnt_add_at(asm, packed, W_MEMCNT);
}

/// Soma `packed` ao contador de 64 bits do slot `slot` (dois slots
/// `u32` consecutivos). Mesmas condições que `emit_memcnt_add`.
/// Slots: 118 = mix geral, 120 = totais absolutos (`W_MEMCNT_ABS`),
/// 122 = faixas R0..R3 (`W_MEMCNT_ABS_RNG`), 124 = faixa R4
/// (`W_MEMCNT_ABS_R4`), 126 = LNEG/LPOS_NO dobrável
/// (`W_MEMCNT_LNEG_FOLD`), 128 = LNEG/LPOS_NO fora do alcance
/// (`W_MEMCNT_LNEG_FAR`), 130 = movzx/movsx LNEG/LPOS_NO
/// (`W_MEMCNT_ZX`).
fn emit_memcnt_add_at(asm: &mut Asm, packed: u64, slot: u32) {
    if packed == 0 || !MEMCNT_ENABLED.load(Ordering::Relaxed) {
        return;
    }
    asm.ldr_x(X10, X0, slot * 4);
    asm.mov_imm_x64(X11, packed);
    asm.add_reg_x64(X10, X10, X11);
    asm.str_x(X10, X0, slot * 4);
}

/// Slots dos contadores dinâmicos absolutos (`EMU_MEMCNT`, perf3 LABS):
/// 120..=121 = `[memcnt2]` (totais LABS/SABS por tamanho),
/// 122..=123 = `[memcnt3]` (faixas NEG/R1/R2/R3), 124..=125 = faixa R4.
/// Fora do layout original (ver `W_MEMCNT`); `REGARRAY_LEN` sobe p/ 126
/// (ver `jit.rs`). Custo zero sem a env (nada é emitido).
const W_MEMCNT_ABS: u32 = 120;
const W_MEMCNT_ABS_RNG: u32 = 122;
const W_MEMCNT_ABS_R4: u32 = 124;

/// Slots dos contadores dinâmicos LNEG/LPOS_NO (`EMU_MEMCNT`, perf4
/// LNEG): 126..=127 = `[memcnt4]` (FOLD loads/stores),
/// 128..=129 = `[memcnt5]` (FAR loads/stores), 130..=131 = `[memcnt6]`
/// (movzx/movsx FOLD/FAR). Fora do layout original (ver `W_MEMCNT`);
/// `REGARRAY_LEN` sobe p/ 132 (ver `jit.rs`). Custo zero sem a env
/// (nada é emitido).
const W_MEMCNT_LNEG_FOLD: u32 = 126;
const W_MEMCNT_LNEG_FAR: u32 = 128;
const W_MEMCNT_ZX: u32 = 130;

/// Slot 20 (`W_CHAIN_WROTE_MEM`): flag pegajoso (1) gravado no epílogo /
/// stub de `jcc` de cada bloco da cadeia que escreve na memória do guest.
/// O `run_block` zera o slot a cada despacho (zero seletivo em
/// `regs_to_array`), então depois da cadeia o
/// slot diz se QUALQUER bloco escreveu — é o que o verificador usa como
/// `skip_cmp`. Não dá para confiar só no `chain_resolve`: um elo já
/// remendado para `b` salta direto sem passar pelo resolvedor.
const W_CHAIN_WROTE_MEM: u32 = 20;
/// Slot 97 (`W_CF_IN`): carry de entrada (0/1) de um `adc`/`sbb`.
/// Remapeado de 21 no merge com o canal `W_FLAG_SIZE` do origin
/// (que ocupa o slot 21); o REGARRAY_LEN subiu p/ 98.
/// (16/17 = LR salvo, 18/19 = resolvedor, 20 = chain-wrote, 22+ = FPU).
const W_CF_IN: u32 = 97;
/// Slot 45 (`W_DYN_EXIT`): marca saída dinâmica (`ret`/`jmp [mem]`/`call
/// [mem]`) no epílogo — o `chain_resolve` devolve o alvo DESTE despacho sem
/// remendar o `bl` para `b` (o mesmo local pode ir para alvos diferentes).
/// Livre (44 = fim da FPU, 48+ = XMM).
const W_DYN_EXIT: u32 = 45;
/// Slot 46 (`W_SAVED_MARK`): ≠0 (0x100) = X19–X22 do chamador já salvos na pilha
/// neste despacho (prólogo da entrada pelo despachante; zerado a cada
/// despacho pelo `regs_to_array`).
const W_SAVED_MARK: u32 = 46;
/// Slot 47 (`W_CHAIN_X87`): flag pegajoso (1) gravado pelo primeiro insn x87
/// do bloco (e epílogo/stub se o bloco tem x87). O `run_block` usa-o p/
/// saber se ALGUM bloco da cadeia tocou a FPU (inclusive elos remendados,
/// que não passam pelo resolvedor) e copiar os slots 22..=44 de volta.
/// Deve bater com `jit.rs`.
const W_CHAIN_X87: u32 = 47;

/// Slots da FPU x87 no array (devem bater com `jit.rs`):
/// 22..=37 = os 8 registradores físicos (`f64` em 2 slots little-endian:
/// baixo em `22+2p`, alto em `23+2p`); 38 = `top`; 39 = máscara de tags
/// (bit `p` = 1 se o físico `p` está vazio); 40 = control word; 41 =
/// status word.
const W_FPU_REGS: u32 = 22;
const W_FPU_TOP: u32 = 38;
const W_FPU_TAGS: u32 = 39;
const W_FPU_CONTROL: u32 = 40;
const W_FPU_STATUS: u32 = 41;

/// Bits C0/C2/C3 do status word x87 (ver `emu-cpu/src/x87.rs`).
const FPU_C0: u32 = 1 << 8;
const FPU_C1: u32 = 1 << 9;
const FPU_C2: u32 = 1 << 10;
const FPU_C3: u32 = 1 << 14;

/// Slots 104..=117: endereços libm das transcendentais x87 (devem bater
/// com `jit.rs`): sin=104, cos=106, tan=108, atan2=110, log2=112, exp2=114,
/// fmod=116 (cada um um `u64` em 2 slots little-endian; base par —
/// `ldr_x` exige offset múltiplo de 8).
const W_LIBM_SIN: u32 = 104;
const W_LIBM_COS: u32 = 106;
const W_LIBM_TAN: u32 = 108;
const W_LIBM_ATAN2: u32 = 110;
const W_LIBM_LOG2: u32 = 112;
const W_LIBM_EXP2: u32 = 114;
const W_LIBM_FMOD: u32 = 116;

/// Slots do SSE no array (devem bater com `jit.rs`):
/// 48..=79 = os 8 registradores XMM (`xmm[i]` em 4 slots little-endian:
/// byte `192 + 16*i`); 80..=95 = os 8 registradores MMX (`mm[i]` em 2
/// slots little-endian: byte `320 + 8*i`); 96 = `MXCSR` (byte 384).
/// Slots 45..=47 ficam livres.
const W_XMM_REGS: usize = 48;
const W_MM_REGS: usize = 80;
const W_MXCSR: usize = 96;
/// Slots 98..=102: sync lazy de XMM/MM (ver `jit.rs`).
const W_XMM_SYNCED: usize = 98;
const W_XMM_PTR_LO: usize = 99;
const W_XMM_PTR_HI: usize = 100;
const W_MM_PTR_LO: usize = 101;
const W_MM_PTR_HI: usize = 102;
/// Slot 103 (`W_FPU_SYNCED`, perf4-lazyfpu): flag "FPU já sincronizada
/// neste despacho" — o prólogo do bloco x87 chama o helper de sync lazy
/// quando está 0 e o helper o marca (ver `jit.rs`). Deve bater com
/// `jit.rs`.
const W_FPU_SYNCED: u32 = 103;
/// Slots 16..=17 (`W_FPU_HELPER`, perf4-lazyfpu): endereço do helper do
/// sync lazy da FPU (`fpu_sync_lazy`, 64 bits), gravado pelo `run_block`
/// a cada despacho — o prólogo do bloco x87 o lê (`ldr x9, [x0, #64]` +
/// `blr x9`). Eram o LR salvo (`W_SAVED_LR`) no layout antigo do
/// `emit_chain` (2026-12-10 o LR passou p/ a pilha) e estavam mortos
/// desde então. Deve bater com `jit.rs`.
const W_FPU_HELPER: u32 = 16;
/// Slots 132..=133 (`W_EPOCH_TABLE`, Fase 4/ACHADO-012): ponteiro p/ a
/// tabela de épocas de escrita por página do guest (`write_epoch` do
/// `GuestArena`), gravado pelo `run_block` a cada despacho (0 nos
/// testes sem tabela). O prólogo do bloco o carrega em X24 (salvo/
/// restaurado com X19-X22/X23) e cada store guest emitido incrementa
/// `epoch[ea>>12]` direto (ver `emit_smc_bump`) — é o que fecha o SMC
/// de escritas do próprio JIT, que antes não bumpavam época nenhuma.
/// `REGARRAY_LEN` sobe p/ 134 (ver `jit.rs`). Deve bater com `jit.rs`.
const W_EPOCH_TABLE: u32 = 132;

/// Registradores NEON de rascunho (Q0..=Q7, caller-saved). São mortos
/// entre instruções — o estado vivo mora no array —, a mesma regra dos
/// rascunhos D0..=D2 do x87 (que sobrepõem V0..=V2).
const Q_A: u32 = 0;
const Q_B: u32 = 1;
const Q_C: u32 = 2;
const Q_D: u32 = 3;
const Q_E: u32 = 4;
const Q_F: u32 = 5;
const Q_H: u32 = 7;

/// Registradores FP temporários (rascunho morto entre instruções x87 — o
/// estado da FPU vive no array, nunca em `D0..D2` através de um salto).
const D_VAL: u32 = 0;
const D_VAL2: u32 = 1;

/// Limite de instruções x86 por cadeia de blocos (um `try_run`).
///
/// Sem limite, uma cadeia (ex.: o loop da Morton) nunca voltaria ao
/// despachante e o orçamento (`EMU_BUDGET`) nunca seria checado. O
/// encadeamento testa `W_COUNT` antes de cada salto e volta ao despachante
/// ao atingir o limite — o excesso sobre o orçamento é no máximo o limite
/// mais um bloco (desprezível frente a 500M). 1024 cabe no imediato de 12
/// bits do `cmp` (ver `emit_chain`).
const CHAIN_LIMIT: u32 = 1024;

pub const KIND_ADD: u32 = 1;
pub const KIND_SUB: u32 = 2;
pub const KIND_LOGIC: u32 = 3;
pub const KIND_INC: u32 = 4;
pub const KIND_DEC: u32 = 5;
/// Shift: `W_OPA` = valor original, `W_OPB` = contagem (1..=31),
/// `W_RES` = resultado. O `dir` está no kind: 6 = SHL, 7 = SHR, 8 = SAR.
pub const KIND_SHIFT_SHL: u32 = 6;
pub const KIND_SHIFT_SHR: u32 = 7;
pub const KIND_SHIFT_SAR: u32 = 8;
/// `imul` 2/3 operandos: `W_OPA`/`W_OPB` = operandos com sinal; só CF/OF
/// mudam (overflow do produto). Ver `set_imul_flags`.
pub const KIND_IMUL: u32 = 9;
/// Comparação SSE (`comiss`/`comisd`/`ucomiss`/`ucomisd`): `W_RES` guarda
/// os bits CF=1, PF=4, ZF=64 já computados pelo codegen. OF/SF/AF = 0.
pub const KIND_COMIS: u32 = 10;
/// ALU de 8 bits (`add`/`sub`/`and`/`or`/`xor`/`cmp`/`test` byte): mesmos
/// metadados dos kinds de 32 bits, mas o `flags_to_x86` reconstrói as flags
/// com `size = 1` (SF = bit 7, PF = paridade do byte baixo, AF = nibble).
pub const KIND_ADD8: u32 = 11;
pub const KIND_SUB8: u32 = 12;
pub const KIND_LOGIC8: u32 = 13;
/// `inc`/`dec` de 8 bits: idem ao `KIND_INC`/`KIND_DEC`, com `size = 1`.
pub const KIND_INC8: u32 = 14;
pub const KIND_DEC8: u32 = 15;
/// `adc`/`sbb`: `W_OPA`/`W_OPB` = operandos SEM o carry; o carry de entrada
/// (0/1) vai para o slot 97 (`W_CF_IN`) e o `flags_to_x86` soma na conta.
pub const KIND_ADC: u32 = 16;
pub const KIND_SBB: u32 = 17;
pub const KIND_ADC8: u32 = 18;
pub const KIND_SBB8: u32 = 19;
/// ALU de 16 bits: idem aos kinds de 8 bits, com `size = 2` na
/// reconstrução de flags (byte no topo do registrador, `<<16`).
pub const KIND_ADD16: u32 = 20;
pub const KIND_SUB16: u32 = 21;
pub const KIND_LOGIC16: u32 = 22;
pub const KIND_INC16: u32 = 23;
pub const KIND_DEC16: u32 = 24;
pub const KIND_ADC16: u32 = 25;
pub const KIND_SBB16: u32 = 26;
/// `mul` de 1 operando: `W_OPA`/`W_OPB` = operandos (sem sinal); só
/// CF/OF mudam (produto não cabe na largura, via `W_FLAG_SIZE`).
pub const KIND_MUL: u32 = 27;
/// `sahf`: `W_RES` guarda o byte baixo novo (AH & 0xD5) já computado
/// pelo código gerado; só os bits 0..7 mudam (o interpretador faz
/// `eflags = (eflags & !0xFF) | (ah & 0xD5)`). Sem isto, o `flags_to_x86`
/// do fim do bloco reconstruía as flags dos metadados do flag-setter
/// anterior (ex.: o `cmpw` do `sin` do CRT) por cima do slot 9 que o
/// `sahf` escreveu — e um `jp` seguinte lia PF=1 (Antz 500M: 265 draws
/// em vez de 266, 2.048 `fprem1` em vez de 0).
pub const KIND_SAHF: u32 = 28;
/// `popf`: `W_RES` guarda o EFLAGS desempilhado já computado pelo código
/// gerado; o `flags_to_x86` aplica o valor inteiro (32 bits) ou só os
/// 16 bits baixos (popf16: `eflags = (eflags & 0xFFFF0000) | v`), como
/// o interpretador. Sem isto, o `flags_to_x86` caía no default e mantinha
/// as flags do flag-setter anterior — e um `jcc` seguinte lia flags
/// velhas. Mesmo padrão do `KIND_SAHF` (o `popf` também não é
/// commitável: as flags não vêm do NZCV).
pub const KIND_POPF: u32 = 29;
/// `fcomi`/`fucomi` (`CompareInt`): `W_RES` guarda os bits CF=1 e ZF=64
/// já computados pelo código gerado (via `FCMP` + `CSEL`s — ver o braço
/// `CompareInt` do `emit_x87`); PF e OF são sempre 0 e SF/AF são
/// preservados (o interpretador só escreve CF/OF/ZF/PF — ver
/// `flags_to_x86`, que limpa só esses 4 bits e aplica `r & 0x41`).
/// Desvia do hardware real num ponto: o interpretador mapeia NaN para
/// `Less` (`compare_values` em `emu-cpu`), então NaN dá CF=1, ZF=0, PF=0
/// — e NÃO CF=ZF=PF=1 (unordered do x86). O `W_RES` já nasce com esse
/// mapeamento (CF = CC|VS, ZF = EQ&!VS).
pub const KIND_FCOMI: u32 = 30;
/// `bt/bts/btr/btc` reg32 (Fase 4, ACHADO-016): `W_RES` = CF (0/1);
/// só o CF muda, o resto é preservado (como `fcomi`: guarda
/// commit-or-break no bloco e recusa como alvo de cadeia).
pub const KIND_BT: u32 = 31;
/// `bsf/bsr` (Fase 4): `W_RES` = ZF já posicionado (64 ou 0); só o
/// ZF muda. Idem guarda/recusa do `KIND_BT`.
pub const KIND_BSF: u32 = 32;
/// `rol`/`ror` 32 bits (Fase 4): `W_RES` = resultado; flags =
/// lógica do resultado + CF (bit que girou p/ dentro), OF=0 —
/// exatamente o `set_logic_flags`+`set_cf` do interpretador.
/// Contagem efetiva 0 não escreve meta (flags preservadas).
pub const KIND_ROL: u32 = 33;
pub const KIND_ROR: u32 = 34;
/// `rol`/`ror` por CL (rodada 2): a contagem efetiva pode ser 0 em
/// runtime e aí as flags são as ANTERIORES (o emissor nem escreve a
/// meta). Kind distinto p/ o tradutor NÃO materializar `jcc` do
/// `W_RES` (que seria o do setter anterior — ex.: `bt; rol cl,0; je`
/// decidia pelo CF do `bt` como se fosse o resultado do rol) e p/ o
/// resolvedor recusar o bloco como alvo de cadeia (preserva flags
/// quando n=0, como `bt`/`bsf`). No `flags_to_x86` valem como
/// `KIND_ROL`/`KIND_ROR` (só são gravados quando n != 0).
pub const KIND_ROL_CL: u32 = 35;
pub const KIND_ROR_CL: u32 = 36;

/// Registrador temporário que guarda o endereço efetivo calculado.
const X_EA: u32 = X5;
/// Registrador temporário do valor do operando.
const X_VAL: u32 = X6;
/// Segundo temporário do valor (ex.: operando `b`).
const X_VAL2: u32 = X7;

/// Traduz um bloco x86 a partir de `start_eip`.
///
/// `has_fpu = true` permite traduzir instruções x87 (o chamador garante
/// que o estado da FPU está no array — via `try_run_fpu`); `false` termina
/// o bloco antes de qualquer x87, como antes.
/// `(regalloc_ok, has_sse, has_x87)`: `has_sse`/`has_x87` dizem se o bloco
/// (até o primeiro terminador) contém SSE / x87 — nesses casos o regalloc
/// de GPRs fica desligado (ver `REGALLOC`) e o prólogo de sync lazy
/// correspondente é emitido. `has_x87` inclui o `emms` (ele escreve os
/// slots da FPU e o fim do despacho os devolve — precisa do sync lazy
/// mesmo sem x87 "de verdade"), mas o `emms` sozinho NÃO desliga o
/// regalloc: o emissor dele não usa os registradores alocados.
fn pre_scan_regalloc(code: &[u8], regs: &Registers) -> (bool, bool, bool) {
    // Métricas do bloco (até o primeiro terminador, máx. 64 insns):
    // `total`/`mem_ops`/`has_string` param no primeiro terminador
    // (inclusive `jcc`) — é a régua com que o regalloc seletivo foi
    // medido. Já a DETECÇÃO de SSE/x87 continua além do `jcc` (o
    // tradutor emite o stub do desvio e segue pelo caminho reto):
    // parar nela escondia o SSE atrás de um `jcc` inicial e o
    // `has_sse=false` desligava o prólogo de sync-in lazy de XMM/MM —
    // os slots XMM começavam zerados e o sync-out apagava os XMM
    // vivos na entrada do bloco (verify em 0x4c20cb no Antz: xmm4..6
    // zerados pelo JIT, preservados pelo interpretador). A detecção
    // para nos terminadores incondicionais, onde o tradutor para.
    let mut pos = 0usize;
    let mut total: u32 = 0;
    let mut mem_ops: u32 = 0;
    let mut scanned: u32 = 0;
    let mut metrics_done = false;
    let mut has_sse_x87 = false;
    let mut has_sse = false;
    let mut has_emms = false;
    let mut has_string = false;
    while pos < code.len() && scanned < MAX_BLOCK_INSNS {
        let (insn, n) = match decode(&code[pos..], regs) {
            Ok(v) => v,
            Err(_) => break,
        };
        match &insn {
            Insn::Sse(_) => {
                has_sse = true;
                has_sse_x87 = true;
            }
            Insn::X87(_) => has_sse_x87 = true,
            Insn::Emms => has_emms = true,
            Insn::Movs(..) | Insn::Stos(..) | Insn::Lods(..) | Insn::Scas(..) | Insn::Cmps(..) => {
                if !metrics_done {
                    has_string = true;
                }
            }
            _ => {}
        }
        let term = matches!(
            insn,
            Insn::JmpRel(_)
                | Insn::JmpRm(_)
                | Insn::CallRel(_)
                | Insn::CallRm(_)
                | Insn::Ret
                | Insn::RetImm(_)
        );
        if !metrics_done {
            if insn_touches_mem(&insn) {
                mem_ops += 1;
            }
            total += 1;
            if term || matches!(insn, Insn::Jcc { .. }) {
                metrics_done = true;
            }
        }
        scanned += 1;
        pos += n as usize;
        if term {
            break;
        }
    }
    // `has_x87` inclui o `emms` (ver o doc acima): ele escreve os slots
    // da FPU e precisa do sync lazy, mas não desliga o regalloc.
    let has_x87 = has_sse_x87 || has_emms;
    if has_sse_x87 {
        return (false, has_sse, has_x87);
    }
    // A/B via env (só na compilação do bloco, custo desprezível):
    // EMU_REGALLOC=0 desliga; =1 liga em todo bloco sem SSE/x87;
    // =2 (default) é o modo seletivo abaixo.
    let ok = match std::env::var("EMU_REGALLOC").ok().as_deref() {
        Some("0") => false,
        Some("1") => true,
        _ => {
            // Seletivo: o spill de EAX-EBX a cada fault-guard custa quando
            // o bloco acessa memória com frequência, e string-ops mexem
            // nos slots direto (reload de 4). Liga só em blocos longos o
            // bastante p/ amortizar prólogo/spills e com <= 1/3 de acessos
            // à memória. Medido no Antz 2026-12-10 (ver REGALLOC abaixo).
            !has_string && total >= 8 && mem_ops * 3 <= total
        }
    };
    (ok, has_sse, has_x87)
}

pub fn translate(
    code: &[u8],
    start_eip: u32,
    regs: &Registers,
    has_fpu: bool,
) -> Result<Block, BlockError> {
    let mut asm = Asm::new();
    let mut pos = 0usize;
    let mut count = 0u32;
    let mut sets_flags = false;
    let mut writes_mem = false;
    let mut touches_mem = false;
    // `true` se alguma instrução traduzida é x87 (para o `Jit` recusar o
    // bloco sem FPU).
    let mut has_x87 = false;
    let mut x87_flag_written = false;
    let mut sse_flag_written = false;
    // Tipo da última operação do bloco que deixou `NZCV` consistente com as
    // flags x86 (necessário para decidir um `jcc` nativamente).
    let mut last_flag: Option<FlagOp> = None;
    // Kind da última instrução que mexeu em flags no bloco (para o guarda do
    // `imul`: ele preserva SF/ZF/AF/PF, então só pode seguir outro `imul` —
    // ver o guarda antes de `emit_insn`).
    let mut last_flag_kind: Option<u32> = None;
    // Tamanho do operando da última instrução que mexeu em flags no bloco
    // (para a materialização de NZCV do fix 2.2: o `jcc` seguinte lê os
    // metadados do último flag-setter, e o tamanho decide o shift).
    let mut last_flag_size: Option<u32> = None;
    // Kind da PRIMEIRA instrução que mexeu em flags no bloco (para o
    // encadeamento: ver `first_flag_kind` no `Block`).
    let mut first_flag_kind: Option<u32> = None;
    // EIP final forçado (por um `jmp` incondicional).
    let mut final_eip: Option<u32> = None;
    // `true` se o EIP final já está no slot 8 (alvo dinâmico: `call [mem]`,
    // `jmp [mem]`, `ret`): o epílogo NÃO deve sobrescrevê-lo com o EIP de
    // fall-through. `call rel32`/`jmp rel32` têm alvo estático e usam
    // `final_eip`.
    let mut dynamic_eip = false;
    // O slot 9 do array (EFLAGS de entrada do bloco, escrito pelo
    // despachante em `regs_to_array`) só reflete o estado atual enquanto
    // nenhuma instrução que mexe em flags foi emitida: depois dela, o slot
    // fica obsoleto (o NZCV é quem está vivo). Enquanto `eflags_live`,
    // um `jcc` sem NZCV decidível pode ser resolvido testando os BITS do
    // slot 9 (ver `emit_eflags_jcc_branch`) — era o caso dominante de
    // fallback pro interpretador (todo bloco que começa com `jcc`, ou cujo
    // `jcc` vem depois de um `or`/`xor`/`inc`/`imul`).
    let mut eflags_live = true;
    // Algum `jcc` usou o slot 9 de entrada (ver `Block::entry_eflags`).
    let mut entry_eflags = false;
    // `(posição do desvio, EIP-alvo, nº de instruções executadas até o salto)`
    // de cada `jcc` tomado.
    let mut jcc_stubs: Vec<(usize, u32, u32, (u64, u64, u64, u64, u64, u64, u64))> = Vec::new();
    // `(posição do `bl`, posição do `ret`)` de cada ponto de encadeamento.
    let mut chain_links: Vec<(usize, usize, usize, usize)> = Vec::new();

    // Regalloc desligado em blocos com SSE/x87 (os emissores deles escrevem
    // slots do array direto). Pré-varredura barata até o primeiro
    // terminador; na dúvida (termina cedo) é conservador: pode desligar à
    // toa, nunca ligar errado.
    let (regalloc_ok, has_sse, has_x87_pre) = pre_scan_regalloc(code, regs);
    let regalloc = REGALLOC && regalloc_ok;
    let mut alloc_dirty: u32 = 0;
    // Prólogo (só na entrada pelo despachante; a cadeia entra em
    // `chain_offset`, depois disto): salva X19–X22 do chamador UMA vez por
    // despacho (slot 46 = "já salvo"; cadeias mistas regalloc↔não-regalloc
    // reutilizam o mesmo save — o restore é no `ret_pos` do `emit_chain`)
    // e, em blocos regalloc, carrega os GPRs do guest dos slots.
    {
        asm.ldr_w(X10, X0, W_SAVED_MARK * 4);
        let save_branch = asm.len();
        asm.cbz_w(X10, 0); // placeholder → save (remendado abaixo)
        if regalloc {
            asm.ldr_w(alloc_reg32(0).unwrap(), X0, 0);
            asm.ldr_w(alloc_reg32(1).unwrap(), X0, 1 * 4);
            asm.ldr_w(alloc_reg32(2).unwrap(), X0, 2 * 4);
            asm.ldr_w(alloc_reg32(3).unwrap(), X0, 3 * 4);
        }
        let body_branch = asm.len();
        asm.b(0); // placeholder → corpo (remendado abaixo)
        let save_pos = asm.len();
        asm.patch_bcond(save_branch, save_pos);
        asm.sub_imm_x_sp(31, 31, 64);
        asm.stp_x(X19, X20, 31, 0);
        asm.stp_x(X21, X22, 31, 16);
        asm.str_x(X_COUNT, 31, 32);
        // X24 = base da tabela de épocas (SMC): salvo aqui, restaurado
        // no RET do `emit_chain`; elos da cadeia o herdam vivo (como
        // X19-X22/X23). 0 = sem tabela (testes) -> bump pula via cbz.
        asm.str_x(X24, 31, 40);
        asm.ldr_x(X24, X0, W_EPOCH_TABLE * 4);
        // Zera o contador DEPOIS de salvar o X23 do chamador (zerar antes
        // fazia o RET restaurar 0 no registrador do chamador Rust, que
        // guardava `self` nele — crash dependente de alocação).
        asm.mov_imm_w(X_COUNT, 0);
        asm.mov_imm_w(X10, 0x100);
        asm.str_w(X10, X0, W_SAVED_MARK * 4);
        if regalloc {
            asm.ldr_w(alloc_reg32(0).unwrap(), X0, 0);
            asm.ldr_w(alloc_reg32(1).unwrap(), X0, 1 * 4);
            asm.ldr_w(alloc_reg32(2).unwrap(), X0, 2 * 4);
            asm.ldr_w(alloc_reg32(3).unwrap(), X0, 3 * 4);
        }
        let body_pos = asm.len();
        asm.patch_branch(body_branch, body_pos);
    }
    let chain_offset = (asm.len() * 4) as u32;

    // Histograma de execuções por bloco (`EMU_BLOCKHIST`, perf4 icache):
    // conta TODAS as execuções do bloco — a entrada é comum ao
    // despachante e à cadeia (inclusive elos já remendados p/ `b`, que
    // contornam o resolvedor), então o contador no ponto de entrada é
    // a única medição completa. Custo zero sem a env (nada é emitido).
    emit_blockhist_inc(&mut asm);

    // Sync lazy de XMM/MM no prólogo do bloco SSE (depois do
    // chain_offset: roda na entrada pelo despachante E pela cadeia,
    // inclusive arestas remendadas que contornam o resolvedor — por
    // isso NÃO depende de mediação do resolvedor como o FPU lazy).
    // Uma vez por despacho (flag no slot); os ponteiros de staging
    // (Registers.xmm/mm) são gravados pelo run_block.
    if has_sse {
        asm.ldr_w(X10, X0, (W_XMM_SYNCED * 4) as u32);
        let done = asm.len();
        asm.cbnz_w(X10, 0);
        asm.ldr_w(X11, X0, (W_XMM_PTR_LO * 4) as u32);
        asm.ldr_w(X12, X0, (W_XMM_PTR_HI * 4) as u32);
        asm.lsl_imm_x(X12, X12, 32);
        asm.orr_reg_x(X11, X11, X12);
        for i in 0..16u32 {
            asm.ldr_x(X10, X11, i * 8);
            asm.str_x(X10, X0, (W_XMM_REGS * 4) as u32 + i * 8);
        }
        asm.ldr_w(X11, X0, (W_MM_PTR_LO * 4) as u32);
        asm.ldr_w(X12, X0, (W_MM_PTR_HI * 4) as u32);
        asm.lsl_imm_x(X12, X12, 32);
        asm.orr_reg_x(X11, X11, X12);
        for i in 0..8u32 {
            asm.ldr_x(X10, X11, i * 8);
            asm.str_x(X10, X0, (W_MM_REGS * 4) as u32 + i * 8);
        }
        asm.mov_imm_w(X10, 1);
        asm.str_w(X10, X0, (W_XMM_SYNCED * 4) as u32);
        asm.patch_bcond(done, asm.len());
    }

    // Sync lazy da FPU x87 no prólogo do bloco x87 (perf4-lazyfpu,
    // depois do chain_offset como o sync lazy de XMM/MM: roda na entrada
    // pelo despachante E pela cadeia, inclusive arestas remendadas que
    // contornam o resolvedor — por isso NÃO depende de mediação do
    // resolvedor). Uma vez por despacho (flag no slot 103): o helper
    // (`fpu_sync_lazy`, endereço nos slots 16..=17) copia o estado da
    // FPU p/ os slots 22..=44. Sem ele, um bloco x87 leria slots
    // obsoletos — e um bloco `emms` (que escreve os slots) devolveria
    // lixo no fim do despacho. A chamada preserva X1/X2/X30
    // (caller-saved vivos no prólogo) na pilha; X0 (array) volta pelo
    // retorno do helper; X19–X28 e X23 (contador) são callee-saved e o
    // helper os preserva por ABI.
    if has_fpu && has_x87_pre {
        asm.ldr_w(X10, X0, (W_FPU_SYNCED * 4) as u32);
        let done = asm.len();
        asm.cbnz_w(X10, 0);
        asm.sub_imm_x_sp(31, 31, 32);
        asm.stp_x(X1, X2, 31, 0);
        asm.str_x(30, 31, 16);
        asm.ldr_x(X9, X0, (W_FPU_HELPER * 4) as u32);
        asm.blr_x(X9);
        asm.ldp_x(X1, X2, 31, 0);
        asm.ldr_x(30, 31, 16);
        asm.add_imm_x_sp(31, 31, 32);
        asm.patch_bcond(done, asm.len());
    }

    while pos < code.len() && count < MAX_BLOCK_INSNS {
        let (insn, n) = match decode(&code[pos..], regs) {
            Ok(v) => v,
            Err(_) => break,
        };
        let insn_eip = start_eip.wrapping_add(pos as u32);
        let next_eip = insn_eip.wrapping_add(n as u32);
        // DCE de metadados de flags: se a PRÓXIMA instrução é um setter
        // primário sem memória que sobrescreve KIND/RES (e OPA/OPB quando
        // seu kind os lê), as stores KIND/OPA/OPB/RES desta instrução
        // nunca são lidas (só o NZCV é consumido entre elas) — pulá-las
        // economiza ~4-5 insns de host por setter. Condições estritas em
        // `insn_overwrites_flag_meta`; `count < 63` garante que a próxima
        // será de fato emitida neste bloco (limite de 64).
        let meta_dead = count + 1 < MAX_BLOCK_INSNS
            && insn_is_flag_setter(&insn)
            && !insn_touches_mem(&insn)
            && decode(&code[(pos + n as usize)..], regs)
                .map(|(nx, _)| insn_overwrites_flag_meta(&nx))
                .unwrap_or(false);
        // Desvios. O bloco **não** desvia nativamente para o alvo: no caminho
        // tomado ele grava o EIP-alvo e retorna; no caminho reto continua
        // traduzindo. Isso estende blocos longos no caso comum (predicado falso
        // ou `jmp` de cauda) sem precisar de controle de fluxo intra-bloco.
        match &insn {
            Insn::JmpRel(rel) => {
                // `jmp` incondicional: termina o bloco no alvo.
                let target = (next_eip as i32).wrapping_add(*rel) as u32;
                // Salto para o próprio início do bloco num bloco VAZIO não faz
                // progresso: o verificador diferencial compararia o estado
                // pós-bloco com o estado *inicial* (o interpretador não
                // executa nada), então deixamos o `jmp` para o interpretador.
                // Com `count > 0` o bloco já progrediu e o salto é um
                // terminador válido — em particular a aresta de volta do loop
                // quente (Morton), que o encadeamento precisa para não voltar
                // ao despachante a cada iteração.
                if target == start_eip && count == 0 {
                    break;
                }
                final_eip = Some(target);
                pos += n as usize;
                count += 1;
                break;
            }
            Insn::Jcc { cond, rel } => {
                // Decisão nativa, em ordem: (1) flags vivas em `NZCV`
                // (operação do próprio bloco — inclui lógicas byte via
                // `ANDS tmp,res,res` e tamanhos 8/16 via topo do registrador);
                // (2) materialização dos metadados do último flag-setter
                // (fix 2.2 do origin, p/ casos em que o NZCV vivo não serve);
                // (3) slot de EFLAGS de entrada ainda vivo (`eflags_live`).
                // Sem nenhum dos três, o bloco termina antes do `jcc`.
                let arm = last_flag.and_then(|op| arm_cond(*cond, op)).or_else(|| {
                    if entry_eflags {
                        None
                    } else {
                        materialize_jcc(&mut asm, *cond, last_flag_kind, last_flag_size)
                    }
                });
                match arm {
                    Some(c) => {
                        let target = (next_eip as i32).wrapping_add(*rel) as u32;
                        // Ver comentário do `jmp`: alvo == início só é
                        // problema num bloco vazio (sem progresso).
                        if target == start_eip && count == 0 {
                            break;
                        }
                        let at = asm.len();
                        asm.b_cond(c, 0); // alvo preenchido no epílogo
                        pos += n as usize;
                        count += 1;
                        // Instruções executadas se este `jcc` for tomado: todas
                        // até ele, inclusive.
                        jcc_stubs.push((at, target, count, pack_memcnt_all(&asm.mem_mix)));
                        // `jcc` não altera flags: segue pelo caminho reto.
                        continue;
                    }
                    None if eflags_live => {
                        let target = (next_eip as i32).wrapping_add(*rel) as u32;
                        if target == start_eip && count == 0 {
                            break;
                        }
                        let at = emit_eflags_jcc_branch(&mut asm, *cond);
                        entry_eflags = true;
                        pos += n as usize;
                        count += 1;
                        jcc_stubs.push((at, target, count, pack_memcnt_all(&asm.mem_mix)));
                        continue;
                    }
                    None => break,
                }
            }
            // `call rel32`: empilha o endereço de retorno e desvia. É o fim
            // do bloco (o alvo é outro bloco), mas o `push` é nativo: sem
            // isso, cada `call` forçava um round-trip ao interpretador.
            Insn::CallRel(rel) => {
                let target = (next_eip as i32).wrapping_add(*rel) as u32;
                emit_fault_guard(&mut asm, pos as u32, count, alloc_dirty, regalloc);
                asm.mov_imm_w(X_VAL, next_eip);
                emit_push_xval(&mut asm, X_VAL);
                // O `push` escreve memória, mas este braço sai do laço antes
                // da atualização de `writes_mem`/`touches_mem` no fim dele —
                // sem estas linhas o bloco diria que não escreve memória e o
                // verificador diferencial compararia o replay sobre a pilha
                // já alterada (falso positivo, ex. 0x55f784: `pop %esi` relê
                // o endereço de retorno empilhado pelo `call`).
                writes_mem = true;
                touches_mem = true;
                final_eip = Some(target);
                pos += n as usize;
                count += 1;
                break;
            }
            // `call [mem]`/`call reg`: alvo dinâmico — o EIP final vai para
            // o slot 8 na hora (epílogo não sobrescreve; ver `dynamic_eip`).
            Insn::CallRm(op) => {
                if !(is_reg32(op) || matches!(op, Operand::Mem(m) if m.size == 4)) {
                    break;
                }
                emit_fault_guard(&mut asm, pos as u32, count, alloc_dirty, regalloc);
                let r = load_op(&mut asm, op, X_VAL2, regalloc);
                asm.mov_imm_w(X_VAL, next_eip);
                emit_push_xval(&mut asm, X_VAL);
                // Idem ao `call rel32`: o `push` escreve memória.
                writes_mem = true;
                touches_mem = true;
                asm.str_w(r, X0, 8 * 4); // eip = alvo
                dynamic_eip = true;
                pos += n as usize;
                count += 1;
                break;
            }
            // `jmp [mem]`/`jmp reg`: mesma forma do `call` indireto, sem push.
            Insn::JmpRm(op) => {
                if !(is_reg32(op) || matches!(op, Operand::Mem(m) if m.size == 4)) {
                    break;
                }
                emit_fault_guard(&mut asm, pos as u32, count, alloc_dirty, regalloc);
                let r = load_op(&mut asm, op, X_VAL, regalloc);
                // O alvo indireto é lido (da memória ou do registrador);
                // este braço também sai do laço antes da atualização.
                touches_mem = true;
                asm.str_w(r, X0, 8 * 4); // eip = alvo
                dynamic_eip = true;
                pos += n as usize;
                count += 1;
                break;
            }
            // `ret`: desempilha o endereço de retorno para o EIP. O `pop`
            // pode faltar (pilha inválida) — o guarda cobre o acesso.
            Insn::Ret => {
                emit_fault_guard(&mut asm, pos as u32, count, alloc_dirty, regalloc);
                emit_pop_xval(&mut asm, 0);
                // O `pop` lê a pilha; este braço sai do laço antes da
                // atualização de `touches_mem` (sem ela, um bloco que é só
                // `ret` rodaria sem a proteção de fault do `setjmp`).
                touches_mem = true;
                asm.str_w(X_VAL, X0, 8 * 4); // eip = [esp]
                dynamic_eip = true;
                pos += n as usize;
                count += 1;
                break;
            }
            Insn::RetImm(extra) => {
                emit_fault_guard(&mut asm, pos as u32, count, alloc_dirty, regalloc);
                emit_pop_xval(&mut asm, *extra as u32);
                touches_mem = true;
                asm.str_w(X_VAL, X0, 8 * 4); // eip = [esp]
                dynamic_eip = true;
                pos += n as usize;
                count += 1;
                break;
            }
            // `movs`/`stos`/`lods` (com ou sem REP): laço nativo com o
            // store-back de ESI/EDI/ECX a cada iteração (fault no meio =
            // retoma no interpretador do elemento que faltou). Não mexe
            // nas flags do guest; o DF vem do slot 9 (`cld`/`std` gravam
            // nele e ele é seguro entre elos da cadeia).
            Insn::Movs(size, rep)
            | Insn::Stos(size, rep)
            | Insn::Lods(size, rep)
            | Insn::Scas(size, rep)
            | Insn::Cmps(size, rep) => {
                let op = if matches!(insn, Insn::Movs(..)) {
                    StrOp::Movs
                } else if matches!(insn, Insn::Stos(..)) {
                    StrOp::Stos
                } else if matches!(insn, Insn::Scas(..)) {
                    StrOp::Scas
                } else if matches!(insn, Insn::Cmps(..)) {
                    StrOp::Cmps
                } else {
                    StrOp::Lods
                };
                emit_fault_guard(&mut asm, pos as u32, count, alloc_dirty, regalloc);
                touches_mem = true;
                if matches!(op, StrOp::Movs | StrOp::Stos) {
                    writes_mem = true;
                }
                emit_string_op(&mut asm, op, *size as u32, *rep);
                if matches!(op, StrOp::Scas | StrOp::Cmps) {
                    // SCAS/CMPS gravam flags via meta (KIND_SUB por
                    // tamanho) a cada iteracao; o NZCV vivo do bloco
                    // nao vale mais depois delas.
                    sets_flags = true;
                    last_flag_kind = Some(match *size {
                        1 => KIND_SUB8,
                        2 => KIND_SUB16,
                        _ => KIND_SUB,
                    });
                    if first_flag_kind.is_none() {
                        first_flag_kind = last_flag_kind;
                    }
                    eflags_live = false;
                    last_flag = None;
                }
                if regalloc {
                    // O laço mexeu nos slots de ECX/ESI/EDI direto: recarrega.
                    emit_reload_alloc(&mut asm, regalloc);
                    alloc_dirty = 0;
                }
                pos += n as usize;
                count += 1;
                if regalloc {
                    alloc_dirty |= insn_alloc_dst(&insn);
                }
                continue;
            }
            // `adc`/`sbb`: o carry de entrada sai do NZCV vivo (Add/Sub),
            // é 0 após lógica, ou do bit CF do slot 9 (entrada). Guardado
            // no slot 21; os metadados levam os operandos crus e o
            // `flags_to_x86` (kinds ADC/SBB) refaz as flags com carry.
            Insn::Adc { dst, src } | Insn::Sbb { dst, src } => {
                let is_adc = matches!(insn, Insn::Adc { .. });
                let (shift, bits) = top_shift(dst);
                let byte = shift != 0;
                let dst_ok = is_reg32(dst)
                    || matches!(dst, Operand::Reg8(_) | Operand::Reg16(_))
                    || matches!(dst, Operand::Mem(m) if m.size == 1 || m.size == 2 || m.size == 4);
                let src_ok = is_reg32(src)
                    || matches!(src, Operand::Reg8(_) | Operand::Reg16(_))
                    || imm(src).is_some()
                    || matches!(src, Operand::Mem(m) if m.size == 1 || m.size == 2 || m.size == 4);
                let size_ok = match (op_size(dst), op_size(src)) {
                    (Some(a), Some(b)) => a == b,
                    _ => true,
                };
                if !(dst_ok && src_ok && size_ok) {
                    break;
                }
                // 0 = carry 0 (Logic), 1 = carry do ARM (Add), 2 = !carry
                // do ARM (Sub), 3 = bit CF do EFLAGS de entrada.
                let cf_mode: u32 = match last_flag {
                    Some(FlagOp::Add) => 1,
                    Some(FlagOp::Sub) => 2,
                    Some(FlagOp::Logic) => 0,
                    Some(FlagOp::IncDec) => break,
                    None if eflags_live => 3,
                    None => break,
                };
                if is_mem(dst) || is_mem(src) {
                    emit_fault_guard(&mut asm, pos as u32, count, alloc_dirty, regalloc);
                    touches_mem = true;
                    if is_mem(dst) {
                        writes_mem = true;
                    }
                }
                let rd = load_op(&mut asm, dst, X_VAL, regalloc);
                let mut rs = load_op(&mut asm, src, X_VAL2, regalloc);
                if rd == rs {
                    // dst == src alocado: o ajuste b+cf destruiria o dst.
                    asm.mov_reg_w(X_VAL2, rs);
                    rs = X_VAL2;
                }
                if byte {
                    asm.ubfm_w(rd, rd, 0, bits);
                    asm.ubfm_w(rs, rs, 0, bits);
                }
                match cf_mode {
                    0 => asm.mov_imm_w(X10, 0),
                    1 => {
                        asm.mov_imm_w(X10, 1);
                        asm.csel_w(X10, X10, 31, crate::aarch64::cond::CS);
                    }
                    2 => {
                        asm.mov_imm_w(X10, 1);
                        asm.csel_w(X10, X10, 31, crate::aarch64::cond::CC);
                    }
                    _ => {
                        asm.ldr_w(X10, X0, 9 * 4);
                        asm.ubfm_w(X10, X10, 0, 0);
                        entry_eflags = true;
                    }
                }
                asm.str_w(X10, X0, W_CF_IN * 4);
                // Metadados com os operandos crus (antes do ajuste).
                if !meta_dead {
                    asm.str_w(rd, X0, W_OPA * 4);
                    asm.str_w(rs, X0, W_OPB * 4);
                }
                asm.add_reg_w(rs, rs, X10); // b + cf (só p/ o resultado)
                if byte {
                    asm.lsl_imm_w(rd, rd, shift);
                    asm.lsl_imm_w(rs, rs, shift);
                }
                if is_adc {
                    asm.adds_reg_w(rd, rd, rs);
                } else {
                    asm.subs_reg_w(rd, rd, rs);
                }
                let kind = match (is_adc, shift) {
                    (true, 24) => KIND_ADC8,
                    (true, 16) => KIND_ADC16,
                    (true, _) => KIND_ADC,
                    (false, 24) => KIND_SBB8,
                    (false, 16) => KIND_SBB16,
                    (false, _) => KIND_SBB,
                };
                if byte {
                    if !meta_dead {
                        asm.lsr_imm_w(X10, rd, shift);
                        asm.str_w(X10, X0, W_RES * 4);
                        asm.mov_imm_w(X10, kind);
                    }
                    asm.lsr_imm_w(rd, rd, shift);
                } else if !meta_dead {
                    asm.str_w(rd, X0, W_RES * 4);
                    asm.mov_imm_w(X10, kind);
                }
                if !meta_dead {
                    asm.str_w(X10, X0, W_KIND * 4);
                }
                store_op(&mut asm, dst, rd, regalloc);
                // Estado do tradutor (este braço pula o pós-processamento):
                sets_flags = true;
                last_flag_kind = Some(kind);
                if first_flag_kind.is_none() {
                    first_flag_kind = last_flag_kind;
                }
                eflags_live = false;
                last_flag = Some(if is_adc { FlagOp::Add } else { FlagOp::Sub });
                pos += n as usize;
                count += 1;
                if regalloc {
                    alloc_dirty |= insn_alloc_dst(&insn);
                }
                continue;
            }
            // `setcc r/m8`: byte = condição (NZCV vivo ou EFLAGS de
            // entrada). Não mexe em flags; o NZCV continua válido.
            Insn::Setcc { cond, dst } => {
                let dst_ok = matches!(dst, Operand::Reg8(_))
                    || matches!(dst, Operand::Mem(m) if m.size == 1);
                if !dst_ok {
                    break;
                }
                let arm = last_flag.and_then(|op| arm_cond(*cond, op));
                // Caminho do `fcomi` (`KIND_FCOMI`): o bit vem de `W_RES`
                // (não do NZCV nem do slot 9) — ver `emit_fcomi_cond_bit`.
                let fcomi = if arm.is_none() && last_flag_kind == Some(KIND_FCOMI) {
                    emit_fcomi_cond_bit(&mut asm, *cond)
                } else if arm.is_none() && matches!(last_flag_kind, Some(KIND_BT) | Some(KIND_BSF))
                {
                    emit_bt_bsf_cond_bit(&mut asm, *cond, last_flag_kind.unwrap())
                } else {
                    None
                };
                if arm.is_none() && fcomi.is_none() && !eflags_live {
                    break;
                }
                if is_mem(dst) {
                    emit_fault_guard(&mut asm, pos as u32, count, alloc_dirty, regalloc);
                    writes_mem = true;
                    touches_mem = true;
                }
                match arm {
                    Some(c) => {
                        asm.mov_imm_w(X10, 1);
                        asm.csel_w(X4, X10, 31, c);
                    }
                    None => {
                        if let Some(when_one) = fcomi {
                            // Mesmo caso do slot 9, sem `entry_eflags`
                            // (o bit vem de `W_RES`, escrito neste bloco).
                            if !when_one {
                                asm.mov_imm_w(X10, 1);
                                asm.eor_reg_w(X4, X4, X10);
                            }
                        } else {
                            // Caminho do slot 9 (EFLAGS de entrada): o bit
                            // isolado vale 1 quando a condição é VERDADEIRA só
                            // se `when_one`; nas condições com `when_one=false`
                            // (No/Ae/Ne/Ns/Np/A/Ge/G) ele vale 1 quando a
                            // condição é FALSA — inverter antes de guardar.
                            // Sem isto, um `setg` no início de um bloco (ex.:
                            // 0x513c4a, Antz 1B: EFLAGS de entrada 0x84 →
                            // setg=0 no interpretador) devolvia 1 no JIT e o
                            // atômico Y era descartado no frustum (resíduo
                            // −806 draws). Rodada 9.
                            let when_one = emit_eflags_cond_bit(&mut asm, *cond);
                            entry_eflags = true;
                            if !when_one {
                                asm.mov_imm_w(X10, 1);
                                asm.eor_reg_w(X4, X4, X10);
                            }
                        }
                    }
                }
                store_op(&mut asm, dst, X4, regalloc);
                pos += n as usize;
                count += 1;
                if regalloc {
                    alloc_dirty |= insn_alloc_dst(&insn);
                }
                continue;
            }
            // `cmovcc r32, r/m32`: move condicional (flags intactas).
            Insn::Cmov { cond, dst, src } => {
                let shapes_ok = (is_reg32(dst) || matches!(dst, Operand::Mem(m) if m.size == 4))
                    && (is_reg32(src) || matches!(src, Operand::Mem(m) if m.size == 4));
                if !shapes_ok {
                    break;
                }
                let arm = last_flag.and_then(|op| arm_cond(*cond, op));
                // Caminho do `fcomi` (`KIND_FCOMI`): o bit vem de `W_RES`
                // — ver `emit_fcomi_cond_bit` e o gancho do `setcc`.
                let fcomi = if arm.is_none() && last_flag_kind == Some(KIND_FCOMI) {
                    emit_fcomi_cond_bit(&mut asm, *cond)
                } else if arm.is_none() && matches!(last_flag_kind, Some(KIND_BT) | Some(KIND_BSF))
                {
                    emit_bt_bsf_cond_bit(&mut asm, *cond, last_flag_kind.unwrap())
                } else {
                    None
                };
                if arm.is_none() && fcomi.is_none() && !eflags_live {
                    break;
                }
                if is_mem(dst) || is_mem(src) {
                    emit_fault_guard(&mut asm, pos as u32, count, alloc_dirty, regalloc);
                    touches_mem = true;
                    if is_mem(dst) {
                        writes_mem = true;
                    }
                }
                let rd = load_op(&mut asm, dst, X_VAL, regalloc);
                let rs = load_op(&mut asm, src, X_VAL2, regalloc);
                match arm {
                    Some(c) => {
                        asm.csel_w(rd, rs, rd, c);
                    }
                    None => {
                        // Mesmo caso do `setcc` acima, com um detalhe a
                        // mais: o `csel` lê o NZCV, não o bit em X4 — então
                        // é preciso refletir o bit no Z (`cmp w4,#0`:
                        // Z=1 sse bit==0) e selecionar por EQ (bit==0) ou
                        // NE (bit==1) conforme `when_one`. Sem o `cmp`, o
                        // `csel` testava o NZCV obsoleto do bloco (cmovne
                        // com ZF=1 movia mesmo assim — teste diferencial).
                        // O NZCV é descartável aqui: `arm` é None, logo
                        // nenhum flag-setter deste bloco deixou NZCV vivo
                        // que o epílogo ou um consumidor posterior lesse
                        // (o epílogo commita pelos metadados; consumidores
                        // posteriores re-leem o slot 9 ou restabelecem o
                        // NZCV no setter seguinte).
                        let when_one = match fcomi {
                            Some(w) => w,
                            None => {
                                let w = emit_eflags_cond_bit(&mut asm, *cond);
                                entry_eflags = true;
                                w
                            }
                        };
                        asm.cmp_imm_w(X4, 0);
                        let c = if when_one {
                            crate::aarch64::cond::NE
                        } else {
                            crate::aarch64::cond::EQ
                        };
                        asm.csel_w(rd, rs, rd, c);
                    }
                }
                store_op(&mut asm, dst, rd, regalloc);
                pos += n as usize;
                count += 1;
                if regalloc {
                    alloc_dirty |= insn_alloc_dst(&insn);
                }
                continue;
            }
            // `jecxz rel8`: salta se ECX == 0. O `CMP` do host só decide
            // ESTE salto (o x86 não mexe nas flags): o NZCV morre aqui,
            // mas o slot 9 (EFLAGS) continua válido para os próximos.
            Insn::Jecxz { rel, addr16 } => {
                if *addr16 {
                    // 67 E3 testa CX, não ECX: sem tradução nativa —
                    // termina o bloco e o interpretador executa.
                    break;
                }
                let target = (next_eip as i32).wrapping_add(*rel) as u32;
                if target == start_eip && count == 0 {
                    break;
                }
                // ECX via load_op: com regalloc o valor vivo está em X20
                // (o slot 1 está stale se ECX foi escrito neste bloco).
                let ecx = load_op(&mut asm, &Operand::Reg32(1), X3, regalloc);
                asm.mov_imm_w(X4, 0);
                asm.cmp_reg_w(ecx, X4);
                let at = asm.len();
                asm.b_cond(crate::aarch64::cond::EQ, 0);
                pos += n as usize;
                count += 1;
                jcc_stubs.push((at, target, count, pack_memcnt_all(&asm.mem_mix)));
                last_flag = None;
                continue;
            }
            // `idiv r/m` (F6/F7 /7): sem tocar em flags. Divisor zero
            // e overflow de quociente (#DE, ACHADO-002) desviam p/ o
            // stub de saida (EIP = inicio do idiv, contagem = insns
            // anteriores) e o interpretador levanta o #DE la — nenhum
            // registrador guest foi escrito antes dos desvios.
            Insn::Idiv(src) => {
                if is_mem(src) {
                    emit_fault_guard(&mut asm, pos as u32, count, alloc_dirty, regalloc);
                    touches_mem = true;
                }
                for br in emit_idiv(&mut asm, src, regalloc) {
                    jcc_stubs.push((
                        br,
                        start_eip.wrapping_add(pos as u32),
                        count,
                        pack_memcnt_all(&asm.mem_mix),
                    ));
                }
                pos += n as usize;
                count += 1;
                if regalloc {
                    alloc_dirty |= insn_alloc_dst(&insn);
                }
                continue;
            }
            Insn::Mul(src) => {
                if is_mem(src) {
                    emit_fault_guard(&mut asm, pos as u32, count, alloc_dirty, regalloc);
                    touches_mem = true;
                }
                emit_mul(&mut asm, src, regalloc, meta_dead);
                pos += n as usize;
                count += 1;
                if regalloc {
                    alloc_dirty |= insn_alloc_dst(&insn);
                }
                continue;
            }
            Insn::Imul {
                dst: None,
                src,
                imm: None,
            } => {
                if is_mem(src) {
                    emit_fault_guard(&mut asm, pos as u32, count, alloc_dirty, regalloc);
                    touches_mem = true;
                }
                emit_imul1(&mut asm, src, regalloc, meta_dead);
                pos += n as usize;
                count += 1;
                if regalloc {
                    alloc_dirty |= insn_alloc_dst(&insn);
                }
                continue;
            }
            Insn::Div(src) => {
                if is_mem(src) {
                    emit_fault_guard(&mut asm, pos as u32, count, alloc_dirty, regalloc);
                    touches_mem = true;
                }
                for br in emit_div(&mut asm, src, regalloc) {
                    jcc_stubs.push((
                        br,
                        start_eip.wrapping_add(pos as u32),
                        count,
                        pack_memcnt_all(&asm.mem_mix),
                    ));
                }
                // Os checks de overflow nao tocam o NZCV (LSR/CBNZ/EOR),
                // mas zerar e conservador (comportamento anterior).
                last_flag = None;
                pos += n as usize;
                count += 1;
                if regalloc {
                    alloc_dirty |= insn_alloc_dst(&insn);
                }
                continue;
            }
            _ => {}
        }
        if !supported(&insn, has_fpu) {
            break;
        }
        // `inc`/`dec` preservam o CF e `imul` preserva SF/ZF/AF/PF: a
        // conversão de saída (`flags_to_x86`) reconstrói os bits preservados
        // a partir das flags de ENTRADA do bloco — errado se um setter
        // anterior já mexeu nelas (divergência real em 0x4decf3: `add
        // $0xc,%esp` seguido de `imul` devolvia PF/AF errados). Em vez de
        // terminar o bloco aqui (um despacho extra por `imul`/`inc` — hot
        // path de matemática do jogo), COMMITA as flags correntes no slot 9
        // e segue no mesmo bloco: a conversão parte do slot já correto.
        // Só kinds com NZCV fiel são commitáveis; shift/comis/imul mantêm o
        // término antigo. `imul` após `imul` segue sem commit (o primeiro
        // não muda SF/ZF/AF/PF).
        let needs_commit = count > 0
            && sets_flags
            && (matches!(insn, Insn::Inc(_) | Insn::Dec(_))
                || (matches!(insn, Insn::Imul { .. }) && last_flag_kind != Some(KIND_IMUL)));
        if needs_commit {
            match last_flag_kind {
                // O commit lê o NZCV vivo (`mrs`): se ele morreu desde o
                // setter (transcendental via libm, `fcom`, `imul`, shift),
                // commitar leria as flags da libm/do `FCMP` — termina o
                // bloco e o interpretador executa o `imul`/`inc` com as
                // flags certas (o epílogo commita pelos metadados).
                Some(k) if committable_kind(k) && last_flag.is_some() => {
                    emit_flag_commit(&mut asm, k);
                }
                _ => break,
            }
        }
        // `pushf` lê o EFLAGS do slot 9: se um flag-setter já rodou neste
        // bloco, o valor vivo está no NZCV (não no slot) — commita antes;
        // se o NZCV morreu, termina o bloco e o interpretador executa o
        // `pushf` (mesmo padrão do `needs_commit` acima).
        if matches!(insn, Insn::Pushf(_)) && sets_flags {
            match last_flag_kind {
                Some(k) if committable_kind(k) && last_flag.is_some() => {
                    emit_flag_commit(&mut asm, k);
                }
                _ => break,
            }
        }
        // `lahf` lê o EFLAGS do slot 9: mesmo guarda do `pushf` — se um
        // flag-setter já rodou neste bloco e o NZCV morreu (ex.: `fcomi`,
        // que destrói o NZCV no `FCMP`), termina o bloco e o interpretador
        // executa o `lahf` com as flags commitadas no fim do bloco. Sem
        // isto, o `lahf` leria o slot 9 obsoleto (o mesmo buraco existia
        // para `add; lahf` — o guarda o fecha de brinde, ver o teste
        // diferencial `lahf_apos_add`).
        if matches!(insn, Insn::Lahf) && sets_flags {
            match last_flag_kind {
                Some(k) if committable_kind(k) && last_flag.is_some() => {
                    emit_flag_commit(&mut asm, k);
                }
                _ => break,
            }
        }
        // `fcomi`/`fucomi` PRESERVA SF/AF: o `flags_to_x86` do fim da
        // cadeia os tira do slot 9 — se um flag-setter já rodou neste
        // bloco, o slot 9 está obsoleto (o setter não o escreveu). Mesmo
        // guarda do `pushf`/`lahf`: commita quando dá, senão termina o
        // bloco e o interpretador executa o `fcomi` com as flags certas.
        // (Entre blocos encadeados vale a mesma limitação pré-existente do
        // `sahf` — flags só sincronizam no fim da cadeia.)
        if matches!(insn, Insn::X87(X87::CompareInt { .. })) && sets_flags {
            match last_flag_kind {
                Some(k) if committable_kind(k) && last_flag.is_some() => {
                    emit_flag_commit(&mut asm, k);
                }
                _ => break,
            }
        }
        // `bt*`/`bsf`/`bsr` PRESERVAM as outras flags: mesmo guarda
        // do `fcomi` acima (commita o setter anterior no slot 9 ou
        // termina o bloco).
        if matches!(insn, Insn::BitTest { .. } | Insn::BitScan { .. }) && sets_flags {
            match last_flag_kind {
                Some(k) if committable_kind(k) && last_flag.is_some() => {
                    emit_flag_commit(&mut asm, k);
                }
                _ => break,
            }
        }
        if matches!(insn, Insn::X87(_) | Insn::Emms) && !x87_flag_written {
            // Marca a cadeia como tocante de FPU já no primeiro insn x87
            // (um fault posterior neste bloco precisa copiar os slots de
            // volta — ver W_CHAIN_X87).
            emit_chain_flag_or(&mut asm, 1);
            x87_flag_written = true;
        }
        if matches!(insn, Insn::Sse(_)) && !sse_flag_written {
            // Idem p/ SSE: marca o bit 1 (cópia de volta dos XMM/MMX).
            emit_chain_flag_or(&mut asm, 2);
            sse_flag_written = true;
        }
        emit_insn(
            &mut asm,
            &insn,
            pos as u32,
            count,
            regalloc,
            alloc_dirty,
            meta_dead,
        );
        if regalloc {
            alloc_dirty |= insn_alloc_dst(&insn);
        }
        if matches!(insn, Insn::X87(_) | Insn::Emms) {
            has_x87 = true;
        }
        // `sahf`/`lahf`/`pushf` leem/gravam o slot 9: em cadeia ele guarda
        // as flags de entrada da cadeia (obsoleto) — o bloco não pode ser
        // alvo de encadeamento (mesma recusa dos `jcc` por EFLAGS de
        // entrada). O `popf` ESCREVE o slot 9 a partir da pilha (valor
        // computado em runtime), então não precisa disto.
        if matches!(insn, Insn::Sahf | Insn::Lahf | Insn::Pushf(_)) {
            entry_eflags = true;
        }
        // `rol/ror` imediato com contagem efetiva 0 é no-op de flags
        // (o emissor não escreve meta): não trocar
        // `last_flag_kind`/`eflags_live`/`first_flag_kind`, senão um
        // `jcc` seguinte materializaria o `W_RES` obsoleto do setter
        // anterior como se fosse o resultado do rol (rodada 2).
        let rol_ror_imm0 = matches!(
            &insn,
            Insn::Rol { count: ShiftCount::Imm(v), .. }
                | Insn::Ror { count: ShiftCount::Imm(v), .. }
                if (*v as u32) & 31 == 0
        );
        if sets_flags_insn(&insn) && !rol_ror_imm0 {
            sets_flags = true;
            // O NZCV passou a ser a fonte das flags: o slot 9 (EFLAGS de
            // entrada) está obsoleto para os `jcc` seguintes deste bloco.
            eflags_live = false;
            last_flag_kind = Some(flag_kind(&insn));
            last_flag_size = flag_op_size(&insn);
            if first_flag_kind.is_none() {
                first_flag_kind = last_flag_kind;
            }
        }
        // Atualiza o rastreio de flags vivas em `NZCV`. `mov`/`push`/`pop`/`lea`
        // não mexem em flags (nem no x86 nem no ARM), então preservam o estado.
        // Só as formas de 32 bits mantêm o NZCV vivo: nas de 8/16 bits o
        // `adds`/`subs` de 32 bits sobre o byte/word zero-extended não
        // produz o NZCV do operando (N é o bit 31, C/V são do 32 bits) —
        // o `jcc` seguinte lê os metadados (ver 2.2).
        match &insn {
            Insn::Add { .. } | Insn::Adc { .. } => last_flag = Some(FlagOp::Add),
            Insn::Sbb { .. } => last_flag = Some(FlagOp::Sub),
            Insn::Sub { .. } | Insn::Cmp { .. } => last_flag = Some(FlagOp::Sub),
            Insn::And { .. } | Insn::Test { .. } => last_flag = Some(FlagOp::Logic),
            // `or`/`xor`: o AArch64 não tem `ORRS`/`EORS` de registrador
            // deslocado; o emissor completa com `ANDS tmp, res, res`, que
            // deixa NZCV = N/Z do resultado, C=V=0 — exatamente a semântica
            // x86 das lógicas. O NZCV fica vivo como `Logic`.
            // `neg`: `SUBS` a partir de 0 — o mapeamento `Sub` vale inteiro.
            // `inc`/`dec`: N/Z/V do `ADDS`/`SUBS` valem; o C não (o x86
            // preserva o CF) — condições com CF caem no `None` do `arm_cond`.
            Insn::Or { .. } | Insn::Xor { .. } => last_flag = Some(FlagOp::Logic),
            Insn::Neg(_) => last_flag = Some(FlagOp::Sub),
            Insn::Inc(_) | Insn::Dec(_) => last_flag = Some(FlagOp::IncDec),
            // `sahf` reescreve o slot 9 (EFLAGS) no código gerado, mas o
            // NZCV fica obsoleto (o slot continua sendo a fonte válida).
            // O kind vira `KIND_SAHF` (não `None`): a emissão grava os
            // metadados e o `flags_to_x86` do fim do bloco precisa deles
            // — sem isto, um flag-setter anterior (ex.: o `cmpw` do `sin`
            // do CRT) seria reconstruído por cima do slot 9 e um `jp`
            // seguinte leria PF=1 (Antz 500M: 265 draws em vez de 266).
            // `last_flag` continua `None` (sem mapeamento NZCV) e o size
            // `None` (o `materialize_jcc` exige os dois e nunca vê este
            // kind — o `entry_eflags` do `sahf` já o bloqueia antes).
            Insn::Sahf => {
                last_flag = None;
                last_flag_kind = Some(KIND_SAHF);
                last_flag_size = None;
            }
            // `popf` reescreve o slot 9 (EFLAGS) a partir da pilha; o
            // NZCV fica obsoleto (o slot continua sendo a fonte válida).
            // Mesmo padrão do `sahf`: kind `KIND_POPF`, `last_flag` None,
            // size None (o `materialize_jcc` exige os dois e nunca vê este
            // kind — o `jcc` seguinte usa o caminho do slot 9).
            Insn::Popf(_) => {
                last_flag = None;
                last_flag_kind = Some(KIND_POPF);
                last_flag_size = None;
            }
            // `shl $1` usa `ADDS x,x`: as flags são exatamente as de uma soma,
            // então o NZCV fica vivo com o mapeamento Add. Os outros shifts
            // usam LSL/LSR/ASR (sem `S`) e zeram o rastreio — exceto com
            // contagem 0, que não toca nas flags e preserva o estado.
            Insn::Shl { count, .. } => {
                let n = match count {
                    ShiftCount::One => 1,
                    ShiftCount::Imm(v) => (*v as u32) & 31,
                    ShiftCount::Cl => 32, // runtime: zera o rastreio (LSLV nao seta NZCV)
                };
                if n == 1 {
                    last_flag = Some(FlagOp::Add);
                } else if n != 0 {
                    last_flag = None;
                }
            }
            Insn::Shr { count, .. } | Insn::Sar { count, .. } => {
                let n = match count {
                    ShiftCount::One => 1,
                    ShiftCount::Imm(v) => (*v as u32) & 31,
                    ShiftCount::Cl => 32, // runtime: zera o rastreio (LSLV nao seta NZCV)
                };
                if n != 0 {
                    last_flag = None;
                }
            }
            // `imul` usa `MUL` (sem `S`): NZCV fica obsoleto.
            Insn::Imul { .. } => last_flag = None,
            // `rol/ror/bt/bsf`: NZCV não reflete as flags (meta em
            // W_RES); contagem imediata 0 preserva tudo.
            Insn::Rol { count, .. } | Insn::Ror { count, .. } => {
                let n = match count {
                    ShiftCount::One => 1,
                    ShiftCount::Imm(v) => (*v as u32) & 31,
                    ShiftCount::Cl => 32,
                };
                if n != 0 {
                    last_flag = None;
                }
            }
            Insn::BitTest { .. } | Insn::BitScan { .. } => last_flag = None,
            // x87 que compara (`fcom`/`fcomp`/`fucom`/`ftst`/`fxam`) usa
            // `FCMP` e destrói o NZCV — um `jcc` seguinte não pode usar as
            // flags do bloco. As outras x87 não tocam em NZCV.
            Insn::X87(x) if x87_uses_fcmp(x) => last_flag = None,
            // Transcendentais via libm (`emit_libm_call`): a chamada
            // destrói o NZCV (a libm usa `ADDS`/`SUBS`/`CMP` livremente)
            // — um `jcc` seguinte tem que usar os metadados (2.2) ou o
            // slot 9, nunca o NZCV. Sem isto, `add; fsin; jcc` decidia
            // com as flags da libm e a trajetória divergia (Antz 500M:
            // draws 266→265, `fprem1` 0→2048).
            Insn::X87(x) if x87_calls_libm(x) => last_flag = None,
            // SSE escalar que usa `FCMP` destrói o NZCV do mesmo jeito.
            // As formas packed e as demais não tocam em NZCV (o ramo de
            // arredondamento do MXCSR usa `CBZ`, que não mexe em flags).
            Insn::Sse(s) if sse_uses_fcmp(s) => last_flag = None,
            _ => {}
        }
        let touch = insn_touches_mem(&insn);
        if insn_writes_mem(&insn) {
            writes_mem = true;
        }
        if touch {
            touches_mem = true;
        }
        pos += n as usize;
        count += 1;
        // Precise resume (§2 do design): uma escrita no meio do bloco já
        // aconteceu exatamente uma vez e nunca é reexecutada, então o antigo
        // motivo para encerrar o bloco (idempotência) não existe mais.
        //
        // Exceção — auto-patch com fall-through: se a escrita mira um
        // endereço absoluto dentro da página do próprio bloco (ou da próxima,
        // pois o bloco pode atravessá-la), as instruções seguintes no mesmo
        // bloco executariam os bytes VELHOS já traduzidos. O auto-patch real
        // do jogo passa por `call`/`jmp` (que encerram o bloco e revalidam a
        // época da página no próximo `try_run`), mas este teste estático
        // cobre o padrão absoluto a custo zero em tempo de execução. Escritas
        // por registrador/indiretas no código permanecem um risco residual
        // documentado no design.
        if writes_absolute_to_block_page(&insn, start_eip) {
            break;
        }
    }

    if count == 0 {
        return Err(BlockError::Empty);
    }

    let end_eip = final_eip.unwrap_or_else(|| start_eip.wrapping_add(pos as u32));
    // Epílogo: o EIP final NÃO é mais gravado aqui — o caminho remendado
    // (o quente) pulava o store à toa em todo salto. Ele vai ao slot 8 só
    // nas saídas: no RET do `emit_chain` (volta ao despachante) e no SETUP
    // (o resolvedor lê o alvo). Em saídas dinâmicas o slot 8 já foi
    // gravado pelos braços call/ret. O EIP de retomada de fault vem do
    // registro de faixas de bloco pelo PC (ver `jit.rs`).
    // Contagem no registrador X23 (zerado por despacho), descarregada no
    // slot 14 a cada bloco p/ o caminho de fault (`covered`).
    asm.add_imm_w(X_COUNT, X_COUNT, count);
    // Contador dinâmico de acessos (`EMU_MEMCNT`, ver `W_MEMCNT`):
    // mix geral + totais absolutos + faixas (perf3 LABS) + LNEG/LPOS_NO
    // FOLD/FAR + movzx/movsx (perf4 LNEG).
    let (
        memcnt_packed,
        memcnt_abs,
        memcnt_rng,
        memcnt_r4,
        memcnt_lneg_fold,
        memcnt_lneg_far,
        memcnt_zx,
    ) = pack_memcnt_all(&asm.mem_mix);
    emit_memcnt_add(&mut asm, memcnt_packed);
    emit_memcnt_add_at(&mut asm, memcnt_abs, W_MEMCNT_ABS);
    emit_memcnt_add_at(&mut asm, memcnt_rng, W_MEMCNT_ABS_RNG);
    emit_memcnt_add_at(&mut asm, memcnt_r4, W_MEMCNT_ABS_R4);
    emit_memcnt_add_at(&mut asm, memcnt_lneg_fold, W_MEMCNT_LNEG_FOLD);
    emit_memcnt_add_at(&mut asm, memcnt_lneg_far, W_MEMCNT_LNEG_FAR);
    emit_memcnt_add_at(&mut asm, memcnt_zx, W_MEMCNT_ZX);
    // Flag pegajoso de escrita na memória (ver `W_CHAIN_WROTE_MEM`): se
    // este bloco escreveu, marca 1 — o próximo bloco da cadeia não limpa.
    if writes_mem {
        asm.mov_imm_w(X10, 1);
        asm.str_w(X10, X0, W_CHAIN_WROTE_MEM * 4);
    }
    if has_x87 {
        emit_chain_flag_or(&mut asm, 1);
    }
    if dynamic_eip {
        // Saída dinâmica (`ret`/`jmp [mem]`/`call [mem]`): encadeia pela
        // MESMA via do resolvedor (ele lê o alvo do slot 8), mas sem
        // remendar `bl→b` — o marcador no slot 45 avisa o resolvedor.
        asm.mov_imm_w(X10, 1);
        asm.str_w(X10, X0, W_DYN_EXIT * 4);
    }
    // Saída direta (`jmp`/`call`/`fall-through`) ou dinâmica marcada:
    // encadeia para o próximo bloco sem voltar ao despachante (o LIMIT de
    // instruções da cadeia devolve ao despachante periodicamente).
    emit_chain(
        &mut asm,
        &mut chain_links,
        if regalloc { alloc_dirty } else { 0 },
        regalloc,
        if dynamic_eip { None } else { Some(end_eip) },
    );

    // Stubs dos `jcc` tomados: gravam o EIP-alvo e retornam. Os desvios
    // condicionais emitidos no corpo são preenchidos para pular para cá.
    for (
        branch_pos,
        target,
        executed,
        (
            memcnt_packed,
            memcnt_abs,
            memcnt_rng,
            memcnt_r4,
            memcnt_lneg_fold,
            memcnt_lneg_far,
            memcnt_zx,
        ),
    ) in jcc_stubs
    {
        let stub = asm.len();
        // Só as instruções até este `jcc` executaram (soma ao contador
        // X23 da cadeia, como no epílogo, e descarrega no slot 14).
        asm.add_imm_w(X_COUNT, X_COUNT, executed);
        // Idem p/ o contador de acessos (`EMU_MEMCNT`): o snapshot é o do
        // prefixo até o `jcc`, não o do bloco inteiro.
        emit_memcnt_add(&mut asm, memcnt_packed);
        emit_memcnt_add_at(&mut asm, memcnt_abs, W_MEMCNT_ABS);
        emit_memcnt_add_at(&mut asm, memcnt_rng, W_MEMCNT_ABS_RNG);
        emit_memcnt_add_at(&mut asm, memcnt_r4, W_MEMCNT_ABS_R4);
        emit_memcnt_add_at(&mut asm, memcnt_lneg_fold, W_MEMCNT_LNEG_FOLD);
        emit_memcnt_add_at(&mut asm, memcnt_lneg_far, W_MEMCNT_LNEG_FAR);
        emit_memcnt_add_at(&mut asm, memcnt_zx, W_MEMCNT_ZX);
        // Idem ao epílogo: as instruções até o `jcc` podem ter escrito.
        if writes_mem {
            asm.mov_imm_w(X10, 1);
            asm.str_w(X10, X0, W_CHAIN_WROTE_MEM * 4);
        }
        if has_x87 {
            emit_chain_flag_or(&mut asm, 1);
        }
        asm.mov_imm_w(X10, target);
        asm.str_w(X10, X0, 8 * 4);
        // O alvo do `jcc` é direto: encadeia (a aresta de volta de um loop
        // é quase sempre um `jcc` tomado).
        // O stub já gravou o alvo no slot 8: RET/SETUP não regravam EIP.
        emit_chain(
            &mut asm,
            &mut chain_links,
            if regalloc { alloc_dirty } else { 0 },
            regalloc,
            None,
        );
        asm.patch_bcond(branch_pos, stub);
    }

    Ok(Block {
        code: asm.code,
        x86_len: pos as u32,
        insn_count: count,
        writes_mem,
        touches_mem,
        sets_flags,
        last_flag_kind: last_flag_kind.unwrap_or(0),
        first_flag_kind: first_flag_kind.unwrap_or(0),
        has_x87,
        has_sse,
        entry_eflags,
        chain_offset,
        regalloc,
        chain_links,
        mem_mix: asm.mem_mix,
        labs_addrs: asm.labs_addrs,
        fault_sites: asm.fault_sites,
    })
}

/// Operação de string para o emissor de loop (`movs`/`stos`/`lods`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum StrOp {
    Movs,
    Stos,
    Lods,
    Scas,
    Cmps,
}

/// Comparação de SCAS/CMPS: diff em X13 (sem flags; X11 é o contador
/// ECX do laço e X7 o endereço de EDI — nenhum dos dois pode ser
/// reutilizado aqui), meta KIND_SUB por tamanho e `CMP a,b` por
/// último — o ZF do CMP decide o laço REP (REPE/REPNE); as flags
/// finais saem da meta na saída do bloco. `a`/`b` já carregados.
fn emit_string_cmp_meta(asm: &mut Asm, a: u32, b: u32, size: u32) {
    asm.sub_reg_w(X13, a, b);
    asm.str_w(a, X0, W_OPA * 4);
    asm.str_w(b, X0, W_OPB * 4);
    asm.str_w(X13, X0, W_RES * 4);
    let kind = match size {
        1 => KIND_SUB8,
        2 => KIND_SUB16,
        _ => KIND_SUB,
    };
    asm.mov_imm_w(X10, kind);
    asm.str_w(X10, X0, W_KIND * 4);
    store_flag_size(asm, size);
    asm.cmp_reg_w(a, b);
}

/// Corpo de UMA iteração da string op (sem o controle de contagem):
/// transfere `size` bytes e avança ESI/EDI, gravando os três registradores
/// de volta nos slots a cada iteração — um fault no meio do REP retoma no
/// interpretador exatamente do elemento que faltou (como no passo único do
/// interpretador, que roda o REP inteiro num `step`).
/// Registradores: X3 = ESI convidado, X4 = EDI convidado, X5 = base+ESI,
/// X7 = base+EDI, X_VAL = valor. Nenhuma forma com `S`: as flags do guest
/// não são tocadas (o DF vem do slot 9, atualizado por `cld`/`std`).
fn emit_string_body(asm: &mut Asm, op: StrOp, size: u32, backward: bool) {
    asm.ldr_w(X3, X0, 6 * 4); // esi
    asm.ldr_w(X4, X0, 7 * 4); // edi
    asm.add_x_xtw(X5, X1, X3);
    asm.add_x_xtw(X7, X1, X4);
    match op {
        StrOp::Movs => {
            match size {
                1 => asm.ldrb_w(X_VAL, X5, 0),
                2 => asm.ldrh_w(X_VAL, X5, 0),
                _ => asm.ldr_w(X_VAL, X5, 0),
            }
            match size {
                1 => asm.strb_w(X_VAL, X7, 0),
                2 => asm.strh_w(X_VAL, X7, 0),
                _ => asm.str_w(X_VAL, X7, 0),
            }
            emit_smc_bump(asm, X4, size);
        }
        StrOp::Stos => {
            asm.ldr_w(X_VAL, X0, 0); // eax (o store mascara por tamanho)
            match size {
                1 => asm.strb_w(X_VAL, X7, 0),
                2 => asm.strh_w(X_VAL, X7, 0),
                _ => asm.str_w(X_VAL, X7, 0),
            }
            emit_smc_bump(asm, X4, size);
        }
        StrOp::Scas => {
            // a = EAX mascarado (X12; X7 e o endereco de EDI aqui);
            // b = [EDI] (X_VAL).
            asm.ldr_w(X12, X0, 0);
            if size == 1 {
                asm.mov_imm_w(X10, 0xFF);
                asm.and_reg_w(X12, X12, X10);
            } else if size == 2 {
                asm.mov_imm_w(X10, 0xFFFF);
                asm.and_reg_w(X12, X12, X10);
            }
            match size {
                1 => asm.ldrb_w(X_VAL, X7, 0),
                2 => asm.ldrh_w(X_VAL, X7, 0),
                _ => asm.ldr_w(X_VAL, X7, 0),
            }
            emit_string_cmp_meta(asm, X12, X_VAL, size);
        }
        StrOp::Cmps => {
            // a = [ESI] (X12); b = [EDI] (X_VAL).
            match size {
                1 => asm.ldrb_w(X12, X5, 0),
                2 => asm.ldrh_w(X12, X5, 0),
                _ => asm.ldr_w(X12, X5, 0),
            }
            match size {
                1 => asm.ldrb_w(X_VAL, X7, 0),
                2 => asm.ldrh_w(X_VAL, X7, 0),
                _ => asm.ldr_w(X_VAL, X7, 0),
            }
            emit_string_cmp_meta(asm, X12, X_VAL, size);
        }
        StrOp::Lods => {
            match size {
                1 => asm.ldrb_w(X_VAL, X5, 0),
                2 => asm.ldrh_w(X_VAL, X5, 0),
                _ => asm.ldr_w(X_VAL, X5, 0),
            }
            if size == 4 {
                asm.str_w(X_VAL, X0, 0);
            } else {
                let mask: u32 = if size == 1 { 0xFF } else { 0xFFFF };
                asm.ldr_w(X_VAL2, X0, 0);
                asm.mov_imm_w(X10, mask);
                asm.bic_reg_w(X_VAL2, X_VAL2, X10);
                asm.and_reg_w(X_VAL, X_VAL, X10);
                asm.orr_reg_w(X_VAL2, X_VAL2, X_VAL);
                asm.str_w(X_VAL2, X0, 0);
            }
        }
    }
    // Avanço dos ponteiros como no interpretador: `movs` avança os dois,
    // `stos` só o EDI, `lods` só o ESI (avançar os dois corrompia o ponteiro
    // da struct do jogo após um `rep stosl` — fault em 0x4fe450 no Antz).
    let step = |asm: &mut Asm, reg: u32, backward: bool| {
        if backward {
            asm.sub_imm_w(reg, reg, size);
        } else {
            asm.add_imm_w(reg, reg, size);
        }
    };
    match op {
        StrOp::Movs => {
            step(asm, X3, backward);
            step(asm, X4, backward);
            asm.str_w(X3, X0, 6 * 4);
            asm.str_w(X4, X0, 7 * 4);
        }
        StrOp::Stos => {
            step(asm, X4, backward);
            asm.str_w(X4, X0, 7 * 4);
        }
        StrOp::Lods => {
            step(asm, X3, backward);
            asm.str_w(X3, X0, 6 * 4);
        }
        StrOp::Scas => {
            step(asm, X4, backward);
            asm.str_w(X4, X0, 7 * 4);
        }
        StrOp::Cmps => {
            step(asm, X3, backward);
            step(asm, X4, backward);
            asm.str_w(X3, X0, 6 * 4);
            asm.str_w(X4, X0, 7 * 4);
        }
    }
}

/// Laço de uma direção (ou corpo único, se `!rep`): testa ECX no topo
/// (só REP), corpo, decrementa ECX gravando no slot, volta ao topo.
fn emit_string_loop(
    asm: &mut Asm,
    op: StrOp,
    size: u32,
    rep: u8,
    backward: bool,
    exits: &mut Vec<usize>,
) {
    let loop_top = asm.len();
    if rep != 0 {
        asm.ldr_w(X11, X0, 1 * 4); // ecx
        let exit = asm.len();
        asm.cbz_w(X11, 0);
        exits.push(exit);
    }
    emit_string_body(asm, op, size, backward);
    if rep != 0 {
        asm.sub_imm_w(X11, X11, 1);
        asm.str_w(X11, X0, 1 * 4);
        if matches!(op, StrOp::Scas | StrOp::Cmps) {
            // ECX==0 sai (CBZ nao mexe no NZCV do CMP); senao o ZF do
            // CMP do corpo decide: REPE (F3) continua com ZF=1,
            // REPNE (F2) com ZF=0 — como no interpretador.
            let exit0 = asm.len();
            asm.cbz_w(X11, 0);
            exits.push(exit0);
            let cond = if rep == 0xF3 {
                crate::aarch64::cond::EQ
            } else {
                crate::aarch64::cond::NE
            };
            let off = loop_top as i32 - asm.len() as i32;
            asm.b_cond(cond, off);
        } else {
            let off = loop_top as i32 - asm.len() as i32;
            asm.b(off);
        }
    }
}

/// String op completa com o DF lido do slot 9 em tempo de execução:
/// bifurca para o laço backward (DF=1) ou forward (DF=0). Os `CBZ` de
/// saída e o `B` final são remendados para depois dos laços.
fn emit_string_op(asm: &mut Asm, op: StrOp, size: u32, rep: u8) {
    asm.ea_invalidate_all();
    asm.ldr_w(X3, X0, 9 * 4);
    asm.ubfm_w(X4, X3, 10, 10); // DF = bit 10 de EFLAGS
    let fwd_branch = asm.len();
    asm.cbz_w(X4, 0); // DF=0 → forward (remendado abaixo)
    let mut exits: Vec<usize> = Vec::new();
    emit_string_loop(asm, op, size, rep, true, &mut exits);
    let done_branch = asm.len();
    asm.b(0); // → done (remendado no fim)
    let fwd_pos = asm.len();
    asm.patch_bcond(fwd_branch, fwd_pos);
    emit_string_loop(asm, op, size, rep, false, &mut exits);
    let done_pos = asm.len();
    for p in exits {
        asm.patch_bcond(p, done_pos);
    }
    asm.patch_branch(done_branch, done_pos);
}

/// Kind pode ter as flags materializadas no slot 9 pelo `emit_flag_commit`
/// (NZCV fiel ao último setter): add/sub/lógica/adc/sbb/inc/dec em qualquer
/// tamanho. Shift (NZCV destruído salvo `shl $1`), comis e imul ficam fora —
/// nesses casos o bloco termina antes do `imul`/`inc`/`dec`, como antes.
fn committable_kind(k: u32) -> bool {
    matches!(
        k,
        KIND_ADD
            | KIND_ADD8
            | KIND_ADD16
            | KIND_SUB
            | KIND_SUB8
            | KIND_SUB16
            | KIND_LOGIC
            | KIND_LOGIC8
            | KIND_LOGIC16
            | KIND_ADC
            | KIND_ADC8
            | KIND_ADC16
            | KIND_SBB
            | KIND_SBB8
            | KIND_SBB16
            | KIND_INC
            | KIND_INC8
            | KIND_INC16
            | KIND_DEC
            | KIND_DEC8
            | KIND_DEC16
    )
}

/// Materializa as flags correntes (do último setter completo, com NZCV
/// vivo) no slot 9 (EFLAGS), para um `imul`/`inc`/`dec` seguinte preservar
/// os bits certos na conversão de saída. Não toca no NZCV nem nos
/// metadados (W_KIND/W_OPA/W_OPB/W_RES continuam do setter anterior até o
/// `imul`/`inc` sobrescrever o kind). Só registradores de rascunho mortos
/// entre instruções.
fn emit_flag_commit(asm: &mut Asm, kind: u32) {
    let is_logic = matches!(kind, KIND_LOGIC | KIND_LOGIC8 | KIND_LOGIC16);
    let is_incdec = matches!(
        kind,
        KIND_INC | KIND_INC8 | KIND_INC16 | KIND_DEC | KIND_DEC8 | KIND_DEC16
    );
    let is_sub = matches!(
        kind,
        KIND_SUB | KIND_SUB8 | KIND_SUB16 | KIND_SBB | KIND_SBB8 | KIND_SBB16
    );
    let is_adc_sbb = matches!(
        kind,
        KIND_ADC | KIND_ADC8 | KIND_ADC16 | KIND_SBB | KIND_SBB8 | KIND_SBB16
    );
    asm.mrs_nzcv_to_x12();
    asm.ldr_w(X10, X0, 9 * 4);
    if is_incdec {
        // CF preservado: é o bit 0 do slot 9 como está.
        asm.ubfm_w(X11, X10, 0, 0);
    }
    asm.mov_imm_w(X7, 0x8D5);
    asm.bic_reg_w(X10, X10, X7);
    // SF←N (31→7), ZF←Z (30→6), OF←V (28→11).
    for (nzbit, ebit) in [(31u32, 7u32), (30, 6), (28, 11)] {
        asm.ubfm_w(X7, X12, nzbit, nzbit);
        asm.lsl_imm_w(X7, X7, ebit);
        asm.orr_reg_w(X10, X10, X7);
    }
    // CF: lógica=0 (já limpo), inc/dec=slot9, sub/sbb=!C, add/adc=C.
    if is_logic {
    } else if is_incdec {
        asm.orr_reg_w(X10, X10, X11);
    } else if is_sub {
        asm.ubfm_w(X7, X12, 29, 29);
        asm.mov_imm_w(X11, 1);
        asm.eor_reg_w(X7, X7, X11);
        asm.orr_reg_w(X10, X10, X7);
    } else {
        asm.ubfm_w(X7, X12, 29, 29);
        asm.orr_reg_w(X10, X10, X7);
    }
    if !is_logic {
        // AF = ((opa ^ opb_eff ^ res) >> 4) & 1 → bit 4.
        asm.ldr_w(X11, X0, 11 * 4);
        asm.ldr_w(X7, X0, 12 * 4);
        if is_adc_sbb {
            asm.ldr_w(X3, X0, W_CF_IN * 4);
            asm.add_reg_w(X7, X7, X3);
        }
        asm.ldr_w(X_VAL, X0, 15 * 4);
        asm.eor_reg_w(X11, X11, X7);
        asm.eor_reg_w(X11, X11, X_VAL);
        asm.ubfm_w(X11, X11, 4, 4);
        asm.lsl_imm_w(X11, X11, 4);
        asm.orr_reg_w(X10, X10, X11);
    }
    // PF = paridade par do BYTE BAIXO de res → bit 2 (mascara antes do fold:
    // paridade de 32 bits daria o PF errado para resultados ≥ 256).
    asm.ldr_w(X11, X0, 15 * 4);
    asm.ubfm_w(X11, X11, 0, 7);
    asm.lsr_imm_w(X7, X11, 16);
    asm.eor_reg_w(X11, X11, X7);
    asm.lsr_imm_w(X7, X11, 8);
    asm.eor_reg_w(X11, X11, X7);
    asm.lsr_imm_w(X7, X11, 4);
    asm.eor_reg_w(X11, X11, X7);
    asm.lsr_imm_w(X7, X11, 2);
    asm.eor_reg_w(X11, X11, X7);
    asm.lsr_imm_w(X7, X11, 1);
    asm.eor_reg_w(X11, X11, X7);
    asm.ubfm_w(X11, X11, 0, 0);
    asm.mov_imm_w(X7, 1);
    asm.eor_reg_w(X11, X11, X7);
    asm.lsl_imm_w(X11, X11, 2);
    asm.orr_reg_w(X10, X10, X11);
    asm.str_w(X10, X0, 9 * 4);
}

/// Emite a sequência que desvia para o stub do `jcc` quando a condição
/// `cond` vale nos bits do slot 9 (EFLAGS de entrada). Devolve a posição do
/// `CBZ`/`CBNZ` final (para entrar em `jcc_stubs` e ser remendado ao stub).
///
/// Cada condição vira UM bit isolado em `X4` (via `UBFM`), combinado sem
/// desvios: condições de 1 bit direto; `Be`/`A` com `CF` deslocado para a
/// posição do `ZF` e `OR`; `L`/`Ge` com o `XOR` `SF^OF` alinhado por `>>4`;
/// `Le`/`G` combinando os dois. `X3`/`X4` são rascunho morto entre
/// instruções.
fn emit_eflags_jcc_branch(asm: &mut Asm, cond: Cond) -> usize {
    let when_one = emit_eflags_cond_bit(asm, cond);
    let at = asm.len();
    if when_one {
        asm.cbnz_w(X4, 0);
    } else {
        asm.cbz_w(X4, 0);
    }
    at
}

/// Emite o cálculo do bit de condição (0/1 isolado em `X4`) a partir dos
/// bits do slot 9 (EFLAGS de entrada). Devolve `true` se a condição vale
/// quando o bit é 1. Base do `emit_eflags_jcc_branch` e dos `setcc`/`cmov`
/// decididos pelo EFLAGS de entrada. Nenhuma fonte usa forma com `S`, então
/// o NZCV fica intacto.
fn emit_eflags_cond_bit(asm: &mut Asm, cond: Cond) -> bool {
    // Bits de EFLAGS: CF=0, PF=2, ZF=6, SF=7, OF=11.
    asm.ldr_w(X3, X0, 9 * 4);
    // (registrador com o valor, bit desejado, desvia-se quando o bit=1?)
    let (src, bit, when_one): (u32, u32, bool) = match cond {
        Cond::O => (X3, 11, true),
        Cond::No => (X3, 11, false),
        Cond::B => (X3, 0, true),
        Cond::Ae => (X3, 0, false),
        Cond::E => (X3, 6, true),
        Cond::Ne => (X3, 6, false),
        Cond::S => (X3, 7, true),
        Cond::Ns => (X3, 7, false),
        Cond::P => (X3, 2, true),
        Cond::Np => (X3, 2, false),
        Cond::Be | Cond::A => {
            // bit6 := ZF | CF  (CF deslocado da posição 0 para a 6)
            asm.lsl_imm_w(X4, X3, 6);
            asm.orr_reg_w(X4, X4, X3);
            (X4, 6, matches!(cond, Cond::Be))
        }
        Cond::L | Cond::Ge => {
            // bit7 := SF ^ OF  (OF deslocado da posição 11 para a 7)
            asm.lsr_imm_w(X4, X3, 4);
            asm.eor_reg_w(X4, X4, X3);
            (X4, 7, matches!(cond, Cond::L))
        }
        Cond::Le | Cond::G => {
            // bit6 := ZF | (SF ^ OF): `X3 ^ (X3>>4)` alinha OF na posição do
            // SF (bit7) e na do ZF... `>>1` traz SF^OF para a posição 6, e o
            // `OR` com o EFLAGS cru soma o ZF.
            asm.lsr_imm_w(X4, X3, 4);
            asm.eor_reg_w(X4, X4, X3);
            asm.lsr_imm_w(X4, X4, 1);
            asm.orr_reg_w(X4, X4, X3);
            (X4, 6, matches!(cond, Cond::Le))
        }
    };
    asm.ubfm_w(X4, src, bit, bit);
    when_one
}

/// Emite o cálculo do bit de condição (0/1 isolado em `X4`) a partir dos
/// bits `W_RES` deixados por um `fcomi`/`fucomi` (`KIND_FCOMI`: CF=bit 0,
/// ZF=bit 6, PF=OF=0). Devolve `Some(when_one)` com o mesmo contrato do
/// `emit_eflags_cond_bit`, ou `None` quando a condição depende de SF
/// (S/Ns/L/Ge/Le/G — o SF é preservado do EFLAGS de entrada e não está
/// em `W_RES`; o chamador quebra o bloco e o interpretador decide).
/// NÃO seta `entry_eflags`: o bit vem de `W_RES`, escrito neste bloco
/// pelo `fcomi` — seguro para encadeamento.
fn emit_fcomi_cond_bit(asm: &mut Asm, cond: Cond) -> Option<bool> {
    if matches!(
        cond,
        Cond::S | Cond::Ns | Cond::L | Cond::Ge | Cond::Le | Cond::G
    ) {
        return None;
    }
    asm.ldr_w(X3, X0, W_RES * 4);
    // Bits de `W_RES`: CF=0, PF=2, ZF=6, OF=11 (PF e OF são sempre 0).
    let (src, bit, when_one): (u32, u32, bool) = match cond {
        Cond::B => (X3, 0, true),
        Cond::Ae => (X3, 0, false),
        Cond::E => (X3, 6, true),
        Cond::Ne => (X3, 6, false),
        Cond::P => (X3, 2, true),
        Cond::Np => (X3, 2, false),
        Cond::O => (X3, 11, true),
        Cond::No => (X3, 11, false),
        Cond::Be | Cond::A => {
            // bit6 := ZF | CF (CF deslocado da posição 0 para a 6)
            asm.lsl_imm_w(X4, X3, 6);
            asm.orr_reg_w(X4, X4, X3);
            (X4, 6, matches!(cond, Cond::Be))
        }
        // SF-dependentes já retornaram `None` acima.
        Cond::S | Cond::Ns | Cond::L | Cond::Ge | Cond::Le | Cond::G => {
            unreachable!()
        }
    };
    asm.ubfm_w(X4, src, bit, bit);
    Some(when_one)
}

/// Bit de condição (0/1 em X4) após `bt*` (só CF) ou `bsf/bsr`
/// (só ZF), mesmo contrato do `emit_fcomi_cond_bit`.
fn emit_bt_bsf_cond_bit(asm: &mut Asm, cond: Cond, kind: u32) -> Option<bool> {
    let (bit, when_one) = match (kind, cond) {
        (KIND_BT, Cond::B) => (0, true),
        (KIND_BT, Cond::Ae) => (0, false),
        (KIND_BSF, Cond::E) => (6, true),
        (KIND_BSF, Cond::Ne) => (6, false),
        _ => return None,
    };
    asm.ldr_w(X3, X0, W_RES * 4);
    asm.ubfm_w(X4, X3, bit, bit);
    Some(when_one)
}

/// Tamanho do operando (1/2/4) da instrução que mexe em flags, ou `None`
/// quando o tamanho não é relevante para a materialização (`imul` de 2/3
/// operandos e `comis` ficam no interpretador — ver `materialize_jcc`).
fn flag_op_size(insn: &Insn) -> Option<u32> {
    match insn {
        Insn::Add { dst, .. }
        | Insn::Sub { dst, .. }
        | Insn::And { dst, .. }
        | Insn::Or { dst, .. }
        | Insn::Xor { dst, .. }
        | Insn::Cmp { dst, .. }
        | Insn::Test { dst, .. } => op_size(dst),
        Insn::Neg(op) | Insn::Inc(op) | Insn::Dec(op) => op_size(op),
        Insn::Shl { dst, .. } | Insn::Shr { dst, .. } | Insn::Sar { dst, .. } => op_size(dst),
        // `fcomi`/`fucomi`: não há operando inteiro, mas o `materialize_jcc`
        // exige um size — 4 é a sentinela (o braço `KIND_FCOMI` não usa o
        // shift; o COMIS faz o mesmo no array via `store_flag_size(4)`).
        Insn::X87(X87::CompareInt { .. }) => Some(4),
        Insn::BitTest { .. } | Insn::BitScan { .. } | Insn::Rol { .. } | Insn::Ror { .. } => {
            Some(4)
        }
        _ => None,
    }
}

/// Materializa o `NZCV` a partir dos metadados do último flag-setter do
/// bloco (fix 2.2) e devolve o código de condição ARM para o `jcc`.
///
/// O bloco é reto, então o último flag-setter antes do `jcc` em ordem de
/// programa é o que executou — seu emissor gravou `W_OPA`/`W_OPB`/`W_RES`,
/// `W_KIND` e `W_FLAG_SIZE` no array. A materialização restaura o `NZCV`
/// que a instrução ARM correspondente deixaria, e o mapeamento é o mesmo
/// `arm_cond` do caminho vivo:
///
/// * ADD: `adds` sobre `a`/`b` deixa C=CF e V=OF (mapeamento `Add`).
/// * SUB (incl. `cmp`/`neg`): `subs` deixa C=!CF e V=OF (`Sub`).
/// * LOGIC: `adds #0` sobre o resultado deixa N/Z certos e C=V=0
///   (`Logic`) — o `ands`/`orrs` vivo NÃO zera C/V, por isso o caminho
///   materializado é mais correto que o vivo (risco §1.4).
///
/// Tamanhos 8/16 bits usam o truque do shift: `a`/`b` (ou o resultado)
/// deslocados para o topo (`<< (32-8*size)`) fazem o `adds`/`subs` de 32
/// bits produzir exatamente as flags do operando — N é o bit de sinal, Z
/// é o resultado mascarado ser zero, C é o carry do bit de sinal e V é o
/// overflow do tamanho.
///
/// Escopo da v1: só ADD/SUB/LOGIC. INC/DEC/IMUL/SHIFT/COMIS, `W_KIND`
/// desconhecido e PF (`P`/`Np`, que não existe no `NZCV`) devolvem
/// `None` e o `jcc` fica no interpretador. O mapeamento é checado ANTES
/// de emitir qualquer coisa, então `None` nunca deixa código morto.
/// Materializa um `jcc` após `fcomi`/`fucomi` (`KIND_FCOMI`): `W_RES`
/// guarda CF(1)|ZF(64), PF=OF=0 sempre, SF desconhecido (preservado do
/// EFLAGS de entrada, não está em `W_RES`).
///
/// * B/Ae/E/Ne/Be/A: `ands` sobre `W_RES` com a máscara e o código ARM
///   NE/EQ sobre o Z resultante.
/// * P/Np/O/No: constantes (PF=OF=0): P e O nunca, Np e No sempre — via
///   `mov #0; cmp #0` (Z=1) + NE/EQ.
/// * S/Ns/L/Ge/Le/G: dependem de SF — `None` (o bloco quebra e o
///   interpretador decide com as flags commitadas no fim do bloco).
fn materialize_fcomi_jcc(asm: &mut Asm, cond: Cond) -> Option<u32> {
    use crate::aarch64::cond::*;
    let (mask, taken): (u32, u32) = match cond {
        Cond::B => (1, NE),     // CF
        Cond::Ae => (1, EQ),    // !CF
        Cond::E => (64, NE),    // ZF
        Cond::Ne => (64, EQ),   // !ZF
        Cond::Be => (0x41, NE), // CF|ZF
        Cond::A => (0x41, EQ),  // !CF & !ZF
        Cond::P | Cond::O => {
            // PF=OF=0 sempre após fcomi: nunca tomado.
            asm.mov_imm_w(X10, 0);
            asm.cmp_imm_w(X10, 0);
            return Some(NE);
        }
        Cond::Np | Cond::No => {
            // PF=OF=0 sempre após fcomi: sempre tomado.
            asm.mov_imm_w(X10, 0);
            asm.cmp_imm_w(X10, 0);
            return Some(EQ);
        }
        Cond::S | Cond::Ns | Cond::L | Cond::Ge | Cond::Le | Cond::G => return None,
    };
    asm.ldr_w(X_VAL, X0, W_RES * 4);
    asm.mov_imm_w(X11, mask);
    asm.ands_reg_w(X10, X_VAL, X11);
    Some(taken)
}

fn materialize_jcc(asm: &mut Asm, cond: Cond, kind: Option<u32>, size: Option<u32>) -> Option<u32> {
    let (k, s) = match (kind, size) {
        (Some(k), Some(s)) => (k, s),
        _ => return None,
    };
    // `fcomi`/`fucomi`: as flags não vêm de operandos inteiros (não há
    // `adds`/`subs` que as reproduza) — o braço próprio lê `W_RES`.
    if k == KIND_FCOMI {
        return materialize_fcomi_jcc(asm, cond);
    }
    // `bt*`: só CF é conhecido (W_RES bit 0); `bsf/bsr`: só ZF (bit 6).
    if k == KIND_BT || k == KIND_BSF {
        use crate::aarch64::cond::*;
        let (mask, taken) = match (k, cond) {
            (KIND_BT, Cond::B) => (1, NE),
            (KIND_BT, Cond::Ae) => (1, EQ),
            (KIND_BSF, Cond::E) => (64, NE),
            (KIND_BSF, Cond::Ne) => (64, EQ),
            _ => return None,
        };
        asm.ldr_w(X_VAL, X0, W_RES * 4);
        asm.mov_imm_w(X11, mask);
        asm.ands_reg_w(X10, X_VAL, X11);
        return Some(taken);
    }
    // `rol/ror`: flags = lógica do resultado + CF; materializa como
    // LOGIC p/ N/Z e recusa condições de CF/OF/PF (CF não vem do NZCV).
    if k == KIND_ROL || k == KIND_ROR {
        if matches!(
            cond,
            Cond::B | Cond::Ae | Cond::Be | Cond::A | Cond::O | Cond::No | Cond::P | Cond::Np
        ) {
            return None;
        }
        let c = arm_cond(cond, FlagOp::Logic)?;
        asm.ldr_w(X_VAL, X0, W_RES * 4);
        asm.adds_imm_w(X_VAL, X_VAL, 0);
        return Some(c);
    }
    // INC/DEC (fix 2.3 completo): o adds/subs sobre o operando
    // (OPA±1) reproduz N/Z/V; o C do host NÃO é o CF do x86 (inc/dec
    // preserva o CF), então condições com CF são recusadas aqui e o
    // `jcc` segue para o interpretador via slot de EFLAGS.
    let incdec = matches!(
        k,
        KIND_INC | KIND_INC8 | KIND_INC16 | KIND_DEC | KIND_DEC8 | KIND_DEC16
    );
    if incdec && matches!(cond, Cond::B | Cond::Ae | Cond::Be | Cond::A) {
        return None;
    }
    let op = match k {
        KIND_ADD | KIND_INC | KIND_INC8 | KIND_INC16 => FlagOp::Add,
        KIND_SUB | KIND_DEC | KIND_DEC8 | KIND_DEC16 => FlagOp::Sub,
        KIND_LOGIC => FlagOp::Logic,
        _ => return None,
    };
    let c = arm_cond(cond, op)?;
    // Deslocamento para o topo: 24 (8 bits), 16 (16 bits), 0 (32 bits).
    let shift = 32u32.saturating_sub(8 * s);
    match k {
        KIND_ADD | KIND_SUB | KIND_INC | KIND_INC8 | KIND_INC16 | KIND_DEC | KIND_DEC8
        | KIND_DEC16 => {
            asm.ldr_w(X_VAL, X0, W_OPA * 4);
            asm.ldr_w(X_VAL2, X0, W_OPB * 4);
            if shift > 0 {
                asm.lsl_imm_w(X_VAL, X_VAL, shift);
                asm.lsl_imm_w(X_VAL2, X_VAL2, shift);
            }
            if matches!(k, KIND_ADD | KIND_INC | KIND_INC8 | KIND_INC16) {
                asm.adds_reg_w(X10, X_VAL, X_VAL2);
            } else {
                asm.subs_reg_w(X10, X_VAL, X_VAL2);
            }
        }
        KIND_LOGIC => {
            asm.ldr_w(X_VAL, X0, W_RES * 4);
            if shift > 0 {
                asm.lsl_imm_w(X_VAL, X_VAL, shift);
            }
            // `ADDS x, x, #0`: N/Z do valor, C=0 (sem carry somando 0) e
            // V=0 (somar 0 nunca dá overflow) — exatamente as flags lógicas.
            asm.adds_imm_w(X_VAL, X_VAL, 0);
        }
        _ => unreachable!(),
    }
    Some(c)
}

/// Mapeia uma condição x86 para o código de condição do AArch64, **somente**
/// se `NZCV` refletir as flags que `cond` testa.
///
/// O mapeamento depende de como os bits ARM se relacionam com EFLAGS na última
/// operação (`op`):
/// * `ADDS` deixa `C` = carry-out = `CF` x86 e `V` = `OF`.
/// * `SUBS`/`CMP` deixa `C` = "sem borrow" = `!CF` e `V` = `OF`.
/// * `ANDS`/`TEST` deixa `C=V=0` (logo `CF=OF=0`).
///
/// Condições que dependem de `PF` (paridade), ou de combinações que não têm um
/// único código ARM (`Be`/`A` sobre `ADD`), devolvem `None`: o `jcc` fica no
/// interpretador. Isso é sempre seguro — nunca decidimos errado.
fn arm_cond(cond: Cond, op: FlagOp) -> Option<u32> {
    use crate::aarch64::cond::*;
    Some(match op {
        FlagOp::Add => match cond {
            // `CF` == carry do ARM.
            Cond::B => CS,
            Cond::Ae => CC,
            // `Be`=CF||ZF e `A`=!CF&&!ZF não têm código ARM único com C.
            Cond::Be | Cond::A => return None,
            Cond::O => VS,
            Cond::No => VC,
            Cond::E => EQ,
            Cond::Ne => NE,
            Cond::S => MI,
            Cond::Ns => PL,
            Cond::L => LT,
            Cond::Ge => GE,
            Cond::Le => LE,
            Cond::G => GT,
            Cond::P | Cond::Np => return None,
        },
        FlagOp::Sub => match cond {
            // `CF` == !carry do ARM.
            Cond::B => CC,
            Cond::Ae => CS,
            Cond::Be => LS, // !C || Z
            Cond::A => HI,  //  C && !Z
            Cond::O => VS,
            Cond::No => VC,
            Cond::E => EQ,
            Cond::Ne => NE,
            Cond::S => MI,
            Cond::Ns => PL,
            Cond::L => LT,
            Cond::Ge => GE,
            Cond::Le => LE,
            Cond::G => GT,
            Cond::P | Cond::Np => return None,
        },
        FlagOp::Logic => match cond {
            // `CF`=`OF`=0 (V=0).
            Cond::Be => EQ, // 0 || Z
            Cond::A => NE,  // !0 && !Z
            Cond::E => EQ,
            Cond::Ne => NE,
            Cond::S => MI,
            Cond::Ns => PL,
            Cond::L => MI, // N != 0
            Cond::Ge => PL,
            Cond::Le => LE, // Z || N!=0
            Cond::G => GT,  // !Z && N==0
            Cond::B | Cond::Ae | Cond::O | Cond::No | Cond::P | Cond::Np => return None,
        },
        FlagOp::IncDec => match cond {
            // `C` do host ≠ CF do x86 (o inc/dec preserva o CF): condições
            // com CF não são decidíveis pelo NZCV.
            Cond::B | Cond::Ae | Cond::Be | Cond::A => return None,
            Cond::O => VS,
            Cond::No => VC,
            Cond::E => EQ,
            Cond::Ne => NE,
            Cond::S => MI,
            Cond::Ns => PL,
            Cond::L => LT,
            Cond::Ge => GE,
            Cond::Le => LE,
            Cond::G => GT,
            Cond::P | Cond::Np => return None,
        },
    })
}

/// Esta instrução é traduzível?
///
/// Aceitamos registrador/imediato de 32 bits e operandos de **memória de 32
/// bits** (o `mov_r_m`/`mov_m_r` domina o jogo). O acesso direto à memória é
/// protegido pelo slot `W_FAULT_INFO` + handler de SIGSEGV: se o endereço não
/// estiver mapeado, o host retoma no interpretador na instrução exata
/// (precise resume). ALU de 8/16 bits é traduzida com o valor no topo do
/// registrador (`<<24`/`<<16`, kinds `KIND_*8`/`KIND_*16`).
/// `jmp`/`jcc`/`call`/`ret` são tratados
/// antes desta função (ver `translate`) e nunca chegam aqui.
///
/// ALU com memória: `add`/`sub`/`and`/`or`/`xor`/`cmp`/`test` e `inc`/`dec`
/// aceitam no máximo UM operando de memória de 32 bits (fonte ou destino).
/// Isto é seguro para o precise resume porque os metadados de flags
/// (`W_OPA`/`W_OPB`/`W_RES`/`W_KIND`) são gravados ANTES do store: num fault
/// do store as flags já refletem esta instrução (como no interpretador, que
/// calcula as flags antes de escrever o destino); num fault do load os
/// metadados ainda são da instrução anterior (como no interpretador, que só
/// calcula as flags após ler os operandos). Ver o design em
/// `out/validate-render/jit-speed-findings.md` §2.
///
/// Também traduzidos: shifts por imediato (`shl`/`shr`/`sar` `$1`/`$imm`,
/// não por `%cl`), `imul` de 2/3 operandos (o de 1 operando, que escreve
/// `EDX:EAX`/`DX:AX`/`AX`, fica no interpretador) e `lea` (só calcula o
/// endereço; FS é suportado via `X2 - X1`, GS não é).
fn supported(insn: &Insn, has_fpu: bool) -> bool {
    let reg_or_imm = |o: &Operand| is_reg32(o) || imm(o).is_some();
    // Memória só com tamanho 4.
    let mem32 = |o: &Operand| match o {
        Operand::Mem(m) => m.size == 4,
        _ => false,
    };
    // Registrador de qualquer tamanho (32/8/16) ou imediato.
    let reg_any = |o: &Operand| {
        matches!(o, Operand::Reg32(_) | Operand::Reg8(_) | Operand::Reg16(_)) || imm(o).is_some()
    };
    // Memória de qualquer tamanho (1/2/4).
    let mem_any =
        |o: &Operand| matches!(o, Operand::Mem(m) if m.size == 1 || m.size == 2 || m.size == 4);
    // ALU com no máximo um operando de memória: o outro é registrador ou
    // imediato. Os tamanhos dos dois lados têm que coincidir; imediato é
    // agnóstico (já vem estendido pelo decoder e o store mascara).
    // (8/16 bits: o `load_op`/`store_op` já tratam o tamanho — ver MOV8.)
    let alu_ok = |dst: &Operand, src: &Operand| {
        let size_ok = match (op_size(dst), op_size(src)) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        };
        ((matches!(
            dst,
            Operand::Reg32(_) | Operand::Reg8(_) | Operand::Reg16(_)
        ) && (reg_any(src) || mem_any(src)))
            || (mem_any(dst) && reg_any(src)))
            && size_ok
    };
    // ALU de 8 bits: destino byte (registrador `Reg8` ou memória de 1 byte),
    // fonte byte ou imediato. O emissor posiciona o byte no TOPO do
    // registrador (`<<24`) para SF/ZF/CF/OF do host coincidirem com os do
    // x86 de 8 bits (ver o braço `Add`/`Sub` de `emit_insn`).
    let byte_op =
        |o: &Operand| matches!(o, Operand::Reg8(_)) || matches!(o, Operand::Mem(m) if m.size == 1);
    let byte_alu_ok =
        |dst: &Operand, src: &Operand| byte_op(dst) && (byte_op(src) || imm(src).is_some());
    // ALU de 16 bits: mesmo truque do topo (`<<16`) do caminho de 8 bits.
    let op16_op =
        |o: &Operand| matches!(o, Operand::Reg16(_)) || matches!(o, Operand::Mem(m) if m.size == 2);
    let alu16_ok =
        |dst: &Operand, src: &Operand| op16_op(dst) && (op16_op(src) || imm(src).is_some());
    match insn {
        Insn::Nop => true,
        // `mov` com memória é o padrão dominante (≈11M no jogo) e **não mexe em
        // flags**, então é seguro traduzir nativamente. As operações que mexem
        // em flags com operandos de memória continuam no interpretador até o
        // cálculo de flags do host cobrir todos os casos com exatidão.
        Insn::Mov { dst, src } => {
            // `mov` não mexe em flags, então as formas 8/16 bits são seguras:
            // o valor é extraído com `ubfm` / inserido com RMW e a memória
            // usa `ldrb`/`ldrh`/`strb`/`strh` (ver `load_op`/`store_op`).
            // Os tamanhos dos dois lados têm que coincidir; imediato é
            // agnóstico (já vem estendido pelo decoder e o store mascara).
            let size_ok = match (op_size(dst), op_size(src)) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            };
            // Imediato como destino não existe no x86 (o decoder nunca o
            // produz); rejeitado aqui para o `store_op` nunca receber um.
            (matches!(
                dst,
                Operand::Reg32(_) | Operand::Reg8(_) | Operand::Reg16(_)
            ) || mem_any(dst))
                && (reg_any(src) || mem_any(src))
                && size_ok
                && !(mem_any(dst) && mem_any(src))
        }
        Insn::Lea { mem, .. } => mem.seg == 0 || mem.seg == 0x64,
        // `push`/`pop`/`leave`: só mexem em `esp`/`ebp` e na pilha; não alteram
        // flags. São recuperáveis por SIGSEGV se a pilha estiver fora do espaço.
        Insn::Push(op) => reg_or_imm(op) || mem32(op),
        Insn::Pop(_) => true,
        Insn::Leave => true,
        Insn::Add { dst, src }
        | Insn::Adc { dst, src }
        | Insn::Sbb { dst, src }
        | Insn::Sub { dst, src }
        | Insn::And { dst, src }
        | Insn::Or { dst, src }
        | Insn::Xor { dst, src }
        | Insn::Cmp { dst, src }
        | Insn::Test { dst, src } => {
            alu_ok(dst, src) || byte_alu_ok(dst, src) || alu16_ok(dst, src)
        }
        Insn::Inc(op) | Insn::Dec(op) => reg_or_imm(op) || mem32(op) || byte_op(op) || op16_op(op),
        // `neg` (flags de subtração a partir de 0) e `not` (sem flags).
        Insn::Neg(op) | Insn::Not(op) => reg_or_imm(op) || mem32(op) || byte_op(op) || op16_op(op),
        // Sem flags, sem memória: `fwait` é nop (FPU síncrona), `cdq`/`cwde`
        // são shifts de sinal de registrador, `sahf`/`lahf` leem/gravam o
        // slot 9 / o AH (ver `emit_insn`).
        Insn::Fwait | Insn::Cdq | Insn::Cwde | Insn::Sahf | Insn::Lahf => true,
        // `cpuid`: só registradores, sem flags nem memória — a decisão é
        // por `cbz`/`sub`, que NÃO tocam no NZCV (ver `emit_insn`).
        Insn::Cpuid => true,
        // `emms`: esvazia os 8 regs x87 (tags + valores, ver `emit_insn`).
        // Precisa da FPU como os x87 (o `try_run_fpu` sempre a fornece).
        Insn::Emms => has_fpu,
        // Pilha: `pushf`/`popf`/`pusha`/`popa` (ver `emit_insn`; o `popf`
        // é flag-setter — ver `sets_flags_insn`/`flag_kind`/`KIND_POPF`).
        Insn::Pushf(_) | Insn::Popf(_) | Insn::Pusha | Insn::Popa => true,
        // Tratados no pré-tratamento do `translate` (laço nativo / DF).
        Insn::Movs(..) | Insn::Stos(..) | Insn::Lods(..) | Insn::Cld | Insn::Std => true,
        // Forma válida; a decisão por flags é do pré-tratamento em
        // `translate` (NZCV/EFLAGS), que termina o bloco se não der.
        Insn::Setcc { dst, .. } => byte_op(dst),
        Insn::Cmov { dst, src, .. } => {
            (is_reg32(dst) || mem32(dst)) && (is_reg32(src) || mem32(src))
        }
        Insn::Shl { dst, count } | Insn::Shr { dst, count } | Insn::Sar { dst, count } => {
            // 16 bits (66 D1/C1) e 8 bits (D0/C0/D2): emitidas com o
            // valor no topo (`<<16`/`<<24`), como o ALU16/8.
            (is_reg32(dst)
                || mem32(dst)
                || op16_op(dst)
                || matches!(dst, Operand::Reg8(_))
                || matches!(dst, Operand::Mem(m) if m.size == 1))
                && matches!(count, ShiftCount::One | ShiftCount::Imm(_) | ShiftCount::Cl)
        }
        Insn::Imul { dst, src, imm } => match (dst, imm) {
            (Some(d), _) => is_reg32(d) && (reg_or_imm(src) || mem32(src)),
            _ => false,
        },
        Insn::Movzx { dst, src } | Insn::Movsx { dst, src } => {
            // Destino de 16 bits (66 0F B6: 86k execuções interpretadas):
            // `store_op` de Reg16 mescla os 16 bits baixos preservando o topo.
            (is_reg32(dst) || matches!(dst, Operand::Reg16(_)))
                && (matches!(src, Operand::Reg8(_) | Operand::Reg16(_))
                    || matches!(src, Operand::Mem(m) if m.size == 1 || m.size == 2))
        }
        Insn::X87(x) => has_fpu && x87_supported(x),
        Insn::Sse(s) => sse_supported(s),
        // `xchg` não mexe em flags; a troca é load/load/store/store na
        // mesma ordem do interpretador (o segundo store recalcula o EA
        // com os registradores já atualizados, como o `write_op` dele).
        Insn::Xchg { a, b } => alu_ok(a, b),
        // Fase 4 (ACHADO-016): traduções novas por frequência medida
        // (nenhuma dominante no OPSTATS; removem quebras de bloco).
        Insn::Bswap(_) => true,
        // `pop r/m` só forma registrador (memória: ESP avança antes
        // do store que pode faltar -> dupla execução no resume).
        Insn::PopRm(op) => is_reg32(op),
        // `bt*` só destino reg32 (memória tem endereçamento por bit).
        Insn::BitTest { dst, src, .. } => is_reg32(dst) && (is_reg32(src) || imm(src).is_some()),
        Insn::BitScan { dst, src, .. } => is_reg32(dst) && (is_reg32(src) || mem32(src)),
        Insn::Rol { dst, .. } | Insn::Ror { dst, .. } => is_reg32(dst) || mem32(dst),
        _ => false,
    }
}

/// `true` se a variante x87 é traduzível.
///
/// Traduzimos tudo que mapeia para 1 instrução FP do AArch64 (ou uma
/// sequência curta bit-idêntica ao interpretador `f64`): loads/stores,
/// aritmética `fadd/fsub/fmul/fdiv`, comparações (`fcom`/`fucom` — status
/// word, não EFLAGS), `fld st(i)`/`fxch`/`fst`, constantes, `fchs`/`fabs`/
/// `fsqrt`/`frndint`, `ftst`/`fxam`, `fnstsw`/`fnstcw`/`fldcw`,
/// `fincstp`/`fdecstp`, `fcompp`, `faddp/fsubp/fmulp/fdivp`.
///
/// Também traduzidas:
/// * `fcomi`/`fucomi` (`CompareInt`, rodada 11): mexem em EFLAGS via o
///   kind novo `KIND_FCOMI` — `W_RES` guarda CF=1/ZF=64 computados do
///   NZCV do `FCMP` (CF = CC|VS, ZF = EQ&!VS, PF=OF=0, SF/AF
///   preservados), exatamente a semântica do interpretador (que mapeia
///   NaN para `Less`, não para unordered do hardware). Consumidores no
///   mesmo bloco via `materialize_jcc` / `emit_fcomi_cond_bit`.
/// * `fprem`/`fprem1`: traduzidos na rodada 10 (ver `emit_x87`): o resto
///   do `fprem` é o `fmod` da libm (exato — `fmul`+`fsub` difeririam em
///   1 ulp) e o do `fprem1` é `x - q*y` com `q = round_ties_even(x/y)`
///   (`frintn` + `fmul` + `fsub`, sem fusão), exatamente a fórmula do
///   interpretador; as flags usam os 3 bits baixos do quociente quando
///   finito e `|q| < 9e18`, senão 0, e C2=0 (redução completa).
/// * Transcendentais (`fsin`/`fcos`/`fptan`/`fpatan`/`fsincos`/`fyl2x`/
///   `f2xm1`/`fscale`): traduzidas via chamada à MESMA libm do
///   interpretador (`emit_libm_call` — ver `emit_x87`).
fn x87_supported(_x: &X87) -> bool {
    true
}

/// `true` se a variante x87 usa `FCMP` (destrói o NZCV do host).
fn x87_uses_fcmp(x: &X87) -> bool {
    use X87::*;
    matches!(
        x,
        CompareMem { .. }
            | CompareSt { .. }
            | UCompareSt { .. }
            | ComparePop2
            | Test
            | Examine
            // `fcomi`/`fucomi`: o `FCMP` destrói o NZCV — e as flags x86
            // dele NÃO vêm do NZCV (vão para `W_RES` via `KIND_FCOMI`).
            | CompareInt { .. }
            // `fprem`/`fprem1`: o guarda `|q| < 9e18` das flags usa `FCMP`.
            | Prem
            | Prem1
    )
}

/// `true` se a variante x87 chama a libm (`emit_libm_call` — destrói o
/// NZCV do host, como o `FCMP` acima).
fn x87_calls_libm(x: &X87) -> bool {
    use X87::*;
    matches!(
        x,
        Sin | Cos | Tan | Atan2 | SinCos | Yl2x | F2xm1 | Scale | Prem
    )
}

/// Operando de memória SSE válido: o `emit_ea` só soma a base FS
/// (`seg == 0x64`); GS (`0x65`) não é suportado e o bloco termina.
fn sse_mem_ok(m: &MemOperand) -> bool {
    m.seg == 0 || m.seg == 0x64
}

/// Tamanho de elemento em bytes (1/2/4/8) → log2 (0/1/2/3) dos
/// emissores NEON (`ADD V.16B/8H/4S/2D`, `CMEQ`, ...).
fn sse_size_log(size: u8) -> u32 {
    match size {
        1 => 0,
        2 => 1,
        4 => 2,
        _ => 3,
    }
}

/// Como `sse_mem_ok`, para operandos opcionais (reg-reg não tem memória).
fn sse_mem_ok_opt(m: &Option<MemOperand>) -> bool {
    m.as_ref().map_or(true, sse_mem_ok)
}

/// `true` se a variante SSE é traduzível.
///
/// Traduzimos as formas SSE/SSE2 (128 bits, `regs.xmm`) e as formas MMX
/// (64 bits, `regs.mm` — frente `Mmx`): os emissores vetoriais inteiros
/// (`Pxor`/`Pand`/`Por`/`Pandn`/`Pcmpeq`/`Padd`/`Psub`/`Punpck`/`Pack`/
/// `Pcmpgt`/`Psat`/`Pmul`/`PminMax`/`Psadbw`/`PshiftReg`/`Pavg`) reusam o
/// codegen NEON de 128 bits com os operandos zero-estendidos e o store de
/// 64 bits (ver `emit_vec_load`/`emit_vec_src`/`emit_vec_store`), com
/// tratamento próprio só para `Punpck`-alto (metades altas viram baixas
/// com `USHR 32`) e `Pack` (junta os 4 bytes de cada lado com `INS`);
/// `MmxMovd*`, `Pshift`, `Pextrw`/`Pinsrw` MMX, `Pshuf` kind 0
/// (`pshufw`) e `Movmsk` kind 2 (`pmovmskb`) têm codegen próprio no
/// `emit_sse`. NÃO traduzimos (o bloco termina e o interpretador assume):
/// * `LoadDqa`/`StoreDqa` (movdqa/movdqu): 0 ocorrências em produção; a
///   semântica é idêntica a `Load`/`Store` e pode ser ligada depois.
/// * `Other` (instrução SSE não tratada pelo decoder).
fn sse_supported(s: &Sse) -> bool {
    use Sse::*;
    match s {
        Load { mem, .. } | Store { mem, .. } => sse_mem_ok(mem),
        MovReg { .. } => true,
        Movd { mem, .. } => sse_mem_ok_opt(mem),
        Movq { mem, .. } => sse_mem_ok_opt(mem),
        MovqStore { mem, .. } => sse_mem_ok(mem),
        MovssLoad { mem, .. } => sse_mem_ok_opt(mem),
        MovssStore { mem, .. } => sse_mem_ok(mem),
        Shufps { mem, .. }
        | Addps { mem, .. }
        | Mulps { mem, .. }
        | Subps { mem, .. }
        | Divps { mem, .. } => sse_mem_ok_opt(mem),
        Movhlps { .. } => true,
        Pxor { mem, .. }
        | Pand { mem, .. }
        | Por { mem, .. }
        | Pandn { mem, .. }
        | Pcmpeq { mem, .. }
        | Padd { mem, .. }
        | Psub { mem, .. }
        | Punpck { mem, .. }
        | Pack { mem, .. }
        | Pcmpgt { mem, .. }
        | Psat { mem, .. }
        | Pmul { mem, .. }
        | PminMax { mem, .. }
        | Psadbw { mem, .. }
        | PshiftReg { mem, .. }
        | Pavg { mem, .. } => sse_mem_ok_opt(mem),
        MmxMovd { .. } | MmxMovdStore { .. } | MmxMovdToGpr { .. } => true,
        Pshift { .. } => true,
        LoadDqa { .. } | StoreDqa { .. } => false,
        Movmsk { .. } => true,
        Cvtsi2s { mem, .. }
        | Cvt2si { mem, .. }
        | CvtFp { mem, .. }
        | ArithFp { mem, .. }
        | MovsdLoad { mem, .. }
        | Shufpd { mem, .. }
        | CvtPi2P { mem, .. }
        | CvtP2Pi { mem, .. }
        | CmpFp { mem, .. }
        | Comis { mem, .. }
        | MinMaxFp { mem, .. }
        | SqrtFp { mem, .. }
        | RsqrtRcp { mem, .. }
        | MovLps { mem, .. } => sse_mem_ok_opt(mem),
        Pshuf { mem, .. } => sse_mem_ok_opt(mem),
        MovsdStore { mem, .. } | MovdStore { mem, .. } => sse_mem_ok(mem),
        Pextrw { .. } => true,
        // `pinsrw` MMX (0F C4 sem 66) e SSE2: o `emit_sse` escreve no
        // arquivo certo (`mm` ou `xmm`) conforme o `mmx`.
        Pinsrw { mem, .. } => sse_mem_ok_opt(mem),
        PshiftDQ { .. } => true,
        MovdGpr { .. } | MovdToGpr { .. } | MovQ2 { .. } => true,
        MovqXmm { mem, .. } => sse_mem_ok_opt(mem),
        Ldmxcsr(m) | Stmxcsr(m) => sse_mem_ok(m),
        Fence => true,
        // 3DNow!, FXSAVE/FXRSTOR, PREFETCH e CLFLUSH (impl/0f-3dnow):
        // não traduzidos — o bloco termina e o interpretador assume.
        // O `emit_sse` não tem codegen para eles; aceitar aqui seria
        // `unreachable!()` ("variante Sse aceita sem codegen").
        ThreeDNow { .. } | Fxsave(_) | Fxrstor(_) | Prefetch | Clflush => false,
        // SSE3/maskmov (ACHADO-001): sem codegen nativo ainda — o
        // bloco termina e o interpretador executa (correto, só mais
        // lento; são raros nos jogos da era).
        HaddSub { .. } | MovDup { .. } | MaskMov { .. } => false,
        Other => false,
    }
}

/// `true` se a variante SSE usa `FCMP` (destrói o NZCV do host).
///
/// Só o `Comis` (que seta EFLAGS a partir do `FCMP`). As formas
/// escalares de MinMax/Sqrt/Rsqrt/Cmp usam máscaras vetoriais
/// (`FCMEQ`/`FCMGT` + `BSL`) e `INS` de volta — não tocam em NZCV —,
/// então um `jcc` seguinte ainda pode usar as flags do bloco.
fn sse_uses_fcmp(s: &Sse) -> bool {
    use Sse::*;
    matches!(s, Comis { .. })
}

/// A variante SSE toca (lê ou escreve) memória do guest?
fn sse_touches_mem(s: &Sse) -> bool {
    use Sse::*;
    match s {
        Load { .. } | Store { .. } | LoadDqa { .. } | StoreDqa { .. } => true,
        MovqStore { .. }
        | MovssStore { .. }
        | MovsdStore { .. }
        | MovdStore { .. }
        | MmxMovdStore { .. } => true,
        Movd { mem, .. }
        | Movq { mem, .. }
        | MovssLoad { mem, .. }
        | Shufps { mem, .. }
        | Addps { mem, .. }
        | Mulps { mem, .. }
        | Subps { mem, .. }
        | Divps { mem, .. }
        | Pxor { mem, .. }
        | Pand { mem, .. }
        | Por { mem, .. }
        | Pandn { mem, .. }
        | Pcmpeq { mem, .. }
        | Padd { mem, .. }
        | Psub { mem, .. }
        | Punpck { mem, .. }
        | Pack { mem, .. }
        | Pcmpgt { mem, .. }
        | Psat { mem, .. }
        | Pmul { mem, .. }
        | PminMax { mem, .. }
        | Psadbw { mem, .. }
        | MmxMovd { mem, .. }
        | Cvtsi2s { mem, .. }
        | Cvt2si { mem, .. }
        | CvtFp { mem, .. }
        | ArithFp { mem, .. }
        | MovsdLoad { mem, .. }
        | Shufpd { mem, .. }
        | CvtPi2P { mem, .. }
        | CvtP2Pi { mem, .. }
        | CmpFp { mem, .. }
        | Comis { mem, .. }
        | MinMaxFp { mem, .. }
        | SqrtFp { mem, .. }
        | RsqrtRcp { mem, .. }
        | MovLps { mem, .. }
        | Pinsrw { mem, .. }
        | Pshuf { mem, .. }
        | PshiftReg { mem, .. }
        | Pavg { mem, .. }
        | HaddSub { mem, .. }
        | MovDup { mem, .. }
        | MovqXmm { mem, .. } => mem.is_some(),
        MaskMov { .. } => true,
        Movq { mem, .. } => mem.is_some(),
        MovqStore { .. } => true,
        Ldmxcsr(_) | Stmxcsr(_) => true,
        _ => false,
    }
}

/// A variante SSE escreve na memória do guest?
fn sse_writes_mem(s: &Sse) -> bool {
    use Sse::*;
    match s {
        Store { .. }
        | StoreDqa { .. }
        | MovqStore { .. }
        | MovssStore { .. }
        | MovsdStore { .. }
        | MovdStore { .. }
        | MmxMovdStore { .. } => true,
        MovLps { store, .. } => *store,
        MaskMov { .. } => true,
        Stmxcsr(_) => true,
        _ => false,
    }
}

/// A instrução escreve flags?
fn sets_flags_insn(insn: &Insn) -> bool {
    matches!(
        insn,
        Insn::Add { .. }
            | Insn::Adc { .. }
            | Insn::Sbb { .. }
            | Insn::Sub { .. }
            | Insn::And { .. }
            | Insn::Or { .. }
            | Insn::Xor { .. }
            | Insn::Cmp { .. }
            | Insn::Test { .. }
            | Insn::Neg(_)
            | Insn::Inc(_)
            | Insn::Dec(_)
            | Insn::Neg(_)
            | Insn::Shl { .. }
            | Insn::Shr { .. }
            | Insn::Sar { .. }
            | Insn::Imul { .. }
            | Insn::Sse(Sse::Comis { .. })
            // `fcomi`/`fucomi`: mexem em EFLAGS (kind `KIND_FCOMI`).
            | Insn::X87(X87::CompareInt { .. })
            // `popf` carrega o EFLAGS da pilha (é flag-setter; o `pushf`
            // só lê, não é). O kind é `KIND_POPF` (ver `flag_kind`).
            | Insn::Popf(_)
            | Insn::BitTest { .. }
            | Insn::BitScan { .. }
            | Insn::Rol { .. }
            | Insn::Ror { .. }
    )
}

/// Kind de flags (`W_KIND`) que uma instrução grava — usado pelo guarda do
/// `imul` (só pode seguir outro `imul`) e pelo `flags_to_x86`.
fn flag_kind(insn: &Insn) -> u32 {
    // Kind por tamanho do destino: 1 → *8, 2 → *16, demais → 32 bits.
    let dst8_16_32 = |dst: &Operand, k8: u32, k16: u32, k32: u32| match op_size(dst) {
        Some(1) => k8,
        Some(2) => k16,
        _ => k32,
    };
    match insn {
        Insn::Add { dst, .. } => dst8_16_32(dst, KIND_ADD8, KIND_ADD16, KIND_ADD),
        Insn::Adc { dst, .. } => dst8_16_32(dst, KIND_ADC8, KIND_ADC16, KIND_ADC),
        Insn::Sbb { dst, .. } => dst8_16_32(dst, KIND_SBB8, KIND_SBB16, KIND_SBB),
        Insn::Sub { dst, .. } | Insn::Cmp { dst, .. } => {
            dst8_16_32(dst, KIND_SUB8, KIND_SUB16, KIND_SUB)
        }
        Insn::Neg(op) => dst8_16_32(op, KIND_SUB8, KIND_SUB16, KIND_SUB),
        Insn::And { dst, .. }
        | Insn::Or { dst, .. }
        | Insn::Xor { dst, .. }
        | Insn::Test { dst, .. } => dst8_16_32(dst, KIND_LOGIC8, KIND_LOGIC16, KIND_LOGIC),
        Insn::Inc(op) => dst8_16_32(op, KIND_INC8, KIND_INC16, KIND_INC),
        Insn::Dec(op) => dst8_16_32(op, KIND_DEC8, KIND_DEC16, KIND_DEC),
        Insn::Shl { .. } => KIND_SHIFT_SHL,
        Insn::Shr { .. } => KIND_SHIFT_SHR,
        Insn::Sar { .. } => KIND_SHIFT_SAR,
        Insn::Imul { .. } => KIND_IMUL,
        Insn::Sse(Sse::Comis { .. }) => KIND_COMIS,
        // `fcomi`/`fucomi`: os bits CF/ZF vão para `W_RES` (ver a emissão);
        // o `flags_to_x86` limpa CF/PF/ZF/OF e aplica `r & 0x41`,
        // preservando SF/AF.
        Insn::X87(X87::CompareInt { .. }) => KIND_FCOMI,
        // `sahf`: o byte baixo novo (AH & 0xD5) vai para `W_RES` (ver a
        // emissão); o `flags_to_x86` aplica só os bits 0..7.
        Insn::Sahf => KIND_SAHF,
        // `popf`: o EFLAGS desempilhado vai para `W_RES` (ver a emissão);
        // o `flags_to_x86` aplica o valor inteiro (ou só os 16 bits
        // baixos no popf16, conforme `W_FLAG_SIZE`).
        Insn::Popf(_) => KIND_POPF,
        Insn::BitTest { .. } => KIND_BT,
        Insn::BitScan { .. } => KIND_BSF,
        Insn::Rol { count, .. } => {
            if matches!(count, ShiftCount::Cl) {
                KIND_ROL_CL
            } else {
                KIND_ROL
            }
        }
        Insn::Ror { count, .. } => {
            if matches!(count, ShiftCount::Cl) {
                KIND_ROR_CL
            } else {
                KIND_ROR
            }
        }
        _ => 0,
    }
}

/// Guarda de fault de um acesso à memória: grava UM valor empacotado no
/// slot 13 (`W_FAULT_INFO`): `(delta << 6) | count_before`, onde `delta` =
/// offset em bytes da instrução que vai acessar, a partir do início do
/// bloco, e `count_before` = instruções já completadas antes dela. Se o
/// acesso faltar, `run_block` desempacota e retoma exatamente nesta
/// instrução (precise resume).
///
/// Custo: 2 instruções de host (`movz` + `str`). O `movz` basta porque o
/// valor empacotado cabe em 16 bits: `delta` < 1024 (o bloco tem no máximo
/// 64 instruções de no máximo 15 bytes cada) e `count_before` < 64 (o
/// bloco tem no máximo 64 instruções). Antes eram 5 (`movz`+`movk`+`str`
/// para o eip absoluto, `movz`+`str` para o count) — no loop quente do
/// jogo (Morton, ~12 acessos à pilha a cada 15 instruções) o guarda era
/// ~metade do custo do bloco.
fn emit_fault_guard(asm: &mut Asm, delta: u32, count_before: u32, dirty: u32, regalloc: bool) {
    // Precise resume: os GPRs alocados sujos precisam estar nos slots antes
    // do acesso que pode faltar (o interpretador retoma daqui).
    emit_spill_alloc(asm, dirty, regalloc);
    debug_assert!(
        delta < 4096,
        "delta do guarda de fault fora do alcance: {delta}"
    );
    debug_assert!(
        count_before < 256,
        "count do guarda de fault fora do alcance: {count_before}"
    );
    // Mapa host-PC→eip (Fase 4, ACHADO-017): NENHUMA insn emitida — o
    // sítio (posição atual do emissor + packed) vai p/ o registro do
    // bloco e o `run_block` resolve (delta,count) pelo PC do fault.
    // Antes era um marcador `movz w17` por acesso (e, antes dele,
    // `movz`+`str` no slot 13). O spill de regalloc acima continua.
    // Um fault em qualquer insn a partir daqui até o próximo guarda
    // pertence a esta instrução guest — mesma semântica do marcador,
    // que ocupava exatamente esta posição.
    let packed = (delta << 8) | count_before;
    asm.fault_sites.push((asm.len(), packed));
}

/// Emite a sequência de encadeamento no fim de um bloco (ou stub de `jcc`).
///
/// Pré-condição: o epílogo já gravou o EIP-alvo no slot 8 e somou a
/// contagem no slot 14 (`W_COUNT`). A sequência:
///
/// ```text
/// ldr w10, [x0, #56]     ; W_COUNT acumulado
/// cmp w10, #1024         ; CHAIN_LIMIT
/// b.hs RET               ; estourou o limite -> volta ao despachante
/// str x30, [x0, #64]    ; salva o LR (slots 16..=17 do array — ver
///                        ; `W_FPU_HELPER` (layout antigo — hoje os
///                        ; slots 16..=17 guardam o endereço do helper
///                        ; do sync lazy da FPU); NÃO usar X19: é
///                        ; callee-saved e o código gerado deve
///                        ; preservá-lo)
/// mov x5, x0             ; salva o array de registradores
/// mov x6, x1             ; salva a base da memória do guest
/// mov x4, x2             ; salva a base do FS
/// adr x3, #4             ; X3 = endereço do `bl` (próxima instrução)
/// bl <trampolim>         ; placeholder (offset 0); `compile` preenche com
///                        ; o TRAMPOLIM do chunk (não o resolvedor direto:
///                        ; ele pode estar a mais de ±128 MiB — ver o
///                        ; trampolim em `jit.rs`). O trampolim lê o endereço
///                        ; do resolvedor do array (`ldr x9, [x0, #72]`) e
///                        ; salta para ele com `br` (sem tocar em X30/X3).
///                        ; Retorna o endereço do código do bloco-alvo em
///                        ; X0, ou 0.
/// mov x7, x0             ; alvo -> X7
/// mov x0, x5             ; restaura o array
/// mov x1, x6             ; restaura a base da memória
/// mov x2, x4             ; restaura a base do FS
/// ldr x30, [x0, #64]    ; restaura o LR (retorno para `run_block`)
/// cbz x7, RET            ; sem alvo -> volta ao despachante
/// br x7                  ; salta direto para o bloco-alvo
/// RET: ret
/// ```
///
/// Na primeira execução de cada aresta o `bl` chama o resolvedor, que
/// procura o bloco-alvo no cache, valida a época da página e o
/// `last_flag_kind`, e **remenda o `bl` para um `b` direto** ao alvo
/// (`chain_resolve` em `jit.rs`). Nas execuções seguintes o fluxo vai
/// direto ao alvo sem passar pelo Rust — só o teste de limite e os `mov`s
/// de salvamento executam (9 instruções no caminho remendado). O `b` não
/// toca em `X30`, então o `ret` do bloco-alvo volta para `run_block`
/// (o `X30` original, salvo no array no caminho não-remendado).
///
/// Registradores: no ponto de encadeamento só `X0`/`X1`/`X2` estão vivos
/// (array, base do guest, FS) — `X3..X7`/`X10` são rascunho morto. O `cmp`
/// do limite destrói `NZCV`, mas nenhum `jcc` depende dele aqui: o
/// tradutor só decide um `jcc` nativamente com flags do próprio bloco
/// (`last_flag`), e o bloco-alvo nunca começa com um `jcc` nativo sem
/// antes mexer em flags.
/// OR no slot 47 (`W_CHAIN_X87`): bit 0 = x87 tocado, bit 1 = SSE tocado
/// (o `run_block` usa o bit 1 p/ pular a cópia de volta dos XMM/MMX).
fn emit_chain_flag_or(asm: &mut Asm, bit: u32) {
    asm.ldr_w(X10, X0, W_CHAIN_X87 * 4);
    asm.mov_imm_w(X11, bit);
    asm.orr_reg_w(X10, X10, X11);
    asm.str_w(X10, X0, W_CHAIN_X87 * 4);
}

fn emit_chain(
    asm: &mut Asm,
    links: &mut Vec<(usize, usize, usize, usize)>,
    spill_mask: u32,
    regalloc: bool,
    ret_eip: Option<u32>,
) {
    use crate::aarch64::cond;
    // Layout novo (2026-12-10): o `b` para o alvo vem LOGO após o teste de
    // limite; os saves do resolvedor ficam no bloco SETUP, depois do RET —
    // no caminho remendado eles nunca executam (eram ~5 insns mortas por
    // salto de cadeia). Layout:
    //   ldr w10,count; cmp; b.hs RET; early_b: b SETUP|ALVO  <- remendável
    //   RET: spill; restore; ret
    //   SETUP: spill; str x30; movs; adr x3,early; adr x7,setup; bl tramp
    //          mov x7,x0; movs restauram; ldr x30; cbz x7,RET; br x7
    asm.cmp_imm_w(X_COUNT, CHAIN_LIMIT);
    let bhs_pos = asm.len();
    asm.b_cond(cond::CS, 0); // B.HS == B.CS; alvo = RET (remendado abaixo)
                             // Spill ANTES do `b` antecipado: o caminho remendado salta direto p/ o
                             // alvo sem passar pelo SETUP — um alvo não-regalloc lê os slots, então
                             // os sujos precisam estar descarregados aqui (o do SETUP/RET vira
                             // redundante neste caminho, mas é idempotente). Sem isto, cadeias
                             // mistas regalloc->não-regalloc liam slots stale (corrupção no modo
                             // seletivo, 2026-12-10).
    emit_spill_alloc(asm, spill_mask, regalloc);
    let early_pos = asm.len();
    asm.b(0); // placeholder -> SETUP (remendado abaixo); o resolvedor o
              // remapeia para o alvo na primeira resolução da aresta
              // INVARIANTE (perf4-resolves): `ret_pos == early_pos + 1` — o RET é
              // a instrução seguinte ao `b`. O resolvedor depende disto p/
              // remendar elos recusados p/ o RET (`b +1`, sem precisar do
              // `ret_pos` como argumento): se este layout mudar, o remendo de
              // recusa quebra — o teste `elo_recusado_nao_rechama_resolvedor`
              // o detecta.
    let ret_pos = asm.len();
    emit_spill_alloc(asm, spill_mask, regalloc);
    // Saída ao despachante: descarrega o contador X23 no slot 14 (o
    // `run_block` lê o total da cadeia daqui) e o EIP estático no slot 8
    // (só aqui ele é lido — `array_to_regs`). Dinâmicos/stubs já gravaram
    // o EIP (None). No caminho de fault o total vem do X23 capturado pelo
    // handler do ucontext (ver `jit.rs`), então o epílogo não precisa
    // mais descarregar a cada bloco.
    asm.str_w(X_COUNT, X0, W_COUNT * 4);
    if let Some(eip) = ret_eip {
        asm.mov_imm_w(X10, eip);
        asm.str_w(X10, X0, 8 * 4);
    }
    // Restaura X19–X22+contador do chamador (salvos no prólogo de entrada
    // do despachante — sempre executou neste despacho, ver o prólogo).
    asm.ldp_x(X19, X20, 31, 0);
    asm.ldp_x(X21, X22, 31, 16);
    asm.ldr_x(X_COUNT, 31, 32);
    asm.ldr_x(X24, 31, 40);
    asm.add_imm_x_sp(31, 31, 64);
    asm.ret();
    let setup_pos = asm.len();
    // Spill ANTES do salto ao resolvedor: o destino pode ser um bloco
    // não-regalloc (lê os slots) — sincronizados no array. No caminho de
    // volta ao despachante o spill do RET é redundante, mas idempotente.
    emit_spill_alloc(asm, spill_mask, regalloc);
    // Saves através do `bl` vão para a PILHA (não em X4–X6: são
    // registradores de argumento caller-saved e o resolvedor — código
    // Rust — pode clobberá-los; um `memcpy` de causa raiz: o array
    // restaurado de X5 vinha adulterado e o `ldr x30` faultava).
    asm.sub_imm_x_sp(31, 31, 32);
    asm.str_x(X0, 31, 0); // array
    asm.str_x(X1, 31, 8); // base da memória do guest
    asm.str_x(X2, 31, 16); // base do FS
    asm.str_x(30, 31, 24); // LR (retorno ao run_block)
                           // O resolvedor lê o alvo do slot 8: grava o EIP estático aqui (o
                           // caminho remendado não passa pelo SETUP e não precisa dele).
    if let Some(eip) = ret_eip {
        asm.mov_imm_w(X10, eip);
        asm.str_w(X10, X0, 8 * 4);
    }
    // X3 = endereço do `b` antecipado (o ponto remendável); X7 (8º arg do
    // resolvedor) = endereço do SETUP (distingue "não remendado" de "já
    // remendado" no resolvedor sem busca reversa).
    let adr3_pos = asm.len();
    asm.adr_x(X3, ((early_pos as i32) - (adr3_pos as i32)) * 4);
    let adr7_pos = asm.len();
    asm.adr_x(X7, ((setup_pos as i32) - (adr7_pos as i32)) * 4);
    // Desvio inline p/ elo ja remendado (perf3-dispatch): o `b` antecipado
    // pode estar remendado em memoria mas o TB do QEMU ainda executar o
    // `b` velho -> o SETUP e alcancado mesmo com o elo remendado (26,4M
    // chamadas/500M no Antz; o `ic ivau` do remendo nao invalida o TB em
    // todos os casos — provado pelo log de TBs). Em vez de chamar o
    // resolvedor, le o `b` em memoria (X3): se ja aponta p/ outro lugar
    // que nao o SETUP, salta direto p/ o alvo — o mesmo alvo que o caminho
    // rapido do resolvedor devolveria. Replica os efeitos laterais do
    // caminho rapido: limpa W_DYN_EXIT; o wrote_mem/x87 do alvo vem do
    // epilogo do proprio bloco (slots 20/47 — ver jit.rs, que ja cobre
    // elos remendados que nao passam pelo resolvedor). Elos p/ alvo x87
    // nunca sao remendados (veneno x87), entao o alvo aqui nunca tem x87.
    // Se o `b` nao e um `b` ou ainda aponta p/ o SETUP, cai no resolvedor
    // como antes. X8 e scratch (sem constante — ver aarch64.rs).
    asm.ldr_w(8, X3, 0);
    asm.lsr_imm_w(X9, 8, 26);
    asm.cmp_imm_w(X9, 5);
    let bne_pos = asm.len();
    asm.b_cond(cond::NE, 0);
    asm.sbfm_x(8, 8, 0, 25);
    asm.cmp_imm_x(8, (setup_pos as i32 - early_pos as i32) as u32);
    let beq_pos = asm.len();
    asm.b_cond(cond::EQ, 0);
    asm.lsl_imm_x(8, 8, 2);
    asm.add_reg_x64(8, X3, 8);
    asm.str_w(31, X0, W_DYN_EXIT * 4);
    asm.ldr_x(X0, 31, 0);
    asm.ldr_x(X1, 31, 8);
    asm.ldr_x(X2, 31, 16);
    asm.ldr_x(30, 31, 24);
    asm.add_imm_x_sp(31, 31, 32);
    asm.br_x(8);
    let bl_pos = asm.len();
    asm.bl(0); // placeholder; `compile` preenche com o TRAMPOLIM do chunk
    asm.mov_reg_x(X7, X0); // alvo -> X7
    asm.ldr_x(X0, 31, 0); // restaura o array
    asm.ldr_x(X1, 31, 8); // restaura a base do guest
    asm.ldr_x(X2, 31, 16); // restaura a base do FS
    asm.ldr_x(30, 31, 24); // restaura o LR (retorno p/ run_block)
    asm.add_imm_x_sp(31, 31, 32);
    let cbz_pos = asm.len();
    asm.cbz_w(X7, 0); // preenchido abaixo
    asm.br_x(X7);
    asm.patch_branch(early_pos, setup_pos);
    asm.patch_bcond(bhs_pos, ret_pos);
    asm.patch_bcond(cbz_pos, ret_pos);
    asm.patch_bcond(bne_pos, bl_pos);
    asm.patch_bcond(beq_pos, bl_pos);
    links.push((early_pos, setup_pos, bl_pos, ret_pos));
}

/// SMC ligado? (`EMU_JIT_SMC=0` desliga a emissão do bump p/ A/B;
/// lido uma vez por processo, na primeira tradução.)
fn smc_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("EMU_JIT_SMC").ok().as_deref() != Some("0"))
}

/// Incrementa a época da(s) página(s) escrita(s) por um store guest
/// (Fase 4, ACHADO-012): `epoch[ea>>12] += 1` e, se o store cruza a
/// fronteira de 4 KiB, `epoch[(ea>>12)+1] += 1` também. Emitido DEPOIS
/// do store em cada funil de escrita do codegen — se o store faltar,
/// nada foi escrito e nada é bumpado (precise resume intacto).
///
/// Custo: 5 insns de host por store rastreado (cbz+lsr+ldr+add+str;
/// +6 quando `size > 1` p/ o teste de cruzamento sem tocar NZCV —
/// `ubfm`/`add` sem S/`cbz` não mexem em flags, então um `jcc` depois
/// do store continua lendo o NZCV vivo). Stores estaticamente de
/// pilha (`[esp/ebp+disp]` sem índice, em `store_op`) e de segmento FS
/// (TEB, nunca código) não emitem nada. Sem tabela (X24=0, testes) o
/// `cbz` pula tudo. Destrói X17/X8 (rascunho morto entre instruções;
/// X17 era o marcador de fault, eliminado nesta fase).
///
/// Residual documentado: um elo já remendado (`b` direto) p/ um bloco
/// cujo código foi patchado por um store na MESMA cadeia executa o
/// código velho até o despachante visitar o alvo e descartá-lo pelo
/// bump de época (o `unpatch_links_to` desfaz o elo no descarte).
/// Esse buraco é pré-existente p/ todos os caminhos de escrita
/// (HLE/interpretador inclusive) e fica fora do escopo; o bump fecha
/// a revalidação em toda visita pelo despachante/resolvedor.
fn emit_smc_bump(asm: &mut Asm, ea_reg: u32, size: u32) {
    if !smc_enabled() {
        return;
    }
    debug_assert!(ea_reg != X17 && ea_reg != 8 && ea_reg != X24);
    let skip = asm.len();
    asm.cbz_x(X24, 0);
    asm.lsr_imm_w(X17, ea_reg, 12);
    asm.ldr_w_reg_uxtw2(8, X24, X17);
    asm.add_imm_w(8, 8, 1);
    asm.str_w_reg_uxtw2(8, X24, X17);
    if size > 1 {
        // Cruzou p/ a página seguinte? (ea & 0xFFF) + size - 1 >= 0x1000
        asm.ubfm_w(8, ea_reg, 0, 11);
        asm.add_imm_w(8, 8, size - 1);
        asm.ubfm_w(8, 8, 12, 12);
        let skip2 = asm.len();
        asm.cbz_w(8, 0);
        asm.add_imm_w(X17, X17, 1);
        asm.ldr_w_reg_uxtw2(8, X24, X17);
        asm.add_imm_w(8, 8, 1);
        asm.str_w_reg_uxtw2(8, X24, X17);
        asm.patch_bcond(skip2, asm.len());
    }
    asm.patch_bcond(skip, asm.len());
}

/// `true` se o store é estaticamente de pilha (`[esp/ebp+disp]` sem
/// índice): não emite bump (a página da pilha não é código; um SMC
/// via frame pointer apontando p/ código é o residual aceito do
/// desenho — o bump custaria em todo store de local, o padrão
/// dominante). FS idem (TEB nunca é código).
fn smc_skip_mem(m: &MemOperand) -> bool {
    m.seg == 0x64 || (m.index.is_none() && matches!(m.base, Some(4) | Some(5)))
}

/// Empilha o valor em `X_VAL` (`push`/`call`): `[esp-4] = X_VAL; esp -= 4`.
///
/// A ordem é proposital: o `esp` do array só é atualizado DEPOIS do store.
/// Se o store faltar, o estado sincronizado é o pré-`push` e o interpretador
/// reexecuta a instrução (faltando dentro dela, com `esp` já decrementado),
/// exatamente como sem JIT.
fn emit_push_xval(asm: &mut Asm, val_reg: u32) {
    asm.ea_invalidate_all();
    asm.ldr_w(X3, X0, 4 * 4); // esp
    asm.sub_imm_x_sp(X3, X3, 4);
    // ponteiro do host = base do guest + esp
    asm.add_x_xtw(X_EA, X1, X3);
    asm.str_w(val_reg, X_EA, 0);
    emit_smc_bump(asm, X3, 4);
    asm.str_w(X3, X0, 4 * 4); // salva esp (só depois do store)
}

/// Desempilha para `X_VAL` (`pop`/`ret`): `X_VAL = [esp]; esp += 4 + extra`.
///
/// A leitura vem antes do avanço do `esp`: se ela faltar, o `esp`
/// sincronizado é o pré-`pop` e o interpretador reexecuta a instrução
/// (faltando na leitura, com `esp` inalterado), exatamente como sem JIT.
/// `extra` é o imediato do `ret imm16` (0 para `pop`/`ret`).
fn emit_pop_xval(asm: &mut Asm, extra: u32) {
    asm.ea_invalidate_all();
    asm.ldr_w(X3, X0, 4 * 4); // esp
    asm.add_x_xtw(X_EA, X1, X3);
    asm.ldr_w(X_VAL, X_EA, 0);
    if extra == 0 {
        asm.add_imm_x_sp(X3, X3, 4);
    } else if 4 + extra <= 4095 {
        // `add_imm_x_sp` mascara o imediato em 12 bits — só cabe aqui.
        asm.add_imm_x_sp(X3, X3, 4 + extra);
    } else {
        asm.add_imm_x_sp(X3, X3, 4);
        asm.mov_imm_w(X10, extra);
        asm.add_reg_x(X3, X3, X10);
    }
    asm.str_w(X3, X0, 4 * 4);
}

/// `true` se `insn` escreve num endereço absoluto dentro da página do bloco
/// (ou da próxima): auto-patch com fall-through executaria os bytes velhos
/// já traduzidos. Ver o comentário no loop de `translate`.
fn writes_absolute_to_block_page(insn: &Insn, start_eip: u32) -> bool {
    let dst_mem = match insn {
        Insn::Mov { dst, .. }
        | Insn::Add { dst, .. }
        | Insn::Sub { dst, .. }
        | Insn::And { dst, .. }
        | Insn::Or { dst, .. }
        | Insn::Xor { dst, .. }
        | Insn::Inc(dst)
        | Insn::Dec(dst)
        | Insn::Neg(dst)
        | Insn::Not(dst)
        | Insn::Setcc { dst, .. }
        | Insn::Cmov { dst, .. }
        | Insn::Shl { dst, .. }
        | Insn::Shr { dst, .. }
        | Insn::Sar { dst, .. } => match dst {
            Operand::Mem(m) => Some(m),
            _ => None,
        },
        // Stores x87 (`fst`/`fstp`/`fnstsw`/`fnstcw`): mesmo risco residual.
        Insn::X87(x) => match x {
            X87::Store { mem, .. }
            | X87::StorePop { mem, .. }
            | X87::StoreStatusMem(mem)
            | X87::StoreControlMem(mem) => Some(mem),
            _ => None,
        },
        // Stores SSE (mesmo risco residual).
        Insn::Sse(s) => match s {
            Sse::Store { mem, .. }
            | Sse::StoreDqa { mem, .. }
            | Sse::MovqStore { mem, .. }
            | Sse::MovssStore { mem, .. }
            | Sse::MovsdStore { mem, .. }
            | Sse::MovdStore { mem, .. }
            | Sse::MmxMovdStore { mem, .. }
            | Sse::Stmxcsr(mem) => Some(mem),
            Sse::MovLps { mem, store, .. } if *store => mem.as_ref(),
            _ => None,
        },
        _ => None,
    };
    let Some(m) = dst_mem else {
        return false;
    };
    // Endereço absoluto: sem base nem índice (só `disp32`).
    if m.base.is_some() || m.index.is_some() {
        return false;
    }
    let target = m.disp as u32;
    let page0 = start_eip & !0xFFF;
    let page1 = page0.wrapping_add(0x1000);
    let tp = target & !0xFFF;
    tp == page0 || tp == page1
}

/// Registrador temporário extra (para o `fmov` de 0.0 e a conversão f32).
const D_TMP: u32 = 2;
/// Registrador temporário `X14` (não há constante em `aarch64.rs`).
const X14: u32 = 14;

// ---- x87 ----
//
// O estado da FPU vive nos slots 22..=44 do array e é lido/escrito a cada
// instrução (sem cache em registradores — diferente do Box64, que mantém
// os ST em NEON e dá purge no fim do bloco; aqui o array está sempre
// atualizado, então o precise resume e o encadeamento não precisam de
// purge). O `top` é lido do array a cada acesso (ele muda com push/pop
// dentro do bloco).

/// Calcula em `W11` o índice físico de `st(i)`: `(top + i) & 7`.
/// Destrói `W11`.
fn emit_fpu_phys(asm: &mut Asm, i: u32) {
    asm.ldr_w(X11, X0, W_FPU_TOP * 4);
    if i != 0 {
        asm.add_imm_w(X11, X11, i);
    }
    asm.ubfm_w(X11, X11, 0, 2); // (top+i) & 7
}

/// Carrega `st(i)` em `Dd`. Destrói `X11`/`X12`.
fn emit_fpu_load(asm: &mut Asm, i: u32, d: u32) {
    emit_fpu_phys(asm, i);
    asm.lsl_imm_w(X12, X11, 3);
    asm.add_imm_w(X12, X12, W_FPU_REGS * 4);
    asm.ldr_d_reg(d, X0, X12);
}

/// Guarda `Dd` em `st(i)` e limpa a tag (o registrador passa a ter valor).
/// Destrói `X11`/`X12`/`X13`.
fn emit_fpu_store(asm: &mut Asm, i: u32, d: u32) {
    emit_fpu_phys(asm, i);
    asm.lsl_imm_w(X12, X11, 3);
    asm.add_imm_w(X12, X12, W_FPU_REGS * 4);
    asm.str_d_reg(d, X0, X12);
    emit_fpu_tag_clear(asm);
}

/// Marca a tag do físico em `W11` como vazio (bit = 1). Destrói `X12`/`X13`.
fn emit_fpu_tag_set(asm: &mut Asm) {
    asm.mov_imm_w(X13, 1);
    asm.lsl_reg_w(X13, X13, X11);
    asm.ldr_w(X12, X0, W_FPU_TAGS * 4);
    asm.orr_reg_w(X12, X12, X13);
    asm.str_w(X12, X0, W_FPU_TAGS * 4);
}

/// Limpa a tag do físico em `W11` (bit = 0, tem valor). Destrói `X12`/`X13`.
fn emit_fpu_tag_clear(asm: &mut Asm) {
    asm.mov_imm_w(X13, 1);
    asm.lsl_reg_w(X13, X13, X11);
    asm.ldr_w(X12, X0, W_FPU_TAGS * 4);
    asm.bic_reg_w(X12, X12, X13);
    asm.str_w(X12, X0, W_FPU_TAGS * 4);
}

/// Zera o valor do físico em `W11` no array (o interpretador zera no
/// `pop`/`free`, então um registrador vazio sempre vale 0.0).
/// Destrói `X12` e `D_TMP`.
fn emit_fpu_zero_phys(asm: &mut Asm) {
    asm.lsl_imm_w(X12, X11, 3);
    asm.add_imm_w(X12, X12, W_FPU_REGS * 4);
    asm.fmov_d_x(D_TMP, XZR); // D_TMP = 0.0 (bits zero)
    asm.str_d_reg(D_TMP, X0, X12);
}

/// Empilha `Dd` como novo `st(0)`: `top = (top-1)&7`, escreve o valor e
/// limpa a tag. Destrói `X11`/`X12`/`X13`.
fn emit_fpu_push(asm: &mut Asm, d: u32) {
    asm.ldr_w(X11, X0, W_FPU_TOP * 4);
    asm.sub_imm_w(X11, X11, 1);
    asm.ubfm_w(X11, X11, 0, 2); // (top+i) & 7
    asm.str_w(X11, X0, W_FPU_TOP * 4);
    asm.lsl_imm_w(X12, X11, 3);
    asm.add_imm_w(X12, X12, W_FPU_REGS * 4);
    asm.str_d_reg(d, X0, X12);
    emit_fpu_tag_clear(asm);
}

/// Desempilha `st(0)`: zera o valor, marca a tag e `top = (top+1)&7`.
/// Destrói `X11`/`X12`/`X13` e `D_TMP`.
fn emit_fpu_pop(asm: &mut Asm) {
    asm.ldr_w(X11, X0, W_FPU_TOP * 4);
    emit_fpu_zero_phys(asm);
    emit_fpu_tag_set(asm);
    asm.ldr_w(X11, X0, W_FPU_TOP * 4);
    asm.add_imm_w(X11, X11, 1);
    asm.ubfm_w(X11, X11, 0, 2); // (top+i) & 7
    asm.str_w(X11, X0, W_FPU_TOP * 4);
}

/// Chama uma função libm (`f64 -> f64`, argumento em `D0`, retorno em
/// `D0`) cujo endereço está no slot `libm_slot` do array.
///
/// A libm pode clobberar os registradores caller-saved (`X0`..`X18`,
/// `D0`..`D7`/`D16`..`D31`): `X0` (array), `X1` (base do guest), `X2`
/// (base do FS) e `X30` (retorno ao `run_block`) são salvos na pilha
/// antes e restaurados depois — o mesmo padrão da sequência de
/// encadeamento. `X19`..`X22` (GPRs alocados) e `D8`..`D15` são
/// callee-saved e a libm os preserva. O `SP` segue alinhado a 16 bytes
/// (o ajuste é de 32). Destrói `X9` (endereço da função).
fn emit_libm_call(asm: &mut Asm, libm_slot: u32) {
    asm.sub_imm_x_sp(31, 31, 32);
    asm.str_x(X0, 31, 0);
    asm.str_x(X1, 31, 8);
    asm.str_x(X2, 31, 16);
    asm.str_x(30, 31, 24);
    asm.ldr_x(X9, X0, libm_slot * 4);
    asm.blr_x(X9);
    asm.ldr_x(X0, 31, 0);
    asm.ldr_x(X1, 31, 8);
    asm.ldr_x(X2, 31, 16);
    asm.ldr_x(30, 31, 24);
    asm.add_imm_x_sp(31, 31, 32);
}

/// `Rd = Rn op Rm` em double (`SubRev`/`DivRev` invertem os operandos,
/// como o `apply` do interpretador).
fn emit_fpu_binop(asm: &mut Asm, op: BinOp, rd: u32, rn: u32, rm: u32) {
    match op {
        BinOp::Add => asm.fadd_d(rd, rn, rm),
        BinOp::Sub => asm.fsub_d(rd, rn, rm),
        BinOp::Mul => asm.fmul_d(rd, rn, rm),
        BinOp::Div => asm.fdiv_d(rd, rn, rm),
        BinOp::SubRev => asm.fsub_d(rd, rm, rn),
        BinOp::DivRev => asm.fdiv_d(rd, rm, rn),
    }
}

/// Atualiza C0/C2/C3 do status word a partir do NZCV deixado por um `FCMP`.
///
/// `less`/`eq`/`unord` são os valores dos bits C para cada caso (0 = não
/// muda do padrão "maior"). O `CSEL` usa o NZCV vivo (nada o tocou desde
/// o `FCMP`). Destrói `X10`/`X11`/`X13`.
fn emit_fpu_set_cc(asm: &mut Asm, less: u32, eq: u32, unord: u32) {
    use crate::aarch64::cond::*;
    // W13 = bits C novos (padrão: maior → 0).
    asm.mov_imm_w(X13, 0);
    if less != 0 {
        asm.mov_imm_w(X10, less);
        asm.csel_w(X13, X10, X13, MI); // N=1 → menor
    }
    if eq != 0 {
        asm.mov_imm_w(X10, eq);
        asm.csel_w(X13, X10, X13, EQ); // Z=1 → igual
    }
    if unord != 0 {
        asm.mov_imm_w(X10, unord);
        asm.csel_w(X13, X10, X13, VS); // V=1 → não-ordenado (NaN)
    }
    // status = (status & ~0x4500) | W13
    asm.ldr_w(X11, X0, W_FPU_STATUS * 4);
    asm.mov_imm_w(X10, 0xBAFF); // ~(C0|C2|C3) & 0xFFFF
    asm.and_reg_w(X11, X11, X10);
    asm.orr_reg_w(X11, X11, X13);
    asm.str_w(X11, X0, W_FPU_STATUS * 4);
}

/// Atualiza C0/C3/C1 do status word com os 3 bits baixos do quociente de
/// `fprem`/`fprem1` (bit 0 → C0, bit 1 → C3, bit 2 → C1) e zera C2
/// (redução completa, como o interpretador).
///
/// `q_d` tem o quociente arredondado em `f64` (truncado no `fprem`,
/// meio-para-par no `fprem1`). O interpretador só usa os bits quando `q`
/// é finito e `|q| < 9e18` (`prem_quotient_bits` em `emu-cpu`); fora
/// disso as flags são 0. O `FCMP` com a constante decide: menor → MI;
/// NaN/inf/grande → não-MI → 0. O `fcvtzs` fora de faixa satura, mas o
/// `CSEL` descarta o valor nesses casos. Destrói X10/X11/X12/X13 e D3/D4
/// (e o NZCV — `Prem`/`Prem1` estão em `x87_uses_fcmp`).
fn emit_fpu_prem_flags(asm: &mut Asm, q_d: u32) {
    use crate::aarch64::cond::*;
    // |q| em D3; constante 9e18 em D4 (o MESMO f64 do literal do
    // interpretador — `9.0e18f64.to_bits()`).
    asm.fabs_d(3, q_d);
    asm.mov_imm_x64(X10, 9.0e18f64.to_bits());
    asm.fmov_d_x(4, X10);
    asm.fcmp_d(3, 4);
    // q_i64 = trunc(q); em faixa é exato (|q| < 9e18 < 2^63).
    asm.fcvtzs_x_d(X10, q_d);
    // X13 = bits C: o `ubfm` extrai o bit para a posição 0, então os
    // deslocamentos são os das posições C: bit0 → C0 (8), bit1 → C3 (14),
    // bit2 → C1 (9).
    asm.ubfm_w(X13, X10, 0, 0);
    asm.lsl_imm_w(X13, X13, 8);
    asm.ubfm_w(X12, X10, 1, 1);
    asm.lsl_imm_w(X12, X12, 14);
    asm.orr_reg_w(X13, X13, X12);
    asm.ubfm_w(X12, X10, 2, 2);
    asm.lsl_imm_w(X12, X12, 9);
    asm.orr_reg_w(X13, X13, X12);
    // Em faixa (|q| < 9e18, MI) → bits; fora → 0.
    asm.csel_w(X13, X13, XZR, MI);
    // status = (status & ~0x4700) | X13
    asm.ldr_w(X11, X0, W_FPU_STATUS * 4);
    asm.mov_imm_w(X10, 0xB8FF); // ~(C0|C1|C2|C3) & 0xFFFF
    asm.and_reg_w(X11, X11, X10);
    asm.orr_reg_w(X11, X11, X13);
    asm.str_w(X11, X0, W_FPU_STATUS * 4);
}

/// Lê um valor x87 da memória (`m`) para `Dd`, conforme `kind`.
/// O endereço efetivo vai para `X_EA` (via `emit_ea`); o guarda de fault
/// já foi emitido pelo `emit_insn`. Destrói `X3`/`X4` (EA) e `X_VAL`.
fn emit_fpu_load_mem(asm: &mut Asm, m: &MemOperand, kind: X87MemKind, d: u32) {
    emit_ea(asm, m, false);
    match kind {
        X87MemKind::F32 => {
            asm.ldr_s(d, X_EA, 0);
            asm.fcvt_d_s(d, d);
        }
        X87MemKind::F64 => {
            asm.ldr_d(d, X_EA, 0);
        }
        X87MemKind::I16 => {
            asm.ldrh_w(X_VAL, X_EA, 0);
            asm.sbfm_w(X_VAL, X_VAL, 0, 15);
            asm.scvtf_d_w(d, X_VAL);
        }
        X87MemKind::I32 => {
            asm.ldr_w(X_VAL, X_EA, 0);
            asm.scvtf_d_w(d, X_VAL);
        }
        X87MemKind::I64 => {
            asm.ldr_x(X_VAL, X_EA, 0);
            asm.scvtf_d_x(d, X_VAL);
        }
    }
}

/// Escreve `Dd` na memória (`m`), conforme `kind`. Destrói `X3`/`X4` (EA)
/// e `X_VAL` (e `D_TMP` para F32).
fn emit_fpu_store_mem(asm: &mut Asm, m: &MemOperand, kind: X87MemKind, d: u32) {
    emit_ea(asm, m, false);
    let size = match kind {
        X87MemKind::F32 => {
            asm.fcvt_s_d(D_TMP, d);
            asm.str_s(D_TMP, X_EA, 0);
            4
        }
        X87MemKind::F64 => {
            asm.str_d(d, X_EA, 0);
            8
        }
        X87MemKind::I16 => {
            asm.fcvtzs_w_d(X_VAL, d);
            asm.strh_w(X_VAL, X_EA, 0);
            2
        }
        X87MemKind::I32 => {
            asm.fcvtzs_w_d(X_VAL, d);
            asm.str_w(X_VAL, X_EA, 0);
            4
        }
        X87MemKind::I64 => {
            asm.fcvtzs_x_d(X_VAL, d);
            asm.str_x(X_VAL, X_EA, 0);
            8
        }
    };
    if !smc_skip_mem(m) {
        emit_smc_bump(asm, X3, size);
    }
}

/// `fxch st(i)`: troca st(0) e st(i) — valores E tags. Destrói
/// `X10`..`X14` e `D0`/`D1`.
fn emit_fpu_exchange(asm: &mut Asm, i: u32) {
    // phys(0) em W11, phys(i) em W12.
    asm.ldr_w(X11, X0, W_FPU_TOP * 4);
    asm.mov_reg_w(X12, X11);
    if i != 0 {
        asm.add_imm_w(X12, X12, i);
    }
    asm.ubfm_w(X12, X12, 0, 2); // (top+i) & 7
    asm.ubfm_w(X11, X11, 0, 2); // (top+i) & 7
                                // Carrega os valores e guarda trocado.
    asm.lsl_imm_w(X13, X11, 3);
    asm.add_imm_w(X13, X13, W_FPU_REGS * 4);
    asm.ldr_d_reg(D_VAL, X0, X13);
    asm.lsl_imm_w(X14, X12, 3);
    asm.add_imm_w(X14, X14, W_FPU_REGS * 4);
    asm.ldr_d_reg(D_VAL2, X0, X14);
    asm.str_d_reg(D_VAL2, X0, X13);
    asm.str_d_reg(D_VAL, X0, X14);
    // Troca as tags (bits phys0 e physi) via XOR:
    // x = ((tags>>a) ^ (tags>>b)) & 1; tags ^= (x<<a) | (x<<b).
    // Se os bits são iguais, x=0 e nada muda (trocar bits iguais é no-op).
    asm.ldr_w(X13, X0, W_FPU_TAGS * 4);
    asm.lsr_reg_w(X10, X13, X11);
    asm.lsr_reg_w(X14, X13, X12);
    asm.eor_reg_w(X10, X10, X14);
    asm.ubfm_w(X10, X10, 0, 0); // & 1
    asm.lsl_reg_w(X14, X10, X11);
    asm.eor_reg_w(X13, X13, X14);
    asm.lsl_reg_w(X14, X10, X12);
    asm.eor_reg_w(X13, X13, X14);
    asm.str_w(X13, X0, W_FPU_TAGS * 4);
}

/// Emite uma instrução x87. Pré-condição: `x87_supported(x)` (o tradutor
/// garante). O guarda de fault (se a instrução toca memória) já foi
/// emitido pelo `emit_insn`. A ordem das operações espelha o interpretador
/// (ler a memória antes de empilhar; escrever antes de desempilhar), para
/// o precise resume ser exato.
fn emit_x87(asm: &mut Asm, x: &X87) {
    asm.ea_invalidate_all();
    use X87::*;
    match x {
        Load { mem, kind } => {
            emit_fpu_load_mem(asm, mem, *kind, D_VAL);
            emit_fpu_push(asm, D_VAL);
        }
        Store { mem, kind, .. } => {
            emit_fpu_load(asm, 0, D_VAL);
            emit_fpu_store_mem(asm, mem, *kind, D_VAL);
        }
        StorePop { mem, kind, .. } => {
            emit_fpu_load(asm, 0, D_VAL);
            emit_fpu_store_mem(asm, mem, *kind, D_VAL);
            emit_fpu_pop(asm);
        }
        BinaryMem { op, mem, kind, pop } => {
            emit_fpu_load_mem(asm, mem, *kind, D_VAL2);
            emit_fpu_load(asm, 0, D_VAL);
            emit_fpu_binop(asm, *op, D_VAL, D_VAL, D_VAL2);
            emit_fpu_store(asm, 0, D_VAL);
            if *pop {
                emit_fpu_pop(asm);
            }
        }
        CompareMem { mem, kind, pop } => {
            emit_fpu_load_mem(asm, mem, *kind, D_VAL2);
            emit_fpu_load(asm, 0, D_VAL);
            asm.fcmp_d(D_VAL, D_VAL2);
            emit_fpu_set_cc(asm, FPU_C0, FPU_C3, FPU_C0 | FPU_C2);
            if *pop {
                emit_fpu_pop(asm);
            }
        }
        BinarySt { op, i, pop } => {
            emit_fpu_load(asm, *i as u32, D_VAL2);
            emit_fpu_load(asm, 0, D_VAL);
            emit_fpu_binop(asm, *op, D_VAL, D_VAL, D_VAL2);
            emit_fpu_store(asm, 0, D_VAL);
            if *pop {
                emit_fpu_pop(asm);
            }
        }
        BinaryStDest { op, i, rev } => {
            // st(i) = st(i) op st(0), ou st(i) = st(0) op st(i) se `rev`.
            emit_fpu_load(asm, *i as u32, D_VAL);
            emit_fpu_load(asm, 0, D_VAL2);
            if *rev {
                emit_fpu_binop(asm, *op, D_VAL2, D_VAL2, D_VAL);
                emit_fpu_store(asm, *i as u32, D_VAL2);
            } else {
                emit_fpu_binop(asm, *op, D_VAL, D_VAL, D_VAL2);
                emit_fpu_store(asm, *i as u32, D_VAL);
            }
        }
        BinaryStRev { op, i, pop } => {
            // st(0) = st(i) op st(0); com `pop` o resultado vai para
            // st(1) e desempilha (fsubp/fdivp).
            emit_fpu_load(asm, *i as u32, D_VAL);
            emit_fpu_load(asm, 0, D_VAL2);
            emit_fpu_binop(asm, *op, D_VAL, D_VAL, D_VAL2);
            if *pop {
                emit_fpu_store(asm, 1, D_VAL);
                emit_fpu_pop(asm);
            } else {
                emit_fpu_store(asm, 0, D_VAL);
            }
        }
        CompareSt { i, pops } => {
            emit_fpu_load(asm, *i as u32, D_VAL2);
            emit_fpu_load(asm, 0, D_VAL);
            asm.fcmp_d(D_VAL, D_VAL2);
            emit_fpu_set_cc(asm, FPU_C0, FPU_C3, FPU_C0 | FPU_C2);
            for _ in 0..*pops {
                emit_fpu_pop(asm);
            }
        }
        UCompareSt { i, pops } => {
            // `fucom`: mesma comparação que `fcom` (o interpretador usa
            // `compare` para ambos — a diferença real só aparece em #IA
            // com NaN SNaN, que o interpretador não distingue).
            emit_fpu_load(asm, *i as u32, D_VAL2);
            emit_fpu_load(asm, 0, D_VAL);
            asm.fcmp_d(D_VAL, D_VAL2);
            emit_fpu_set_cc(asm, FPU_C0, FPU_C3, FPU_C0 | FPU_C2);
            for _ in 0..*pops {
                emit_fpu_pop(asm);
            }
        }
        ComparePop2 => {
            emit_fpu_load(asm, 1, D_VAL2);
            emit_fpu_load(asm, 0, D_VAL);
            asm.fcmp_d(D_VAL, D_VAL2);
            emit_fpu_set_cc(asm, FPU_C0, FPU_C3, FPU_C0 | FPU_C2);
            emit_fpu_pop(asm);
            emit_fpu_pop(asm);
        }
        LoadSt(i) => {
            emit_fpu_load(asm, *i as u32, D_VAL);
            emit_fpu_push(asm, D_VAL);
        }
        Exchange(i) => emit_fpu_exchange(asm, *i as u32),
        StoreSt { i, pop } => {
            emit_fpu_load(asm, 0, D_VAL);
            if *i != 0 {
                emit_fpu_store(asm, *i as u32, D_VAL);
            }
            if *pop {
                emit_fpu_pop(asm);
            }
        }
        Free(i) => {
            emit_fpu_phys(asm, *i as u32);
            emit_fpu_zero_phys(asm);
            emit_fpu_tag_set(asm);
        }
        LoadConst(k) => {
            let bits = match k {
                1 => 1.0f64.to_bits(),
                2 => std::f64::consts::LOG2_10.to_bits(),
                3 => std::f64::consts::LOG2_E.to_bits(),
                4 => std::f64::consts::PI.to_bits(),
                5 => std::f64::consts::LOG10_2.to_bits(),
                6 => std::f64::consts::LN_2.to_bits(),
                _ => 0.0f64.to_bits(),
            };
            asm.mov_imm_x64(X10, bits);
            asm.fmov_d_x(D_VAL, X10);
            emit_fpu_push(asm, D_VAL);
        }
        Neg => {
            emit_fpu_load(asm, 0, D_VAL);
            asm.fneg_d(D_VAL, D_VAL);
            emit_fpu_store(asm, 0, D_VAL);
        }
        Abs => {
            emit_fpu_load(asm, 0, D_VAL);
            asm.fabs_d(D_VAL, D_VAL);
            emit_fpu_store(asm, 0, D_VAL);
        }
        Sqrt => {
            emit_fpu_load(asm, 0, D_VAL);
            asm.fsqrt_d(D_VAL, D_VAL);
            emit_fpu_store(asm, 0, D_VAL);
        }
        Round => {
            emit_fpu_load(asm, 0, D_VAL);
            asm.frinta_d(D_VAL, D_VAL);
            emit_fpu_store(asm, 0, D_VAL);
        }
        // Transcendentais via libm (mesma função que o interpretador —
        // ver `emit_libm_call`): o interpretador ignora o C2 de
        // fora-de-faixa do x87 real e só computa a função, então aqui
        // também não se toca no status word. `D8` é callee-saved: o
        // único valor vivo através de uma chamada (`sin` no `fsincos`).
        Sin => {
            emit_fpu_load(asm, 0, D_VAL);
            emit_libm_call(asm, W_LIBM_SIN);
            emit_fpu_store(asm, 0, D_VAL);
        }
        Cos => {
            emit_fpu_load(asm, 0, D_VAL);
            emit_libm_call(asm, W_LIBM_COS);
            emit_fpu_store(asm, 0, D_VAL);
        }
        Tan => {
            // `fptan`: st(0) = tan(st(0)); push 1.0.
            emit_fpu_load(asm, 0, D_VAL);
            emit_libm_call(asm, W_LIBM_TAN);
            emit_fpu_store(asm, 0, D_VAL);
            asm.mov_imm_x64(X10, 1.0f64.to_bits());
            asm.fmov_d_x(D_VAL, X10);
            emit_fpu_push(asm, D_VAL);
        }
        SinCos => {
            // `fsincos`: st(0) = sin(st(0)); push cos(st(0)). O `sin`
            // fica em D8 (callee-saved) enquanto o `cos` é chamado — mas
            // D8 é do CHAMADOR: salva/restaura na pilha do host, senão o
            // código gerado corrompe um valor vivo do chamador (o `fprem`
            // abaixo tinha o mesmo bug; ver o teste `x87_fprem`).
            emit_fpu_load(asm, 0, D_VAL);
            emit_libm_call(asm, W_LIBM_SIN);
            asm.sub_imm_x_sp(31, 31, 16);
            asm.str_d(8, 31, 0);
            asm.fmov_d_d(8, D_VAL);
            emit_fpu_load(asm, 0, D_VAL);
            emit_libm_call(asm, W_LIBM_COS);
            emit_fpu_push(asm, D_VAL);
            emit_fpu_store(asm, 1, 8);
            asm.ldr_d(8, 31, 0);
            asm.add_imm_x_sp(31, 31, 16);
        }
        Atan2 => {
            // `fpatan`: st(1) = atan2(st(1), st(0)); pop.
            emit_fpu_load(asm, 1, D_VAL);
            emit_fpu_load(asm, 0, D_VAL2);
            emit_libm_call(asm, W_LIBM_ATAN2);
            emit_fpu_store(asm, 1, D_VAL);
            emit_fpu_pop(asm);
        }
        Yl2x => {
            // `fyl2x`: st(1) = st(1) * log2(st(0)); pop.
            emit_fpu_load(asm, 0, D_VAL);
            emit_libm_call(asm, W_LIBM_LOG2);
            emit_fpu_load(asm, 1, D_VAL2);
            asm.fmul_d(D_VAL, D_VAL2, D_VAL);
            emit_fpu_store(asm, 1, D_VAL);
            emit_fpu_pop(asm);
        }
        F2xm1 => {
            // `f2xm1`: st(0) = 2^st(0) - 1.
            emit_fpu_load(asm, 0, D_VAL);
            emit_libm_call(asm, W_LIBM_EXP2);
            asm.mov_imm_x64(X10, 1.0f64.to_bits());
            asm.fmov_d_x(D_VAL2, X10);
            asm.fsub_d(D_VAL, D_VAL, D_VAL2);
            emit_fpu_store(asm, 0, D_VAL);
        }
        Scale => {
            // `fscale`: st(0) = st(0) * 2^trunc(st(1)), sem pop.
            emit_fpu_load(asm, 1, D_VAL);
            asm.frintz_d(D_VAL, D_VAL);
            emit_libm_call(asm, W_LIBM_EXP2);
            emit_fpu_load(asm, 0, D_VAL2);
            asm.fmul_d(D_VAL, D_VAL2, D_VAL);
            emit_fpu_store(asm, 0, D_VAL);
        }
        Prem => {
            // `fprem`: r = x % y (o `fmod` da MESMA libm do interpretador
            // — exato; `fmul`+`fsub` difeririam em 1 ulp) e q = trunc(x/y)
            // para as flags. O quociente vai para D8 (callee-saved)
            // enquanto o `fmod` é chamado.
            emit_fpu_load(asm, 0, D_VAL);
            emit_fpu_load(asm, 1, D_VAL2);
            asm.fdiv_d(D_TMP, D_VAL, D_VAL2);
            asm.frintz_d(D_TMP, D_TMP);
            // D8 é callee-saved e pertence ao CHAMADOR: salva/restaura
            // na pilha do host (sem isso o `fprem` corrompia um valor vivo
            // do chamador — o teste `x87_fprem` via o `expected_r` virar
            // o quociente 3.0).
            asm.sub_imm_x_sp(31, 31, 16);
            asm.str_d(8, 31, 0);
            asm.fmov_d_d(8, D_TMP);
            emit_libm_call(asm, W_LIBM_FMOD);
            emit_fpu_store(asm, 0, D_VAL);
            emit_fpu_prem_flags(asm, 8);
            asm.ldr_d(8, 31, 0);
            asm.add_imm_x_sp(31, 31, 16);
        }
        Prem1 => {
            // `fprem1`: q = round_ties_even(x/y) (`frintn`, modo fixo);
            // r = x - q*y (`fmul`+`fsub` separados — `fmsub` fundiria os
            // arredondamentos e diferiria do interpretador). Flags do
            // quociente via `emit_fpu_prem_flags`.
            emit_fpu_load(asm, 0, D_VAL);
            emit_fpu_load(asm, 1, D_VAL2);
            asm.fdiv_d(D_TMP, D_VAL, D_VAL2);
            asm.frintn_d(D_TMP, D_TMP);
            asm.fmul_d(3, D_TMP, D_VAL2);
            asm.fsub_d(D_VAL, D_VAL, 3);
            emit_fpu_store(asm, 0, D_VAL);
            emit_fpu_prem_flags(asm, D_TMP);
        }
        Test => {
            emit_fpu_load(asm, 0, D_VAL);
            asm.fcmpz_d(D_VAL);
            // ftst: NaN → nenhum bit (o interpretador mapeia NaN para
            // "nenhum" em `test()`).
            emit_fpu_set_cc(asm, FPU_C0, FPU_C3, 0);
        }
        Examine => {
            emit_fpu_load(asm, 0, D_VAL);
            asm.fcmpz_d(D_VAL);
            emit_fpu_set_cc(asm, FPU_C0, FPU_C3, FPU_C0 | FPU_C2);
        }
        StoreStatusAx => {
            // eax = (eax & 0xFFFF0000) | status (o status bruto, sem TOP
            // nos bits 11–13 — o interpretador nunca escreve o TOP lá).
            asm.ldr_w(X10, X0, 0);
            asm.lsr_imm_w(X10, X10, 16);
            asm.lsl_imm_w(X10, X10, 16);
            asm.ldr_w(X11, X0, W_FPU_STATUS * 4);
            asm.orr_reg_w(X10, X10, X11);
            asm.str_w(X10, X0, 0);
        }
        StoreStatusMem(m) => {
            emit_ea(asm, m, false);
            asm.ldr_w(X10, X0, W_FPU_STATUS * 4);
            asm.strh_w(X10, X_EA, 0);
            if !smc_skip_mem(m) {
                emit_smc_bump(asm, X3, 2);
            }
        }
        StoreControlMem(m) => {
            emit_ea(asm, m, false);
            asm.ldr_w(X10, X0, W_FPU_CONTROL * 4);
            asm.strh_w(X10, X_EA, 0);
            if !smc_skip_mem(m) {
                emit_smc_bump(asm, X3, 2);
            }
        }
        LoadControlMem(m) => {
            emit_ea(asm, m, false);
            asm.ldrh_w(X10, X_EA, 0);
            asm.str_w(X10, X0, W_FPU_CONTROL * 4);
        }
        IncStp => {
            asm.ldr_w(X11, X0, W_FPU_TOP * 4);
            asm.add_imm_w(X11, X11, 1);
            asm.ubfm_w(X11, X11, 0, 2); // (top+i) & 7
            asm.str_w(X11, X0, W_FPU_TOP * 4);
        }
        DecStp => {
            asm.ldr_w(X11, X0, W_FPU_TOP * 4);
            asm.sub_imm_w(X11, X11, 1);
            asm.ubfm_w(X11, X11, 0, 2); // (top+i) & 7
            asm.str_w(X11, X0, W_FPU_TOP * 4);
        }
        Nop => {}
        // Formas `faddp/fsubp/fmulp/fdivp` (e as `r`): st(i) =
        // st(0) op st(i) (ou st(i) op st(0)), depois pop.
        BinaryPAdd(i) | BinaryPMul(i) | BinaryPSubR(i) | BinaryPSub(i) | BinaryPDivR(i)
        | BinaryPDiv(i) => {
            let (op, rev) = match x {
                BinaryPAdd(_) => (BinOp::Add, false),
                BinaryPMul(_) => (BinOp::Mul, false),
                BinaryPSubR(_) => (BinOp::Sub, false),
                BinaryPSub(_) => (BinOp::Sub, true),
                BinaryPDivR(_) => (BinOp::Div, false),
                BinaryPDiv(_) => (BinOp::Div, true),
                _ => unreachable!(),
            };
            emit_fpu_load(asm, 0, D_VAL);
            emit_fpu_load(asm, *i as u32, D_VAL2);
            if rev {
                emit_fpu_binop(asm, op, D_VAL2, D_VAL2, D_VAL);
                emit_fpu_store(asm, *i as u32, D_VAL2);
            } else {
                emit_fpu_binop(asm, op, D_VAL, D_VAL, D_VAL2);
                emit_fpu_store(asm, *i as u32, D_VAL);
            }
            emit_fpu_pop(asm);
        }
        CompareInt { i, pop, .. } => {
            // `fcomi`/`fucomi` (rodada 11): compara st(0) com st(i) e grava
            // as flags em EFLAGS via `KIND_FCOMI` — `W_RES` = CF(1)|ZF(64)
            // a partir do NZCV do `FCMP` (mesmo padrão do COMIS, ver
            // `emit_sse`): CF = CC|VS, ZF = EQ&!VS, PF=OF=0. É a semântica
            // do interpretador (`compare_values` mapeia NaN para `Less`:
            // CF=1, ZF=0, PF=0) — NÃO a do hardware (unordered daria
            // CF=ZF=PF=1). SF/AF são preservados pelo `flags_to_x86`.
            // `unord` é ignorado, como no interpretador (a diferença real
            // fcomi/fucomi só aparece em #IA com SNaN, que não modelamos).
            emit_fpu_load(asm, *i as u32, D_VAL2);
            emit_fpu_load(asm, 0, D_VAL);
            asm.fcmp_d(D_VAL, D_VAL2);
            use crate::aarch64::cond;
            // X14 = CF: 1 se CC (!C, menor) ou VS (NaN).
            asm.mov_imm_w(X11, 1);
            asm.csel_w(X14, X11, 31, cond::CC);
            asm.csel_w(X14, X11, X14, cond::VS);
            // X12 = ZF: 64 se EQ (igual) e não-VS (ordenado).
            asm.mov_imm_w(X11, 64);
            asm.csel_w(X12, X11, 31, cond::EQ);
            asm.csel_w(X12, 31, X12, cond::VS);
            asm.orr_reg_w(X10, X12, X14);
            asm.str_w(X10, X0, W_RES * 4);
            asm.mov_imm_w(X10, KIND_FCOMI);
            asm.str_w(X10, X0, W_KIND * 4);
            store_flag_size(asm, 4);
            if *pop {
                emit_fpu_pop(asm);
            }
        }
    }
}

/// A instrução seguinte sobrescreve TODOS os slots de metadados de flags
/// (KIND/RES, e OPA/OPB quando o kind dela os lê) sem ler os do setter
/// anterior, sem tocar memória (fault nela retomaria com as flags do
/// setter anterior — cujas stores pulamos) e sem poder terminar o bloco
/// antes de emitir (shifts por CL/0 não contam: por CL o bloco quebra
/// antes; por 0 não mexem em flags).
fn insn_overwrites_flag_meta(insn: &Insn) -> bool {
    let shift_zero = |c: &ShiftCount| matches!(c, ShiftCount::Imm(v) if (*v & 31) == 0);
    let prim = match insn {
        Insn::Add { .. }
        | Insn::Sub { .. }
        | Insn::And { .. }
        | Insn::Or { .. }
        | Insn::Xor { .. }
        | Insn::Cmp { .. }
        | Insn::Test { .. }
        | Insn::Neg(_) => true,
        Insn::Shl { count, .. } | Insn::Shr { count, .. } | Insn::Sar { count, .. } => {
            matches!(count, ShiftCount::One | ShiftCount::Imm(_)) && !shift_zero(count)
        }
        // `bt*`/`bsf` sempre escrevem W_RES/W_KIND (meta anterior morta).
        Insn::BitTest { .. } | Insn::BitScan { .. } => true,
        _ => false,
    };
    prim && !insn_touches_mem(insn)
}

/// A instrução é um setter de flags cujas stores de metadados pulamos
/// quando a seguinte sobrescreve tudo (ver `insn_overwrites_flag_meta`).
fn insn_is_flag_setter(insn: &Insn) -> bool {
    matches!(
        insn,
        Insn::Add { .. }
            | Insn::Sub { .. }
            | Insn::And { .. }
            | Insn::Or { .. }
            | Insn::Xor { .. }
            | Insn::Cmp { .. }
            | Insn::Test { .. }
            | Insn::Adc { .. }
            | Insn::Sbb { .. }
            | Insn::Inc(_)
            | Insn::Dec(_)
            | Insn::Neg(_)
            | Insn::Shl { .. }
            | Insn::Shr { .. }
            | Insn::Sar { .. }
            | Insn::Imul { .. }
    )
}

/// Emite `idiv r/m` espelhando o interpretador (ACHADO-002): size1 =
/// AX i16 / i8 sinal-estendido -> AL/AH; size2 = DX:AX i32 / i16 ->
/// AX/DX; size4 = EDX:EAX i64 / i32 -> EAX/EDX. Devolve as posicoes
/// dos desvios de saida (divisor zero e overflow de quociente) — os
/// stubs registrados pelo chamador fazem o interpretador levantar o
/// #DE exatamente como sem JIT, e nenhum registrador guest foi
/// escrito antes deles. Nao toca em flags (CBZ/CBNZ/SDIV/EOR nao
/// setam NZCV). O SDIV do AArch64 nao trapeia: div/0 devolve 0 (o
/// CBZ sai antes) e INT_MIN/-1 devolve INT_MIN (o check de faixa do
/// quociente desvia p/ o stub).
fn emit_idiv(asm: &mut Asm, src: &Operand, regalloc: bool) -> Vec<usize> {
    let size = op_size(src).unwrap_or(4);
    let mut branches = Vec::new();
    let dv = load_op_scratch(asm, src, X_VAL2, regalloc);
    match size {
        1 => {
            asm.sbfm_w(X12, dv, 0, 7); // divisor i8 sinal-estendido
            branches.push(asm.len());
            asm.cbz_w(X12, 0);
            let ax = load_op_scratch(asm, &Operand::Reg32(0), X_VAL, regalloc);
            asm.sbfm_w(X10, ax, 0, 15); // dividendo AX i16
            asm.sdiv_w(X11, X10, X12);
            // Quociente fora de i8 -> #DE no interpretador.
            asm.sbfm_w(X13, X11, 0, 7);
            asm.eor_reg_w(X13, X13, X11);
            branches.push(asm.len());
            asm.cbnz_w(X13, 0);
            asm.mul_w(X13, X11, X12);
            asm.sub_reg_w(X13, X10, X13);
            store_op(asm, &Operand::Reg8(0), X11, regalloc); // AL
            store_op(asm, &Operand::Reg8(4), X13, regalloc); // AH
        }
        2 => {
            asm.sbfm_w(X12, dv, 0, 15); // divisor i16 sinal-estendido
            branches.push(asm.len());
            asm.cbz_w(X12, 0);
            let lo = load_op_scratch(asm, &Operand::Reg32(0), X_VAL, regalloc);
            asm.ubfm_w(X10, lo, 0, 15);
            let hi = load_op_scratch(asm, &Operand::Reg32(2), X_VAL, regalloc);
            asm.ubfm_w(X13, hi, 0, 15);
            asm.lsl_imm_w(X13, X13, 16);
            asm.orr_reg_w(X10, X10, X13);
            asm.sbfm_w(X10, X10, 0, 31); // dividendo DX:AX i32
            asm.sdiv_w(X11, X10, X12);
            asm.sbfm_w(X13, X11, 0, 15);
            asm.eor_reg_w(X13, X13, X11);
            branches.push(asm.len());
            asm.cbnz_w(X13, 0);
            asm.mul_w(X13, X11, X12);
            asm.sub_reg_w(X13, X10, X13);
            store_op(asm, &Operand::Reg16(0), X11, regalloc); // AX
            store_op(asm, &Operand::Reg16(2), X13, regalloc); // DX
        }
        _ => {
            asm.sbfm_x(X12, dv, 0, 31); // divisor i32 -> i64 com sinal
            branches.push(asm.len());
            asm.cbz_w(X12, 0);
            let hi = load_op_scratch(asm, &Operand::Reg32(2), X_VAL, regalloc);
            asm.lsl_imm_x(X10, hi, 32);
            let lo = load_op_scratch(asm, &Operand::Reg32(0), X_VAL, regalloc);
            asm.orr_reg_x(X10, X10, lo); // dividendo EDX:EAX i64
            asm.sdiv_x(X11, X10, X12);
            asm.sbfm_x(X13, X11, 0, 31);
            asm.eor_reg_x(X13, X13, X11);
            branches.push(asm.len());
            asm.cbnz_x(X13, 0);
            asm.mul_x(X13, X11, X12);
            asm.sub_reg_x(X13, X10, X13);
            store_op(asm, &Operand::Reg32(0), X11, regalloc);
            store_op(asm, &Operand::Reg32(2), X13, regalloc);
        }
    }
    branches
}

/// Meta de mul/imul de 1 operando: so CF/OF mudam (reconstrucao no host).
fn emit_mul_meta(asm: &mut Asm, aa: u32, bb: u32, kind: u32, size: u32) {
    asm.str_w(aa, X0, W_OPA * 4);
    asm.str_w(bb, X0, W_OPB * 4);
    asm.mov_imm_w(X10, kind);
    asm.str_w(X10, X0, W_KIND * 4);
    store_flag_size(asm, size);
}

/// `mul r/m` espelhando o interpretador. Produto fora de X10 nos
/// stores Reg8/Reg16 (o store_op usa X10 como mascara).
fn emit_mul(asm: &mut Asm, src: &Operand, regalloc: bool, meta_dead: bool) {
    let size = op_size(src).unwrap_or(4);
    match size {
        1 => {
            let aa = load_op_scratch(asm, &Operand::Reg8(0), X_VAL, regalloc);
            let bb = load_op_scratch(asm, src, X_VAL2, regalloc);
            asm.mul_w(X11, aa, bb);
            if !meta_dead {
                emit_mul_meta(asm, aa, bb, KIND_MUL, 1);
            }
            store_op(asm, &Operand::Reg16(0), X11, regalloc);
        }
        2 => {
            let aa = load_op_scratch(asm, &Operand::Reg16(0), X_VAL, regalloc);
            let bb = load_op_scratch(asm, src, X_VAL2, regalloc);
            asm.mul_w(X11, aa, bb);
            if !meta_dead {
                emit_mul_meta(asm, aa, bb, KIND_MUL, 2);
            }
            asm.lsr_imm_w(X13, X11, 16);
            store_op(asm, &Operand::Reg16(0), X11, regalloc);
            store_op(asm, &Operand::Reg16(2), X13, regalloc);
        }
        _ => {
            let aa = load_op_scratch(asm, &Operand::Reg32(0), X_VAL, regalloc);
            let bb = load_op_scratch(asm, src, X_VAL2, regalloc);
            // Meta ANTES do produto: emit_mul_meta usa X10 de scratch.
            if !meta_dead {
                emit_mul_meta(asm, aa, bb, KIND_MUL, 4);
            }
            asm.umull_x(X10, aa, bb);
            asm.lsr_imm_x(X11, X10, 32);
            store_op(asm, &Operand::Reg32(0), X10, regalloc);
            store_op(asm, &Operand::Reg32(2), X11, regalloc);
        }
    }
}

/// `imul r/m` (1 operando) espelhando o interpretador.
fn emit_imul1(asm: &mut Asm, src: &Operand, regalloc: bool, meta_dead: bool) {
    let size = op_size(src).unwrap_or(4);
    match size {
        1 => {
            let aa = load_op_scratch(asm, &Operand::Reg8(0), X_VAL, regalloc);
            asm.sbfm_w(aa, aa, 0, 7);
            let bb = load_op_scratch(asm, src, X_VAL2, regalloc);
            asm.sbfm_w(bb, bb, 0, 7);
            asm.mul_w(X11, aa, bb);
            if !meta_dead {
                emit_mul_meta(asm, aa, bb, KIND_IMUL, 1);
            }
            store_op(asm, &Operand::Reg16(0), X11, regalloc);
        }
        2 => {
            let aa = load_op_scratch(asm, &Operand::Reg16(0), X_VAL, regalloc);
            asm.sbfm_w(aa, aa, 0, 15);
            let bb = load_op_scratch(asm, src, X_VAL2, regalloc);
            asm.sbfm_w(bb, bb, 0, 15);
            asm.mul_w(X11, aa, bb);
            if !meta_dead {
                emit_mul_meta(asm, aa, bb, KIND_IMUL, 2);
            }
            asm.asr_imm_w(X13, X11, 16);
            store_op(asm, &Operand::Reg16(0), X11, regalloc);
            store_op(asm, &Operand::Reg16(2), X13, regalloc);
        }
        _ => {
            let eax_c = load_op_scratch(asm, &Operand::Reg32(0), X_VAL, regalloc);
            let bb_c = load_op_scratch(asm, src, X_VAL2, regalloc);
            if !meta_dead {
                emit_mul_meta(asm, eax_c, bb_c, KIND_IMUL, 4);
            }
            asm.sbfm_x(X12, eax_c, 0, 31);
            asm.sbfm_x(X11, bb_c, 0, 31);
            asm.smull_x(X10, X12, X11);
            asm.sbfm_x(X13, X10, 32, 63);
            store_op(asm, &Operand::Reg32(0), X10, regalloc);
            store_op(asm, &Operand::Reg32(2), X13, regalloc);
        }
    }
}

/// `div r/m` espelhando o interpretador (ACHADO-002): size1 = AX ->
/// AL/AH; size2 = DX:AX -> AX/DX; size4 = EDX:EAX -> EAX/EDX.
/// Devolve as posicoes dos desvios de saida (divisor zero e overflow
/// de quociente) p/ os stubs do chamador; nenhum registrador guest
/// foi escrito antes deles e o NZCV nao e tocado.
fn emit_div(asm: &mut Asm, src: &Operand, regalloc: bool) -> Vec<usize> {
    let size = op_size(src).unwrap_or(4);
    let mut branches = Vec::new();
    let dv = load_op_scratch(asm, src, X_VAL2, regalloc);
    asm.mov_reg_w(X12, dv); // divisor zero-estendido
    branches.push(asm.len());
    asm.cbz_w(X12, 0);
    match size {
        1 => {
            let ax = load_op_scratch(asm, &Operand::Reg32(0), X_VAL, regalloc);
            asm.ubfm_w(X10, ax, 0, 15); // dividendo AX
            asm.udiv_w(X11, X10, X12);
            asm.lsr_imm_w(X13, X11, 8);
            branches.push(asm.len());
            asm.cbnz_w(X13, 0);
            asm.mul_w(X13, X11, X12);
            asm.sub_reg_w(X13, X10, X13);
            store_op(asm, &Operand::Reg8(0), X11, regalloc); // AL
            store_op(asm, &Operand::Reg8(4), X13, regalloc); // AH
        }
        2 => {
            let lo = load_op_scratch(asm, &Operand::Reg32(0), X_VAL, regalloc);
            asm.ubfm_w(X10, lo, 0, 15);
            let hi = load_op_scratch(asm, &Operand::Reg32(2), X_VAL, regalloc);
            asm.ubfm_w(X13, hi, 0, 15);
            asm.lsl_imm_w(X13, X13, 16);
            asm.orr_reg_w(X10, X10, X13); // dividendo DX:AX
            asm.udiv_w(X11, X10, X12);
            asm.lsr_imm_w(X13, X11, 16);
            branches.push(asm.len());
            asm.cbnz_w(X13, 0);
            asm.mul_w(X13, X11, X12);
            asm.sub_reg_w(X13, X10, X13);
            store_op(asm, &Operand::Reg16(0), X11, regalloc); // AX
            store_op(asm, &Operand::Reg16(2), X13, regalloc); // DX
        }
        _ => {
            let hi = load_op_scratch(asm, &Operand::Reg32(2), X_VAL, regalloc);
            asm.lsl_imm_x(X10, hi, 32);
            let lo = load_op_scratch(asm, &Operand::Reg32(0), X_VAL, regalloc);
            asm.orr_reg_x(X10, X10, lo); // dividendo EDX:EAX
            asm.udiv_x(X11, X10, X12);
            asm.lsr_imm_x(X13, X11, 32);
            branches.push(asm.len());
            asm.cbnz_w(X13, 0);
            asm.mul_x(X13, X11, X12);
            asm.sub_reg_x(X13, X10, X13);
            store_op(asm, &Operand::Reg32(0), X11, regalloc);
            store_op(asm, &Operand::Reg32(2), X13, regalloc);
        }
    }
    branches
}

/// Escreve 4 constantes nos GPRs na ordem dos índices (eax, ecx, edx,
/// ebx) via `store_op`, que respeita o regalloc. Usado pelo `cpuid`.
fn store_gpr_consts(asm: &mut Asm, vals: [u32; 4], regalloc: bool) {
    for (i, v) in vals.iter().enumerate() {
        asm.mov_imm_w(X_VAL, *v);
        store_op(asm, &Operand::Reg32(i as u8), X_VAL, regalloc);
    }
}

fn emit_insn(
    asm: &mut Asm,
    insn: &Insn,
    delta: u32,
    count_before: u32,
    regalloc: bool,
    dirty: u32,
    meta_dead: bool,
) {
    // Guarda de fault: antes de qualquer acesso à memória do guest, grava
    // o offset desta instrução e quantas instruções já foram completadas.
    // Se o acesso faltar, `run_block` retoma exatamente aqui, com o estado
    // parcial já sincronizado (precise resume). Ver o design em
    // `out/validate-render/jit-speed-findings.md` §2.
    if insn_touches_mem(insn) {
        emit_fault_guard(asm, delta, count_before, dirty, regalloc);
    }
    match insn {
        Insn::Nop => {}
        Insn::Mov { dst, src } => {
            let r = load_op(asm, src, X_VAL, regalloc);
            store_op(asm, dst, r, regalloc);
        }
        Insn::Xchg { a, b } => {
            // `store_op` exige o valor em X_VAL e usa X_VAL2/X10 de
            // rascunho (ver o contrato no `store_op`): o primeiro valor
            // fica em X11, fora do caminho dos dois stores. `load_op`
            // pode devolver o host reg alocado (X19..X22) em vez do
            // destino pedido, e o primeiro store o sobrescreveria — por
            // isso os dois valores são forçados para X11/X_VAL.
            let va = load_op_scratch(asm, a, X11, regalloc);
            let vb = load_op_scratch(asm, b, X_VAL, regalloc);
            debug_assert_eq!(va, X11);
            debug_assert_eq!(vb, X_VAL);
            store_op(asm, a, vb, regalloc);
            store_op(asm, b, va, regalloc);
        }
        Insn::Add { dst, src } | Insn::Sub { dst, src } => {
            let (shift, bits) = top_shift(dst);
            let byte = shift != 0;
            let rd = load_op(asm, dst, X_VAL, regalloc);
            let rs = load_op(asm, src, X_VAL2, regalloc);
            if byte {
                // Byte no topo: N=SF, Z, C=CF e V=OF do host passam a ser os
                // do x86 de 8 bits (o carry para fora do bit 31 é o carry
                // para fora do bit 7; idem o V, carry-in do bit 31 = do 7).
                // Os metadados de flags guardam os bytes SEM deslocar — o
                // `flags_to_x86` reconstrói AF/PF com `size = 1`.
                asm.ubfm_w(rd, rd, 0, bits);
                asm.ubfm_w(rs, rs, 0, bits);
            }
            if !meta_dead {
                asm.str_w(rd, X0, W_OPA * 4);
                asm.str_w(rs, X0, W_OPB * 4);
            }
            if byte {
                asm.lsl_imm_w(rd, rd, shift);
                asm.lsl_imm_w(rs, rs, shift);
            }
            if matches!(insn, Insn::Add { .. }) {
                asm.adds_reg_w(rd, rd, rs);
            } else {
                asm.subs_reg_w(rd, rd, rs);
            }
            if byte {
                // Resultado sem deslocar nos metadados; o valor guardado
                // volta ao byte baixo para o `store_op`.
                if !meta_dead {
                    asm.lsr_imm_w(X10, rd, shift);
                    asm.str_w(X10, X0, W_RES * 4);
                    let kind = match (matches!(insn, Insn::Add { .. }), shift) {
                        (true, 24) => KIND_ADD8,
                        (true, _) => KIND_ADD16,
                        (false, 24) => KIND_SUB8,
                        (false, _) => KIND_SUB16,
                    };
                    asm.mov_imm_w(X10, kind);
                    asm.str_w(X10, X0, W_KIND * 4);
                }
                asm.lsr_imm_w(rd, rd, shift);
                store_op(asm, dst, rd, regalloc);
                return;
            }
            // Metadados de flags ANTES do store: se o destino for memória e
            // o store faltar, o interpretador já teria as flags novas (ele
            // calcula as flags antes de escrever o destino).
            if !meta_dead {
                asm.str_w(rd, X0, W_RES * 4);
                let kind = if matches!(insn, Insn::Add { .. }) {
                    KIND_ADD
                } else {
                    KIND_SUB
                };
                asm.mov_imm_w(X10, kind);
                asm.str_w(X10, X0, W_KIND * 4);
                store_flag_size(asm, op_size(dst).unwrap_or(4));
            }
            store_op(asm, dst, rd, regalloc);
        }
        Insn::And { dst, src } | Insn::Or { dst, src } | Insn::Xor { dst, src } => {
            let (shift, bits) = top_shift(dst);
            let byte = shift != 0;
            let rd = load_op(asm, dst, X_VAL, regalloc);
            let rs = load_op(asm, src, X_VAL2, regalloc);
            if byte {
                asm.ubfm_w(rd, rd, 0, bits);
                asm.ubfm_w(rs, rs, 0, bits);
                asm.lsl_imm_w(rd, rd, shift);
                asm.lsl_imm_w(rs, rs, shift);
            }
            match insn {
                Insn::And { .. } => asm.ands_reg_w(rd, rd, rs),
                Insn::Or { .. } => asm.orr_reg_w(rd, rd, rs),
                _ => asm.eor_reg_w(rd, rd, rs),
            }
            // `orr`/`eor` de registrador deslocado NÃO têm forma com S no
            // AArch64: o NZCV ficaria obsoleto para o `jcc` seguinte.
            // `ANDS tmp, res, res` reproduz exatamente as flags x86 das
            // lógicas (N/Z do resultado, C=V=0) — no modo byte o resultado
            // ainda está no topo, então N=SF e Z valem para os 8 bits.
            if !matches!(insn, Insn::And { .. }) {
                asm.ands_reg_w(X10, rd, rd);
            }
            if byte {
                if !meta_dead {
                    asm.lsr_imm_w(X10, rd, shift);
                    asm.str_w(X10, X0, W_RES * 4);
                    asm.mov_imm_w(
                        X10,
                        if shift == 24 {
                            KIND_LOGIC8
                        } else {
                            KIND_LOGIC16
                        },
                    );
                    asm.str_w(X10, X0, W_KIND * 4);
                    store_flag_size(asm, op_size(dst).unwrap_or(4));
                }
                asm.lsr_imm_w(rd, rd, shift);
            } else if !meta_dead {
                asm.str_w(rd, X0, W_RES * 4);
                asm.mov_imm_w(X10, KIND_LOGIC);
                asm.str_w(X10, X0, W_KIND * 4);
                store_flag_size(asm, op_size(dst).unwrap_or(4));
            }
            store_op(asm, dst, rd, regalloc);
        }
        Insn::Cmp { dst, src } => {
            let (shift, bits) = top_shift(dst);
            let byte = shift != 0;
            let rd = load_op_scratch(asm, dst, X_VAL, regalloc);
            let rs = load_op(asm, src, X_VAL2, regalloc);
            if byte {
                asm.ubfm_w(rd, rd, 0, bits);
                asm.ubfm_w(rs, rs, 0, bits);
            }
            if !meta_dead {
                asm.str_w(rd, X0, W_OPA * 4);
                asm.str_w(rs, X0, W_OPB * 4);
            }
            if byte {
                asm.lsl_imm_w(rd, rd, shift);
                asm.lsl_imm_w(rs, rs, shift);
            }
            asm.subs_reg_w(rd, rd, rs);
            if byte {
                if !meta_dead {
                    asm.lsr_imm_w(X10, rd, shift);
                    asm.str_w(X10, X0, W_RES * 4);
                    asm.mov_imm_w(X10, if shift == 24 { KIND_SUB8 } else { KIND_SUB16 });
                }
            } else if !meta_dead {
                asm.str_w(X_VAL, X0, W_RES * 4);
                asm.mov_imm_w(X10, KIND_SUB);
            }
            if !meta_dead {
                asm.str_w(X10, X0, W_KIND * 4);
                store_flag_size(asm, op_size(dst).unwrap_or(4));
            }
        }
        Insn::Test { dst, src } => {
            let (shift, bits) = top_shift(dst);
            let byte = shift != 0;
            let rd = load_op_scratch(asm, dst, X_VAL, regalloc);
            let rs = load_op(asm, src, X_VAL2, regalloc);
            if byte {
                asm.ubfm_w(rd, rd, 0, bits);
                asm.ubfm_w(rs, rs, 0, bits);
                asm.lsl_imm_w(rd, rd, shift);
                asm.lsl_imm_w(rs, rs, shift);
            }
            asm.ands_reg_w(rd, rd, rs);
            if byte {
                if !meta_dead {
                    asm.lsr_imm_w(X10, rd, shift);
                    asm.str_w(X10, X0, W_RES * 4);
                    asm.mov_imm_w(
                        X10,
                        if shift == 24 {
                            KIND_LOGIC8
                        } else {
                            KIND_LOGIC16
                        },
                    );
                }
            } else if !meta_dead {
                asm.str_w(X_VAL, X0, W_RES * 4);
                asm.mov_imm_w(X10, KIND_LOGIC);
            }
            if !meta_dead {
                asm.str_w(X10, X0, W_KIND * 4);
                store_flag_size(asm, op_size(dst).unwrap_or(4));
            }
        }
        Insn::Inc(op) | Insn::Dec(op) => {
            let (shift, bits) = top_shift(op);
            let byte = shift != 0;
            let r = load_op(asm, op, X_VAL, regalloc);
            let inc = matches!(insn, Insn::Inc(_));
            if byte {
                asm.ubfm_w(r, r, 0, bits);
            }
            if !meta_dead {
                asm.str_w(r, X0, W_OPA * 4);
                asm.mov_imm_w(X10, 1);
                asm.str_w(X10, X0, W_OPB * 4);
            }
            if byte {
                // Byte no topo: `ADDS`/`SUBS` de `1<<24` reproduz N/Z/V de
                // 8 bits (o C do host é ignorado — o `flags_to_x86`
                // preserva o CF de entrada, como no x86).
                asm.lsl_imm_w(r, r, shift);
                asm.mov_imm_w(X10, 1 << shift);
                if inc {
                    asm.adds_reg_w(r, r, X10);
                } else {
                    asm.subs_reg_w(r, r, X10);
                }
                if !meta_dead {
                    asm.lsr_imm_w(X10, r, shift);
                    asm.str_w(X10, X0, W_RES * 4);
                    asm.mov_imm_w(
                        X10,
                        match (inc, shift) {
                            (true, 24) => KIND_INC8,
                            (true, _) => KIND_INC16,
                            (false, 24) => KIND_DEC8,
                            (false, _) => KIND_DEC16,
                        },
                    );
                    asm.str_w(X10, X0, W_KIND * 4);
                    store_flag_size(asm, op_size(op).unwrap_or(4));
                }
                asm.lsr_imm_w(r, r, shift);
                store_op(asm, op, r, regalloc);
                return;
            }
            if inc {
                asm.adds_imm_w(r, r, 1);
            } else {
                asm.subs_imm_w(r, r, 1);
            }
            if !meta_dead {
                asm.str_w(r, X0, W_RES * 4);
                asm.mov_imm_w(X10, if inc { KIND_INC } else { KIND_DEC });
                asm.str_w(X10, X0, W_KIND * 4);
                store_flag_size(asm, op_size(op).unwrap_or(4));
            }
            store_op(asm, op, r, regalloc);
        }
        Insn::Neg(op) => {
            // `neg x` = `0 - x`: flags de subtração (kind SUB/SUB8 com
            // `a = 0`); o `SUBS` deixa o NZCV no mapeamento `Sub`.
            let (shift, bits) = top_shift(op);
            let byte = shift != 0;
            let r = load_op(asm, op, X_VAL, regalloc);
            if byte {
                asm.ubfm_w(r, r, 0, bits);
            }
            if !meta_dead {
                asm.mov_imm_w(X10, 0);
                asm.str_w(X10, X0, W_OPA * 4);
                asm.str_w(r, X0, W_OPB * 4);
            }
            if byte {
                asm.lsl_imm_w(r, r, shift);
            }
            asm.mov_imm_w(X_VAL2, 0);
            asm.subs_reg_w(r, X_VAL2, r);
            if byte {
                if !meta_dead {
                    asm.lsr_imm_w(X10, r, shift);
                    asm.str_w(X10, X0, W_RES * 4);
                    asm.mov_imm_w(X10, if shift == 24 { KIND_SUB8 } else { KIND_SUB16 });
                }
                asm.lsr_imm_w(r, r, shift);
            } else if !meta_dead {
                asm.str_w(r, X0, W_RES * 4);
                asm.mov_imm_w(X10, KIND_SUB);
            }
            if !meta_dead {
                asm.str_w(X10, X0, W_KIND * 4);
                store_flag_size(asm, op_size(op).unwrap_or(4));
            }
            store_op(asm, op, r, regalloc);
        }
        Insn::Not(op) => {
            // Sem flags: `~x` via `EOR` com tudo-1 (o `store_op` mascara
            // para o tamanho do destino).
            let r = load_op(asm, op, X_VAL, regalloc);
            asm.mov_imm_w(X_VAL2, 0xFFFF_FFFF);
            asm.eor_reg_w(r, r, X_VAL2);
            store_op(asm, op, r, regalloc);
        }
        Insn::Shl { dst, count } | Insn::Shr { dst, count } | Insn::Sar { dst, count } => {
            // Contagem efetiva (o interpretador mascara com & 31). Por CL
            // (bucket `shift` = 119,814 exec na corrida): contagem de
            // ECX&31 em X12 em runtime; LSLV/LSRV/ASRV nao setam flags —
            // CF/OF/SF/ZF/PF/AF vem da meta (set_shift_flags com n=0
            // preserva as flags, como o interpretador).
            let by_cl = matches!(count, ShiftCount::Cl);
            let n = match count {
                ShiftCount::One => 1,
                ShiftCount::Imm(v) => (*v as u32) & 31,
                ShiftCount::Cl => 0,
            };
            let dir = if matches!(insn, Insn::Shl { .. }) {
                0
            } else if matches!(insn, Insn::Shr { .. }) {
                1
            } else {
                2
            };
            if n == 0 && !by_cl {
                // Sem efeito em valor nem flags. Para destino em memória o
                // load/store ainda é necessário (o endereço pode faltar);
                // para registrador é um no-op total.
                if is_mem(dst) {
                    let r = load_op(asm, dst, X_VAL, regalloc);
                    store_op(asm, dst, r, regalloc);
                }
            } else {
                let r = load_op(asm, dst, X_VAL, regalloc);
                // 8/16 bits: valor no topo (`<<24`/`<<16`), como no
                // ALU8/16 — SF/ZF/CF/OF do host viram os de 8/16 bits
                // (o SAR estende do bit de sinal, que vira o bit 31).
                // Metadados sem deslocar.
                let top_shift_amt = top_shift(dst).0;
                if by_cl {
                    // ECX (slot 1) & 31 -> X12 (copia: ECX pode ser o
                    // destino do shift e nao muda ate o shift).
                    let rcx = load_op(asm, &Operand::Reg32(1), X_VAL2, regalloc);
                    asm.mov_reg_w(X12, rcx);
                    asm.ubfm_w(X12, X12, 0, 4);
                }
                // Valor original e contagem para o cálculo de CF/OF no host.
                // Por CL com contagem runtime 0, as flags ficam as do setter
                // anterior: os stores de meta sao pulados (CBZ) e a meta
                // anterior (kind/operandos) e preservada.
                if !meta_dead {
                    let mut skip_meta1 = None;
                    if by_cl {
                        skip_meta1 = Some(asm.len());
                        asm.cbz_w(X12, 0);
                    }
                    asm.str_w(r, X0, W_OPA * 4);
                    if by_cl {
                        asm.str_w(X12, X0, W_OPB * 4);
                    } else {
                        asm.mov_imm_w(X10, n);
                        asm.str_w(X10, X0, W_OPB * 4);
                    }
                    if let Some(p) = skip_meta1 {
                        asm.patch_bcond(p, asm.len());
                    }
                }
                if top_shift_amt != 0 {
                    asm.lsl_imm_w(r, r, top_shift_amt);
                }
                match dir {
                    0 if by_cl => asm.lsl_reg_w(r, r, X12),
                    0 => {
                        if n == 1 {
                            // `ADDS x,x`: as flags do shl-by-1 são exatamente
                            // as de uma soma (C=CF, V=OF, N=SF, Z=ZF), então
                            // o NZCV fica vivo para um `jcc` seguinte.
                            asm.adds_reg_w(r, r, r);
                        } else {
                            asm.lsl_imm_w(r, r, n);
                        }
                    }
                    1 if by_cl => asm.lsr_reg_w(r, r, X12),
                    1 => asm.lsr_imm_w(r, r, n),
                    _ if by_cl => asm.asr_reg_w(r, r, X12),
                    _ => asm.asr_imm_w(r, r, n),
                }
                if !meta_dead {
                    // Idem segmento 1: contagem CL runtime 0 nao toca a meta.
                    let mut skip_meta2 = None;
                    if by_cl {
                        skip_meta2 = Some(asm.len());
                        asm.cbz_w(X12, 0);
                    }
                    if top_shift_amt != 0 {
                        asm.lsr_imm_w(X10, r, top_shift_amt);
                        asm.str_w(X10, X0, W_RES * 4);
                    } else {
                        asm.str_w(r, X0, W_RES * 4);
                    }
                    let kind = match dir {
                        0 => KIND_SHIFT_SHL,
                        1 => KIND_SHIFT_SHR,
                        _ => KIND_SHIFT_SAR,
                    };
                    asm.mov_imm_w(X10, kind);
                    asm.str_w(X10, X0, W_KIND * 4);
                    store_flag_size(asm, op_size(dst).unwrap_or(4));
                    if let Some(p) = skip_meta2 {
                        asm.patch_bcond(p, asm.len());
                    }
                }
                if top_shift_amt != 0 {
                    asm.lsr_imm_w(r, r, top_shift_amt);
                }
                store_op(asm, dst, r, regalloc);
            }
        }
        Insn::Bswap(i) => {
            // Sem flags: REV W.
            let r = load_op(asm, &Operand::Reg32(*i), X_VAL, regalloc);
            asm.rev_w(X_VAL, r);
            store_op(asm, &Operand::Reg32(*i), X_VAL, regalloc);
        }
        Insn::PopRm(op) => {
            // Só reg32 (ver `supported`): pop + store no registrador.
            emit_pop_xval(asm, 0);
            store_op(asm, op, X_VAL, regalloc);
        }
        Insn::BitTest { dst, src, op } => {
            // dst reg32; src reg32/imm. CF = bit idx; bts/btr/btc
            // modificam o bit. Meta KIND_BT (W_RES = CF).
            let r = load_op(asm, dst, X_VAL, regalloc);
            let idx_reg = if let Some(iv) = imm(src) {
                asm.mov_imm_w(X12, iv & 31);
                X12
            } else {
                let rs = load_op(asm, src, X_VAL2, regalloc);
                asm.ubfm_w(X12, rs, 0, 4);
                X12
            };
            asm.lsr_reg_w(X10, r, idx_reg);
            asm.ubfm_w(X10, X10, 0, 0);
            if !meta_dead {
                asm.str_w(X10, X0, W_RES * 4);
                asm.mov_imm_w(X10, KIND_BT);
                asm.str_w(X10, X0, W_KIND * 4);
                store_flag_size(asm, 4);
            }
            if *op != 0 {
                asm.mov_imm_w(X11, 1);
                asm.lsl_reg_w(X11, X11, idx_reg);
                // r pode ser o host reg alocado: opera numa cópia se
                // o store_op for escrever no mesmo (ele aceita src==hr
                // via mov; aqui modificamos X_VAL sempre).
                if r != X_VAL {
                    asm.mov_reg_w(X_VAL, r);
                }
                match op {
                    1 => asm.orr_reg_w(X_VAL, X_VAL, X11),
                    2 => asm.bic_reg_w(X_VAL, X_VAL, X11),
                    _ => asm.eor_reg_w(X_VAL, X_VAL, X11),
                }
                store_op(asm, dst, X_VAL, regalloc);
            }
        }
        Insn::BitScan { dst, src, reverse } => {
            // ZF = (src == 0); destino intacto se src == 0.
            let r = load_op_scratch(asm, src, X_VAL, regalloc);
            asm.mov_imm_w(X10, 64);
            asm.cmp_imm_w(r, 0);
            asm.csel_w(X10, X10, 31, crate::aarch64::cond::EQ);
            if !meta_dead {
                asm.str_w(X10, X0, W_RES * 4);
                asm.mov_imm_w(X10, KIND_BSF);
                asm.str_w(X10, X0, W_KIND * 4);
                store_flag_size(asm, 4);
            }
            if *reverse {
                asm.clz_w(X11, r);
                asm.mov_imm_w(X12, 31);
                asm.sub_reg_w(X11, X12, X11);
            } else {
                asm.rbit_w(X11, r);
                asm.clz_w(X11, X11);
            }
            let skip = asm.len();
            asm.cbz_w(r, 0);
            store_op(asm, dst, X11, regalloc);
            asm.patch_bcond(skip, asm.len());
        }
        Insn::Rol { dst, count } | Insn::Ror { dst, count } => {
            // Semântica do interpretador: n = count & 31; valor gira
            // por n (32 bits); flags só se n != 0 (lógica + CF, OF=0).
            let is_rol = matches!(insn, Insn::Rol { .. });
            let by_cl = matches!(count, ShiftCount::Cl);
            let n = match count {
                ShiftCount::One => 1,
                ShiftCount::Imm(v) => (*v as u32) & 31,
                ShiftCount::Cl => 0,
            };
            if n == 0 && !by_cl {
                if is_mem(dst) {
                    let r = load_op(asm, dst, X_VAL, regalloc);
                    store_op(asm, dst, r, regalloc);
                }
            } else {
                let r = load_op(asm, dst, X_VAL, regalloc);
                if r != X_VAL {
                    asm.mov_reg_w(X_VAL, r);
                }
                if by_cl {
                    let rcx = load_op(asm, &Operand::Reg32(1), X_VAL2, regalloc);
                    asm.ubfm_w(X12, rcx, 0, 4);
                    if is_rol {
                        asm.mov_imm_w(X11, 32);
                        asm.sub_reg_w(X11, X11, X12);
                        asm.ror_w_reg(X_VAL, X_VAL, X11);
                    } else {
                        asm.ror_w_reg(X_VAL, X_VAL, X12);
                    }
                    if !meta_dead {
                        // n == 0: flags preservadas (meta anterior fica).
                        let skip = asm.len();
                        asm.cbz_w(X12, 0);
                        asm.str_w(X_VAL, X0, W_RES * 4);
                        asm.mov_imm_w(X10, if is_rol { KIND_ROL_CL } else { KIND_ROR_CL });
                        asm.str_w(X10, X0, W_KIND * 4);
                        store_flag_size(asm, 4);
                        asm.patch_bcond(skip, asm.len());
                    }
                } else {
                    let ror_n = if is_rol { 32 - n } else { n };
                    asm.extr_w(X_VAL, X_VAL, X_VAL, ror_n);
                    if !meta_dead {
                        asm.str_w(X_VAL, X0, W_RES * 4);
                        asm.mov_imm_w(X10, if is_rol { KIND_ROL } else { KIND_ROR });
                        asm.str_w(X10, X0, W_KIND * 4);
                        store_flag_size(asm, 4);
                    }
                }
                store_op(asm, dst, X_VAL, regalloc);
            }
        }
        Insn::Imul { dst, src, imm } => {
            // `supported()` garante `dst = Some(reg32)`.
            let Some(d) = dst else {
                unreachable!("imul de 1 operando não é traduzido");
            };
            let (rd, rs) = if let Some(iv) = imm {
                // 3 operandos: prod = src * imm. A fonte vai p/ scratch:
                // o produto é escrito no destino, que pode ser a fonte.
                let rs = load_op_scratch(asm, src, X_VAL, regalloc);
                asm.mov_imm_w(X_VAL2, *iv as u32);
                (rs, X_VAL2)
            } else {
                // 2 operandos: prod = dst * src.
                let rd = load_op(asm, d, X_VAL, regalloc);
                let rs = load_op(asm, src, X_VAL2, regalloc);
                (rd, rs)
            };
            if !meta_dead {
                asm.str_w(rd, X0, W_OPA * 4);
                asm.str_w(rs, X0, W_OPB * 4);
            }
            asm.mul_w(rd, rd, rs);
            if !meta_dead {
                asm.str_w(rd, X0, W_RES * 4);
                asm.mov_imm_w(X10, KIND_IMUL);
                asm.str_w(X10, X0, W_KIND * 4);
                store_flag_size(asm, 4);
            }
            store_op(asm, d, rd, regalloc);
        }
        Insn::Lea { dst, mem } => {
            // Só calcula o endereço efetivo (sem acesso à memória) e guarda
            // no registrador de destino. Não mexe em flags.
            emit_ea_raw(asm, mem, regalloc);
            if mem.seg == 0x64 {
                // fs_base = X2 - X1 (o JIT recebe o ponteiro FS em X2 e a
                // base do guest em X1).
                asm.sub_reg_x(X4, X2, X1);
                asm.add_reg_w(X3, X3, X4);
            }
            store_op(asm, &Operand::Reg32(*dst), X3, regalloc);
        }
        Insn::Movzx { dst, src } | Insn::Movsx { dst, src } => {
            // Não mexe em flags. `Reg8` idx 4..7 (ah/ch/dh/bh) é bits [15:8]
            // do registrador correspondente (ver `reg8_get` no interpretador).
            let sx = matches!(insn, Insn::Movsx { .. });
            match src {
                Operand::Reg8(_) | Operand::Reg16(_) => {
                    // `load_op` já extrai com zero-extensão (movzx pronto);
                    // movsx sinaliza a partir do bit de sinal do tamanho.
                    let r = load_op(asm, src, X_VAL, regalloc);
                    if sx {
                        let imms = if matches!(src, Operand::Reg8(_)) {
                            7
                        } else {
                            15
                        };
                        asm.sbfm_w(r, r, 0, imms);
                    }
                }
                Operand::Mem(m) => {
                    // Contagem p/ o diagnóstico perf4 LNEG (baldes
                    // `ZX_*` — o resto do `[memmix]` não cobre movzx/movsx).
                    count_mem_zx(asm, m);
                    // Absoluto com disp em [0, 0xFFFFFF]: mesma forma
                    // `ADD` imediato do fix perf3 LABS (ver `load_op`).
                    // Não passa por `count_mem` (fora do escopo do
                    // `[memmix]`), mas o endereço é o mesmo do EA.
                    if let Some(segbase) = mem_abs_add_seg(m) {
                        emit_ea_abs_add(asm, segbase, m.disp);
                    } else {
                        emit_ea(asm, m, regalloc);
                    }
                    if m.size == 1 {
                        asm.ldrb_w(X_VAL, X_EA, 0);
                    } else {
                        asm.ldrh_w(X_VAL, X_EA, 0);
                    }
                    if sx {
                        let imms = if m.size == 1 { 7 } else { 15 };
                        asm.sbfm_w(X_VAL, X_VAL, 0, imms);
                    }
                }
                _ => unreachable!("movzx/movsx com fonte inválida"),
            }
            store_op(asm, dst, X_VAL, regalloc);
        }
        Insn::Push(op) => {
            let r = load_op(asm, op, X_VAL, regalloc);
            // O `esp` do array só é atualizado DEPOIS do store: se o store
            // faltar, o estado sincronizado é o pré-`push` — o interpretador
            // reexecuta a instrução e falta dentro dela (com `esp` já
            // decrementado), exatamente como sem JIT. Ver §2 do design.
            emit_push_xval(asm, r);
        }
        Insn::Pop(i) => {
            emit_pop_xval(asm, 0);
            store_op(asm, &Operand::Reg32(*i), X_VAL, regalloc);
        }
        Insn::Leave => {
            asm.ea_invalidate_all();
            // esp = ebp; ebp = [esp]; esp += 4
            asm.ldr_w(X3, X0, 5 * 4); // ebp
            asm.str_w(X3, X0, 4 * 4); // esp = ebp
            asm.add_x_xtw(X_EA, X1, X3);
            asm.ldr_w(X_VAL, X_EA, 0);
            asm.str_w(X_VAL, X0, 5 * 4); // ebp = [esp]
            asm.add_imm_x_sp(X3, X3, 4);
            asm.str_w(X3, X0, 4 * 4);
        }
        Insn::Cld => {
            // DF := 0 no slot 9 (os laços de string leem daqui).
            asm.ldr_w(X_VAL, X0, 9 * 4);
            asm.mov_imm_w(X10, 0x400);
            asm.bic_reg_w(X_VAL, X_VAL, X10);
            asm.str_w(X_VAL, X0, 9 * 4);
        }
        Insn::Std => {
            asm.ldr_w(X_VAL, X0, 9 * 4);
            asm.mov_imm_w(X10, 0x400);
            asm.orr_reg_w(X_VAL, X_VAL, X10);
            asm.str_w(X_VAL, X0, 9 * 4);
        }
        Insn::Cdq => {
            // EDX = sinal de EAX (0 ou ~0): shift aritmético por 31.
            let r = load_op(asm, &Operand::Reg32(0), X_VAL, regalloc);
            asm.asr_imm_w(X_VAL, r, 31);
            store_op(asm, &Operand::Reg32(2), X_VAL, regalloc);
        }
        Insn::Cwde => {
            // EAX = sinal do AX (bit 15) estendido para 32 bits.
            let r = load_op(asm, &Operand::Reg32(0), X_VAL, regalloc);
            asm.sbfm_w(X_VAL, r, 0, 15);
            store_op(asm, &Operand::Reg32(0), X_VAL, regalloc);
        }
        Insn::Sahf => {
            // Slot 9 := (slot9 & !0xFF) | (AH & 0xD5) — espelha o
            // interpretador (SF:ZF:AF:PF:CF nas mesmas posições).
            let r = load_op(asm, &Operand::Reg32(0), X_VAL, regalloc);
            asm.ubfm_w(X_VAL, r, 8, 15);
            asm.mov_imm_w(X10, 0xD5);
            asm.and_reg_w(X_VAL, X_VAL, X10);
            asm.ldr_w(X_VAL2, X0, 9 * 4);
            asm.mov_imm_w(X10, 0xFF);
            asm.bic_reg_w(X_VAL2, X_VAL2, X10);
            asm.orr_reg_w(X_VAL2, X_VAL2, X_VAL);
            asm.str_w(X_VAL2, X0, 9 * 4);
            // Metadados p/ o `flags_to_x86` do fim do bloco/cadeia: o
            // `sahf` é o último flag-setter (X_VAL ainda guarda AH & 0xD5).
            // Sem isto, um `cmpw` anterior seria reconstruído por cima do
            // slot 9 — o `jp` do `sin` do CRT lia PF=1 (Antz 500M: 265
            // draws em vez de 266). O size 4 é só uniformidade — o braço
            // `KIND_SAHF` não lê o slot (leitura preguiçosa).
            asm.str_w(X_VAL, X0, W_RES * 4);
            asm.mov_imm_w(X10, KIND_SAHF);
            asm.str_w(X10, X0, W_KIND * 4);
            store_flag_size(asm, 4);
        }
        Insn::Lahf => {
            // AH := (EFLAGS & 0xD5) | 0x02 (o bit 1 é sempre 1 no x86).
            asm.ldr_w(X_VAL, X0, 9 * 4);
            asm.mov_imm_w(X10, 0xD5);
            asm.and_reg_w(X_VAL, X_VAL, X10);
            asm.mov_imm_w(X10, 0x02);
            asm.orr_reg_w(X_VAL, X_VAL, X10);
            store_op(asm, &Operand::Reg8(4), X_VAL, regalloc);
        }
        Insn::Emms => {
            // Esvazia os 8 regs x87: valores = 0.0 (8 stores de 64 bits
            // nos slots 22..=37) E tags = vazias (slot 39 = 0xFF). O
            // `free` do interpretador zera os dois — o invariante "reg
            // vazio vale 0.0" tem que valer dentro da cadeia também,
            // senão um `fld` posterior leria o valor velho do slot.
            // (O `array_to_fpu` do fim do despacho, marcado pelo bit 0
            // do slot 47 no loop, faz o `free` no `Fpu`.)
            asm.mov_imm_w(X_VAL, 0);
            for i in 0..8u32 {
                asm.str_x(X_VAL, X0, (W_FPU_REGS + 2 * i) * 4);
            }
            asm.mov_imm_w(X_VAL, 0xFF);
            asm.str_w(X_VAL, X0, W_FPU_TAGS * 4);
        }
        Insn::Cpuid => {
            // Decisão por `cbz`/`sub` — NÃO toca no NZCV (não há `cmp`):
            // as flags do bloco sobrevivem e o `last_flag` continua válido.
            // Valores do interpretador (`exec_cpuid`): eax=0 -> vendor
            // "GenuineIntel"; eax=1 -> 0x6F2, EDX=0x6808010 (TSC+CMOV+
            // MMX+SSE+SSE2); resto -> 0.
            let eax = load_op(asm, &Operand::Reg32(0), X_VAL, regalloc);
            let cbz0 = asm.len();
            asm.cbz_w(eax, 0);
            asm.sub_imm_w(X_VAL2, eax, 1);
            let cbz1 = asm.len();
            asm.cbz_w(X_VAL2, 0);
            // else: tudo 0.
            store_gpr_consts(asm, [0, 0, 0, 0], regalloc);
            let b_else = asm.len();
            asm.b(0);
            // case0: eax=1, ebx='Genu', ecx='ineI', edx='ntel' (ordem dos
            // índices: eax, ecx, edx, ebx).
            asm.patch_bcond(cbz0, asm.len());
            store_gpr_consts(asm, [1, 0x4965_6e69, 0x6c65_746e, 0x756e_6547], regalloc);
            let b_0 = asm.len();
            asm.b(0);
            // case1: eax=0x6F2, ebx=0, ecx=1 (SSE3), edx=0x6808010.
            asm.patch_bcond(cbz1, asm.len());
            store_gpr_consts(asm, [0x6F2, 1, 0x0680_8010, 0], regalloc);
            // done.
            asm.patch_branch(b_else, asm.len());
            asm.patch_branch(b_0, asm.len());
        }
        Insn::Pushf(size) => {
            // O EFLAGS vivo está no slot 9 (commitado pelo pré-tratamento
            // se um flag-setter rodou antes neste bloco; o bloco não pode
            // ser alvo de cadeia — ver `entry_eflags`).
            asm.ldr_w(X_VAL, X0, 9 * 4);
            if *size == 2 {
                // push16: esp -= 2; [esp] = eflags & 0xFFFF (o esp do
                // array só é atualizado DEPOIS do store, como no `push`).
                asm.ea_invalidate_all();
                asm.ldr_w(X3, X0, 4 * 4);
                asm.sub_imm_x_sp(X3, X3, 2);
                asm.add_x_xtw(X_EA, X1, X3);
                asm.mov_imm_w(X10, 0xFFFF);
                asm.and_reg_w(X_VAL, X_VAL, X10);
                asm.strh_w(X_VAL, X_EA, 0);
                emit_smc_bump(asm, X3, 2);
                asm.str_w(X3, X0, 4 * 4);
            } else {
                emit_push_xval(asm, X_VAL);
            }
        }
        Insn::Popf(size) => {
            // Metadados KIND_POPF (ver `flag_kind`/`flags_to_x86`): o
            // `jcc` seguinte usa o caminho do slot 9.
            if *size == 2 {
                // pop16: v = [esp] (u16); esp += 2; eflags = (eflags &
                // 0xFFFF0000) | v.
                asm.ea_invalidate_all();
                asm.ldr_w(X3, X0, 4 * 4);
                asm.add_x_xtw(X_EA, X1, X3);
                asm.ldrh_w(X_VAL, X_EA, 0);
                asm.add_imm_x_sp(X3, X3, 2);
                asm.str_w(X3, X0, 4 * 4);
                asm.ldr_w(X_VAL2, X0, 9 * 4);
                asm.mov_imm_w(X10, 0xFFFF_0000);
                asm.and_reg_w(X_VAL2, X_VAL2, X10);
                asm.orr_reg_w(X_VAL2, X_VAL2, X_VAL);
                asm.str_w(X_VAL2, X0, 9 * 4);
                asm.str_w(X_VAL, X0, W_RES * 4);
                asm.mov_imm_w(X10, KIND_POPF);
                asm.str_w(X10, X0, W_KIND * 4);
                store_flag_size(asm, 2);
            } else {
                emit_pop_xval(asm, 0);
                // X_VAL = valor; slot 9 = valor.
                asm.str_w(X_VAL, X0, 9 * 4);
                asm.str_w(X_VAL, X0, W_RES * 4);
                asm.mov_imm_w(X10, KIND_POPF);
                asm.str_w(X10, X0, W_KIND * 4);
                store_flag_size(asm, 4);
            }
        }
        Insn::Pusha => {
            // 8 pushes de 32 bits (eax,ecx,edx,ebx,esp ORIGINAL,ebp,esi,
            // edi). O esp do array só é atualizado NO FIM (depois dos 8
            // stores): se algum store faltar, o estado sincronizado é o
            // pré-`pusha` e o interpretador reexecuta a instrução inteira
            // — os stores já feitos são idempotentes (mesmos valores,
            // mesmos endereços).
            asm.ea_invalidate_all();
            asm.ldr_w(X3, X0, 4 * 4); // esp
            asm.sub_imm_w(X3, X3, 32); // esp final
            asm.add_x_xtw(X_EA, X1, X3); // base = mem_base + esp_final
                                         // eax@+28, ecx@+24, edx@+20, ebx@+16, esp@+12, ebp@+8,
                                         // esi@+4, edi@+0 (o esp lido aqui é o ORIGINAL: o slot 4
                                         // ainda não foi atualizado).
            for (reg, off) in [
                (0u8, 28u32),
                (1, 24),
                (2, 20),
                (3, 16),
                (4, 12),
                (5, 8),
                (6, 4),
                (7, 0),
            ] {
                let r = load_op(asm, &Operand::Reg32(reg), X_VAL, regalloc);
                asm.str_w(r, X_EA, off);
            }
            emit_smc_bump(asm, X3, 32);
            asm.str_w(X3, X0, 4 * 4); // esp = esp_final
        }
        Insn::Popa => {
            // 8 pops de 32 bits (edi,esi,ebp,[esp descartado],ebx,edx,
            // ecx,eax). O esp do array só é atualizado NO FIM: se algum
            // load faltar, o estado sincronizado é o pré-`popa` e o
            // interpretador reexecuta — os GPRs já escritos são
            // idempotentes (mesmos valores).
            asm.ea_invalidate_all();
            asm.ldr_w(X3, X0, 4 * 4); // esp
            asm.add_x_xtw(X_EA, X1, X3); // base = mem_base + esp
                                         // edi@+0, esi@+4, ebp@+8, (esp)@+12, ebx@+16, edx@+20,
                                         // ecx@+24, eax@+28
            for (reg, off) in [
                (7u8, 0u32),
                (6, 4),
                (5, 8),
                (3, 16),
                (2, 20),
                (1, 24),
                (0, 28),
            ] {
                asm.ldr_w(X_VAL, X_EA, off);
                store_op(asm, &Operand::Reg32(reg), X_VAL, regalloc);
            }
            // Lê e descarta o valor do esp (o interpretador também o lê —
            // o fault tem que acontecer no mesmo lugar).
            asm.ldr_w(X_VAL, X_EA, 12);
            asm.add_imm_w(X3, X3, 32);
            asm.str_w(X3, X0, 4 * 4); // esp += 32
        }
        Insn::X87(x) => {
            // Blocos com x87/SSE não usam regalloc (decidido no translate),
            // então isto é só segurança: garante slots atuais mesmo se a
            // decisão mudar.
            if regalloc {
                emit_spill_alloc(asm, dirty, regalloc);
            }
            emit_x87(asm, x);
            if regalloc {
                emit_reload_alloc(asm, regalloc);
            }
        }
        Insn::Sse(s) => {
            if regalloc {
                emit_spill_alloc(asm, dirty, regalloc);
            }
            emit_sse(asm, s);
            if regalloc {
                emit_reload_alloc(asm, regalloc);
            }
        }
        _ => {}
    }
}

/// Byte offset no array do XMM `i` (slot `48+4i`).
fn xmm_off(i: u8) -> u32 {
    (W_XMM_REGS + 4 * i as usize) as u32 * 4
}

/// Byte offset no array do MM `i` (slot `80+2i`).
fn mm_off(i: u8) -> u32 {
    (W_MM_REGS + 2 * i as usize) as u32 * 4
}

/// Byte offset do MXCSR (slot 96).
const MXCSR_OFF: u32 = W_MXCSR as u32 * 4;

/// Carrega o XMM `i` em `q`.
fn emit_xmm_load_q(asm: &mut Asm, q: u32, i: u8) {
    asm.ldr_q(q, X0, xmm_off(i));
}

/// Grava `q` no XMM `i`.
fn emit_xmm_store_q(asm: &mut Asm, q: u32, i: u8) {
    asm.str_q(q, X0, xmm_off(i));
}

/// Carrega o operando-fonte (XMM `src` ou memória) em `q`. Destroi
/// `W3`/`W4` (via `emit_ea`) no caso de memória.
fn emit_xmm_src(asm: &mut Asm, q: u32, src: u8, mem: &Option<MemOperand>) {
    match mem {
        Some(m) => {
            emit_ea(asm, m, false);
            asm.ldr_q(q, X_EA, 0);
        }
        None => emit_xmm_load_q(asm, q, src),
    }
}

/// Zera as palavras `first..=3` do XMM `dst` (`X10` é zerado e reusado).
fn emit_xmm_zero_words(asm: &mut Asm, dst: u8, first: u32) {
    asm.mov_imm_w(X10, 0);
    for w in first..4 {
        asm.str_w(X10, X0, xmm_off(dst) + w * 4);
    }
}

/// Carrega o MM `i` em `q` com os 64 bits altos zerados.
///
/// O `ldr_d` só escreve a metade baixa do registrador vetorial, então o
/// `eor` antes garante o zero-extend: sem ele, o lixo da metade alta
/// contaminaria as ops de 128 bits reusadas abaixo (ex.: `ZIP2`,
/// `UADDLP`). NÃO dá para usar `ldr_q` aqui — os slots do array são de
/// 8 bytes e o `ldr_q` leria o `mm[i+1]` na metade alta.
fn emit_mm_load_d(asm: &mut Asm, q: u32, i: u8) {
    asm.eor_v(q, q, q);
    asm.ldr_d(q, X0, mm_off(i));
}

/// Grava os 64 bits baixos de `q` no MM `i` (a metade alta é descartada).
fn emit_mm_store_d(asm: &mut Asm, q: u32, i: u8) {
    asm.str_d(q, X0, mm_off(i));
}

/// Carrega o operando-fonte MMX (MM `src` ou memória de 64 bits) em `q`,
/// com os 64 bits altos zerados. Destroi `W3`/`W4` (via `emit_ea`) no
/// caso de memória. Ao contrário do `emit_xmm_src`, lê SÓ 64 bits da
/// memória — um `ldr_q` aqui leria além do operando (falha no fim de
/// página) e, no reg-reg, o registrador errado (o XMM).
fn emit_mm_src_d(asm: &mut Asm, q: u32, src: u8, mem: &Option<MemOperand>) {
    match mem {
        Some(m) => {
            emit_ea(asm, m, false);
            asm.eor_v(q, q, q);
            asm.ldr_d(q, X_EA, 0);
        }
        None => emit_mm_load_d(asm, q, src),
    }
}

/// Carrega o destino vetorial em `q`: MMX (64 bits, zero-extendido) ou
/// SSE (128 bits). As ops inteiras abaixo são element-wise sobre os 64
/// bits baixos, então o mesmo codegen NEON de 128 bits serve para as
/// duas formas — ver `emit_sse` (casos `Punpck`-alto e `Pack` têm
/// tratamento próprio).
fn emit_vec_load(asm: &mut Asm, q: u32, i: u8, mmx: bool) {
    if mmx {
        emit_mm_load_d(asm, q, i);
    } else {
        emit_xmm_load_q(asm, q, i);
    }
}

/// Carrega o operando-fonte vetorial em `q` (MMX ou SSE, ver
/// `emit_mm_src_d` / `emit_xmm_src`).
fn emit_vec_src(asm: &mut Asm, q: u32, src: u8, mem: &Option<MemOperand>, mmx: bool) {
    if mmx {
        emit_mm_src_d(asm, q, src, mem);
    } else {
        emit_xmm_src(asm, q, src, mem);
    }
}

/// Grava o resultado vetorial de `q`: MMX (só os 64 bits baixos) ou SSE
/// (128 bits).
fn emit_vec_store(asm: &mut Asm, q: u32, i: u8, mmx: bool) {
    if mmx {
        emit_mm_store_d(asm, q, i);
    } else {
        emit_xmm_store_q(asm, q, i);
    }
}

/// Aritmética FP packed (`Addps`/`Mulps`/`Subps`/`Divps` ou `ArithFp`
/// kind 0 = ps / kind 2 = pd): `op` 0=add, 1=mul, 2=sub, 3=div.
/// `double=false` = 4×f32, `true` = 2×f64.
fn emit_fp_arith_vec(
    asm: &mut Asm,
    op: u8,
    double: bool,
    dst: u8,
    src: u8,
    mem: &Option<MemOperand>,
) {
    emit_xmm_load_q(asm, Q_A, dst);
    emit_xmm_src(asm, Q_B, src, mem);
    match op {
        0 => asm.fadd_v(Q_A, Q_A, Q_B, double),
        1 => asm.fmul_v(Q_A, Q_A, Q_B, double),
        2 => asm.fsub_v(Q_A, Q_A, Q_B, double),
        _ => asm.fdiv_v(Q_A, Q_A, Q_B, double),
    }
    emit_xmm_store_q(asm, Q_A, dst);
}

/// Carrega o operando-fonte escalar (lane 0) em `q` (resto zerado):
/// memória → load de 32 bits (`single`) ou 64 bits; registrador →
/// load do Q inteiro (só a lane 0 é usada). Evita ler 128 bits de um
/// operando de 32/64 bits (falharia no fim de uma página mapeada).
fn emit_fp_src_scalar(asm: &mut Asm, q: u32, src: u8, mem: &Option<MemOperand>, single: bool) {
    match mem {
        Some(m) => {
            emit_ea(asm, m, false);
            if single {
                asm.ldr_w(X10, X_EA, 0);
                asm.fmov_s_w(q, X10);
            } else {
                asm.ldr_x(X10, X_EA, 0);
                asm.fmov_d_x(q, X10);
            }
        }
        None => emit_xmm_load_q(asm, q, src),
    }
}

/// Preenche `q` com o QNaN indefinido em todas as lanes
/// (`0xFFC00000` f32 / `0xFFF8000000000000` f64).
fn emit_qnan_vec(asm: &mut Asm, q: u32, double: bool) {
    if double {
        asm.mov_imm_x64(X10, 0xFFF8_0000_0000_0000);
        asm.fmov_d_x(q, X10);
        asm.dup_v_lane0(q, q, 3);
    } else {
        asm.mov_imm_w(X10, 0xFFC0_0000);
        asm.fmov_s_w(q, X10);
        asm.dup_v_lane0(q, q, 2);
    }
}

/// Preenche `q` com 1.0f em todas as lanes (p/ RCP/RSQRT).
fn emit_one_vec(asm: &mut Asm, q: u32) {
    asm.mov_imm_w(X10, 0x3F80_0000);
    asm.fmov_s_w(q, X10);
    asm.dup_v_lane0(q, q, 2);
}

/// Aritmética FP escalar (`ArithFp` kind 1 = ss / kind 3 = sd).
///
/// Escrever em S/D zera a parte alta do V (probe em
/// `out/scalar-preserve.s`: `FADD S0` zerou `[127:32]`, `FADD D0` zerou
/// `[127:64]`), então a lane 0 é computada num scratch (Q_C) e volta
/// com `INS` — as lanes altas do destino são preservadas.
fn emit_fp_arith_scalar(
    asm: &mut Asm,
    op: u8,
    single: bool,
    dst: u8,
    src: u8,
    mem: &Option<MemOperand>,
) {
    emit_xmm_load_q(asm, Q_A, dst);
    emit_fp_src_scalar(asm, Q_B, src, mem, single);
    if single {
        match op {
            0 => asm.fadd_s(Q_C, Q_A, Q_B),
            1 => asm.fmul_s(Q_C, Q_A, Q_B),
            2 => asm.fsub_s(Q_C, Q_A, Q_B),
            _ => asm.fdiv_s(Q_C, Q_A, Q_B),
        }
        asm.ins_v_lane0(Q_A, 0, Q_C, 2);
    } else {
        match op {
            0 => asm.fadd_d(Q_C, Q_A, Q_B),
            1 => asm.fmul_d(Q_C, Q_A, Q_B),
            2 => asm.fsub_d(Q_C, Q_A, Q_B),
            _ => asm.fdiv_d(Q_C, Q_A, Q_B),
        }
        asm.ins_v_lane0(Q_A, 0, Q_C, 3);
    }
    emit_xmm_store_q(asm, Q_A, dst);
}

/// `minps`/`maxps`/`minpd`/`maxpd` (+ formas escalares): semântica
/// Intel — NaN em qualquer lado ou ambos ±0.0 → 2º operando.
/// `is_max`: FMAX vs FMIN. `scalar`: só a lane 0, com `INS` de volta
/// (preserva as lanes altas do destino).
fn emit_minmax_fp(
    asm: &mut Asm,
    is_max: bool,
    double: bool,
    scalar: bool,
    dst: u8,
    src: u8,
    mem: &Option<MemOperand>,
) {
    emit_xmm_load_q(asm, Q_A, dst);
    if scalar {
        emit_fp_src_scalar(asm, Q_B, src, mem, !double);
    } else {
        emit_xmm_src(asm, Q_B, src, mem);
    }
    if is_max {
        asm.fmax_v(Q_C, Q_A, Q_B, double);
    } else {
        asm.fmin_v(Q_C, Q_A, Q_B, double);
    }
    // pick = isnan(a) | isnan(b) | (a==0 & b==0) → b, senão FMIN/FMAX.
    asm.fcmeq_v(Q_D, Q_A, Q_A, double);
    asm.mvn_v(Q_D, Q_D);
    asm.fcmeq_v(Q_E, Q_B, Q_B, double);
    asm.mvn_v(Q_E, Q_E);
    asm.orr_v(Q_D, Q_D, Q_E);
    asm.eor_v(Q_H, Q_H, Q_H);
    asm.fcmeq_v(Q_E, Q_A, Q_H, double);
    asm.fcmeq_v(Q_F, Q_B, Q_H, double);
    asm.and_v(Q_E, Q_E, Q_F);
    asm.orr_v(Q_D, Q_D, Q_E);
    // `BIT`: lanes com pick=1 pegam `b` (Q_B), as demais mantêm o
    // FMIN/FMAX (Q_C). (`BSL` não serve aqui: o seletor dele é o
    // próprio destino — ver `bit_v`.)
    asm.bit_v(Q_C, Q_B, Q_D);
    if scalar {
        asm.ins_v_lane0(Q_A, 0, Q_C, if double { 3 } else { 2 });
        emit_xmm_store_q(asm, Q_A, dst);
    } else {
        emit_xmm_store_q(asm, Q_C, dst);
    }
}

/// `sqrtps`/`sqrtss`/`sqrtpd`/`sqrtsd`: raiz exata; negativo (exceto
/// -0.0) vira o QNaN indefinido (o `FSQRT` do ARM devolve o NaN
/// padrão `0x7FC00000`, não o indefinido).
fn emit_sqrt_fp(
    asm: &mut Asm,
    double: bool,
    scalar: bool,
    dst: u8,
    src: u8,
    mem: &Option<MemOperand>,
) {
    if scalar {
        emit_xmm_load_q(asm, Q_A, dst);
        emit_fp_src_scalar(asm, Q_B, src, mem, !double);
    } else {
        emit_xmm_src(asm, Q_B, src, mem);
    }
    asm.fsqrt_v(Q_C, Q_B, double);
    asm.eor_v(Q_H, Q_H, Q_H);
    asm.fcmgt_v(Q_D, Q_H, Q_B, double); // 0 > x ⟺ x < 0
    emit_qnan_vec(asm, Q_E, double);
    // `BIT`: lanes com x<0 pegam o QNaN indefinido (Q_E).
    asm.bit_v(Q_C, Q_E, Q_D);
    if scalar {
        asm.ins_v_lane0(Q_A, 0, Q_C, if double { 3 } else { 2 });
        emit_xmm_store_q(asm, Q_A, dst);
    } else {
        emit_xmm_store_q(asm, Q_C, dst);
    }
}

/// `rsqrtps`/`rsqrtss`/`rcpps`/`rcpss`: o interpretador usa o valor
/// corretamente arredondado (`1/sqrt(x)` / `1/x`), não a aproximação
/// de 12 bits do hardware — `FDIV` do ARM dá o mesmo valor. Casos de
/// borda: NaN → preservado (rsqrt), negativo → QNaN indefinido
/// (rsqrt); 0 → ±inf, ±inf → ±0 (vêm da divisão).
fn emit_rsqrt_rcp(
    asm: &mut Asm,
    is_rcp: bool,
    scalar: bool,
    dst: u8,
    src: u8,
    mem: &Option<MemOperand>,
) {
    if scalar {
        emit_xmm_load_q(asm, Q_A, dst);
        emit_fp_src_scalar(asm, Q_B, src, mem, true);
    } else {
        emit_xmm_src(asm, Q_B, src, mem);
    }
    if is_rcp {
        emit_one_vec(asm, Q_D);
        asm.fdiv_v(Q_C, Q_D, Q_B, false);
    } else {
        asm.fsqrt_v(Q_C, Q_B, false);
        emit_one_vec(asm, Q_D);
        asm.fdiv_v(Q_C, Q_D, Q_C, false);
        // isnan(x) → x (preserva o payload do NaN).
        asm.fcmeq_v(Q_E, Q_B, Q_B, false);
        asm.mvn_v(Q_E, Q_E);
        asm.bit_v(Q_C, Q_B, Q_E);
        // x < 0 → QNaN indefinido.
        asm.eor_v(Q_H, Q_H, Q_H);
        asm.fcmgt_v(Q_E, Q_H, Q_B, false);
        emit_qnan_vec(asm, Q_F, false);
        asm.bit_v(Q_C, Q_F, Q_E);
    }
    if scalar {
        asm.ins_v_lane0(Q_A, 0, Q_C, 2);
        emit_xmm_store_q(asm, Q_A, dst);
    } else {
        emit_xmm_store_q(asm, Q_C, dst);
    }
}

/// Comparação FP (`cmpps`/`cmpss`/`cmppd`/`cmpsd`): `imm & 7` é o
/// predicado (0 EQ, 1 LT, 2 LE, 3 UNORD, 4 NEQ, 5 NLT, 6 NLE, 7 ORD).
/// Formas escalares escrevem só a lane 0 (com `INS` de volta).
fn emit_cmp_fp(
    asm: &mut Asm,
    imm: u8,
    double: bool,
    scalar: bool,
    dst: u8,
    src: u8,
    mem: &Option<MemOperand>,
) {
    emit_xmm_load_q(asm, Q_A, dst);
    if scalar {
        emit_fp_src_scalar(asm, Q_B, src, mem, !double);
    } else {
        emit_xmm_src(asm, Q_B, src, mem);
    }
    match imm & 7 {
        0 => asm.fcmeq_v(Q_C, Q_A, Q_B, double),
        1 => asm.fcmgt_v(Q_C, Q_B, Q_A, double),
        2 => asm.fcmge_v(Q_C, Q_B, Q_A, double),
        3 => {
            // UNORD = !(a==a & b==b).
            asm.fcmeq_v(Q_D, Q_A, Q_A, double);
            asm.fcmeq_v(Q_E, Q_B, Q_B, double);
            asm.and_v(Q_D, Q_D, Q_E);
            asm.mvn_v(Q_C, Q_D);
        }
        4 => {
            asm.fcmeq_v(Q_C, Q_A, Q_B, double);
            asm.mvn_v(Q_C, Q_C);
        }
        5 => {
            asm.fcmgt_v(Q_C, Q_B, Q_A, double);
            asm.mvn_v(Q_C, Q_C);
        }
        6 => {
            asm.fcmge_v(Q_C, Q_B, Q_A, double);
            asm.mvn_v(Q_C, Q_C);
        }
        _ => {
            // ORD = a==a & b==b.
            asm.fcmeq_v(Q_D, Q_A, Q_A, double);
            asm.fcmeq_v(Q_E, Q_B, Q_B, double);
            asm.and_v(Q_C, Q_D, Q_E);
        }
    }
    if scalar {
        asm.ins_v_lane0(Q_A, 0, Q_C, if double { 3 } else { 2 });
        emit_xmm_store_q(asm, Q_A, dst);
    } else {
        emit_xmm_store_q(asm, Q_C, dst);
    }
}

/// Aplica o arredondamento do MXCSR ao escalar em `qsrc` e deixa o
/// resultado em `qdst` (S se `single`, D se não). `trunc=true` usa
/// `FRINTZ` direto; senão o modo vem dos bits 13-14 do MXCSR
/// (0=nearest-even, 1=down, 2=up, 3=zero). Usa `CBZ` (não toca em
/// NZCV) e remenda os desvios com `patch_bcond`/`patch_branch`.
fn emit_frint_mxcsr_scalar(asm: &mut Asm, qdst: u32, qsrc: u32, single: bool, trunc: bool) {
    let dbl = !single;
    if trunc {
        asm.frint_s(qdst, qsrc, 3, dbl);
        return;
    }
    asm.ldr_w(X10, X0, MXCSR_OFF);
    asm.ubfm_x(X10, X10, 13, 14);
    let cbz0 = asm.len();
    asm.cbz_w(X10, 0);
    asm.sub_imm_w(X10, X10, 1);
    let cbz1 = asm.len();
    asm.cbz_w(X10, 0);
    asm.sub_imm_w(X10, X10, 1);
    let cbz2 = asm.len();
    asm.cbz_w(X10, 0);
    asm.frint_s(qdst, qsrc, 3, dbl);
    let b0 = asm.len();
    asm.b(0);
    let l_nearest = asm.len();
    asm.frint_s(qdst, qsrc, 0, dbl);
    let b1 = asm.len();
    asm.b(0);
    let l_down = asm.len();
    asm.frint_s(qdst, qsrc, 1, dbl);
    let b2 = asm.len();
    asm.b(0);
    let l_up = asm.len();
    asm.frint_s(qdst, qsrc, 2, dbl);
    let l_end = asm.len();
    asm.patch_bcond(cbz0, l_nearest);
    asm.patch_bcond(cbz1, l_down);
    asm.patch_bcond(cbz2, l_up);
    asm.patch_branch(b0, l_end);
    asm.patch_branch(b1, l_end);
    asm.patch_branch(b2, l_end);
}

/// Como `emit_frint_mxcsr_scalar`, na forma vetorial (4S ou 2D).
fn emit_frint_mxcsr_vec(asm: &mut Asm, qdst: u32, qsrc: u32, double: bool, trunc: bool) {
    if trunc {
        asm.frint_v(qdst, qsrc, 3, double);
        return;
    }
    asm.ldr_w(X10, X0, MXCSR_OFF);
    asm.ubfm_x(X10, X10, 13, 14);
    let cbz0 = asm.len();
    asm.cbz_w(X10, 0);
    asm.sub_imm_w(X10, X10, 1);
    let cbz1 = asm.len();
    asm.cbz_w(X10, 0);
    asm.sub_imm_w(X10, X10, 1);
    let cbz2 = asm.len();
    asm.cbz_w(X10, 0);
    asm.frint_v(qdst, qsrc, 3, double);
    let b0 = asm.len();
    asm.b(0);
    let l_nearest = asm.len();
    asm.frint_v(qdst, qsrc, 0, double);
    let b1 = asm.len();
    asm.b(0);
    let l_down = asm.len();
    asm.frint_v(qdst, qsrc, 1, double);
    let b2 = asm.len();
    asm.b(0);
    let l_up = asm.len();
    asm.frint_v(qdst, qsrc, 2, double);
    let l_end = asm.len();
    asm.patch_bcond(cbz0, l_nearest);
    asm.patch_bcond(cbz1, l_down);
    asm.patch_bcond(cbz2, l_up);
    asm.patch_branch(b0, l_end);
    asm.patch_branch(b1, l_end);
    asm.patch_branch(b2, l_end);
}

/// Máscara de inválido (NaN, >= 2^31 ou < -2^31) dos valores float
/// FRINTados em `q`: devolve em `qmask` (lanes all-ones/zero).
/// `double`: 2D vs 4S. Usa Q_E/Q_F como scratch. O limite inferior
/// é necessário no caminho 2D: o `FCVTZS V.2D` satura p/ i64 (e o
/// `XTN` pega os 32 bits baixos — um valor < -2^31 vira 0 em vez de
/// `0x80000000`); no caminho 4S o `FCVTZS` já satura p/ i32, mas a
/// máscara dá o mesmo resultado, então o check é uniforme.
fn emit_fp2int_invalid_mask(asm: &mut Asm, q: u32, qmask: u32, double: bool) {
    if double {
        asm.mov_imm_x64(X10, 0x41E0_0000_0000_0000);
        asm.fmov_d_x(Q_E, X10);
        asm.dup_v_lane0(Q_E, Q_E, 3);
    } else {
        asm.mov_imm_w(X10, 0x4F00_0000);
        asm.fmov_s_w(Q_E, X10);
        asm.dup_v_lane0(Q_E, Q_E, 2);
    }
    asm.fcmeq_v(qmask, q, q, double);
    asm.mvn_v(qmask, qmask);
    asm.fcmge_v(Q_F, q, Q_E, double);
    asm.orr_v(qmask, qmask, Q_F);
    // Limite inferior: q < -2^31 (o valor -2^31 em si é válido).
    if double {
        asm.mov_imm_x64(X10, 0xC1E0_0000_0000_0000);
        asm.fmov_d_x(Q_E, X10);
        asm.dup_v_lane0(Q_E, Q_E, 3);
    } else {
        asm.mov_imm_w(X10, 0xCF00_0000);
        asm.fmov_s_w(Q_E, X10);
        asm.dup_v_lane0(Q_E, Q_E, 2);
    }
    asm.fcmgt_v(Q_F, Q_E, q, double);
    asm.orr_v(qmask, qmask, Q_F);
}

/// Aplica a máscara de inválido ao resultado inteiro em `qout`:
/// lanes inválidas viram `0x80000000`. `double`: a máscara é 2D
/// (precisa de `XTN` p/ 2S antes do `BSL`) vs 4S.
fn emit_fp2int_apply_mask(asm: &mut Asm, qout: u32, qmask: u32, double: bool) {
    asm.mov_imm_w(X10, 0x8000_0000);
    asm.dup_v_gpr(Q_F, X10, 2);
    // `BIT`: lanes inválidas pegam 0x80000000 (Q_F), as demais mantêm
    // o valor convertido (qout).
    if double {
        asm.xtn_v(Q_E, qmask, true, false);
        asm.bit_v(qout, Q_F, Q_E);
    } else {
        asm.bit_v(qout, Q_F, qmask);
    }
}

/// Emite uma instrução SSE (`Sse`) — só chamada para variantes que o
/// `sse_supported` aceita (o `translate` quebra o bloco antes das demais).
/// Convenções: o estado vivo mora no array; Q0..=Q7 são rascunho morto
/// entre instruções; `X10` é o temporário GPR; `X_EA` (`X5`) é o endereço
/// efetivo (via `emit_ea`, que destrói `W3`/`W4`).
///
/// Ordem de acesso à memória (precise resume): os operandos são lidos
/// primeiro e o destino só é escrito depois — se um load faltar, nada foi
/// mutado e o interpretador reexecuta a instrução do zero.
fn emit_sse(asm: &mut Asm, s: &Sse) {
    asm.ea_invalidate_all();
    use Sse::*;
    match s {
        // -- (a) moves -------------------------------------------------
        Load { dst, mem, .. } => {
            emit_ea(asm, mem, false);
            asm.ldr_q(Q_A, X_EA, 0);
            emit_xmm_store_q(asm, Q_A, *dst);
        }
        Store { src, mem, .. } => {
            emit_xmm_load_q(asm, Q_A, *src);
            emit_ea(asm, mem, false);
            asm.str_q(Q_A, X_EA, 0);
            if !smc_skip_mem(mem) {
                emit_smc_bump(asm, X3, 16);
            }
        }
        MovReg { dst, src } => {
            emit_xmm_load_q(asm, Q_A, *src);
            emit_xmm_store_q(asm, Q_A, *dst);
        }
        Movd { dst, mem, src_xmm } => {
            if let Some(m) = mem {
                emit_ea(asm, m, false);
                asm.ldr_w(X10, X_EA, 0);
                asm.str_w(X10, X0, xmm_off(*dst));
                emit_xmm_zero_words(asm, *dst, 1);
            } else if let Some(sx) = src_xmm {
                emit_xmm_load_q(asm, Q_A, *sx);
                asm.umov_w(X10, Q_A, 0, 2);
                asm.str_w(X10, X0, xmm_off(*dst));
                emit_xmm_zero_words(asm, *dst, 1);
            }
            // Sem fonte (nem mem nem reg): o interpretador não faz nada.
        }
        MovssLoad { dst, src_xmm, mem } => {
            if let Some(sx) = src_xmm {
                // reg-reg: só a lane 0 muda; lanes 1..3 preservadas.
                emit_xmm_load_q(asm, Q_A, *sx);
                asm.umov_w(X10, Q_A, 0, 2);
                asm.str_w(X10, X0, xmm_off(*dst));
            } else if let Some(m) = mem {
                // de memória: lane 0 = m32, lanes 1..3 zeradas.
                emit_ea(asm, m, false);
                asm.ldr_w(X10, X_EA, 0);
                asm.str_w(X10, X0, xmm_off(*dst));
                emit_xmm_zero_words(asm, *dst, 1);
            }
        }
        MovssStore { src, mem } => {
            emit_xmm_load_q(asm, Q_A, *src);
            asm.umov_w(X10, Q_A, 0, 2);
            emit_ea(asm, mem, false);
            asm.str_w(X10, X_EA, 0);
            if !smc_skip_mem(mem) {
                emit_smc_bump(asm, X3, 4);
            }
        }
        MovsdLoad { dst, src_xmm, mem } => {
            if let Some(sx) = src_xmm {
                // reg-reg: só o double baixo muda; o alto é preservado.
                emit_xmm_load_q(asm, Q_A, *sx);
                asm.umov_x(X10, Q_A, 0);
                asm.str_x(X10, X0, xmm_off(*dst));
            } else if let Some(m) = mem {
                // de memória: double baixo = m64, double alto zerado.
                emit_ea(asm, m, false);
                asm.ldr_x(X10, X_EA, 0);
                asm.str_x(X10, X0, xmm_off(*dst));
                emit_xmm_zero_words(asm, *dst, 2);
            }
        }
        MovsdStore { src, mem } => {
            emit_xmm_load_q(asm, Q_A, *src);
            asm.umov_x(X10, Q_A, 0);
            emit_ea(asm, mem, false);
            asm.str_x(X10, X_EA, 0);
            if !smc_skip_mem(mem) {
                emit_smc_bump(asm, X3, 8);
            }
        }
        MovLps {
            dst,
            src,
            mem,
            high,
            store,
        } => {
            let half = u32::from(*high);
            if *store {
                // Store de 64 bits (metade baixa ou alta da fonte).
                if let Some(m) = mem {
                    emit_xmm_load_q(asm, Q_A, *src);
                    asm.umov_x(X10, Q_A, half);
                    emit_ea(asm, m, false);
                    asm.str_x(X10, X_EA, 0);
                    if !smc_skip_mem(m) {
                        emit_smc_bump(asm, X3, 8);
                    }
                }
            } else if let Some(m) = mem {
                // Load de 64 bits; a outra metade é preservada.
                emit_xmm_load_q(asm, Q_A, *dst);
                emit_ea(asm, m, false);
                asm.ldr_x(X10, X_EA, 0);
                asm.ins_v_gpr(Q_A, half, X10, 3);
                emit_xmm_store_q(asm, Q_A, *dst);
            } else {
                // reg-reg `movlhps`: dst[2..3] = src[0..1].
                emit_xmm_load_q(asm, Q_A, *dst);
                emit_xmm_load_q(asm, Q_B, *src);
                asm.ins_v_lane0(Q_A, 1, Q_B, 3);
                emit_xmm_store_q(asm, Q_A, *dst);
            }
        }
        Movhlps { dst, src } => {
            // dst[0..1] = src[2..3]; dst[2..3] preservado.
            emit_xmm_load_q(asm, Q_A, *src);
            asm.umov_w(X10, Q_A, 2, 2);
            asm.str_w(X10, X0, xmm_off(*dst));
            asm.umov_w(X10, Q_A, 3, 2);
            asm.str_w(X10, X0, xmm_off(*dst) + 4);
        }
        MovdGpr { dst, src_gpr } => {
            asm.ldr_w(X10, X0, *src_gpr as u32 * 4);
            asm.str_w(X10, X0, xmm_off(*dst));
            emit_xmm_zero_words(asm, *dst, 1);
        }
        MovdToGpr { dst_gpr, src } => {
            emit_xmm_load_q(asm, Q_A, *src);
            asm.umov_w(X10, Q_A, 0, 2);
            asm.str_w(X10, X0, *dst_gpr as u32 * 4);
        }
        MovdStore { src, mem } => {
            emit_xmm_load_q(asm, Q_A, *src);
            asm.umov_w(X10, Q_A, 0, 2);
            emit_ea(asm, mem, false);
            asm.str_w(X10, X_EA, 0);
            if !smc_skip_mem(mem) {
                emit_smc_bump(asm, X3, 4);
            }
        }
        MovQ2 { dst, src, to_xmm } => {
            if *to_xmm {
                // `movq2dq`: xmm = zero-ext(mm).
                asm.ldr_x(X10, X0, mm_off(*src));
                asm.str_x(X10, X0, xmm_off(*dst));
                emit_xmm_zero_words(asm, *dst, 2);
            } else {
                // `movdq2q`: mm = low64(xmm).
                emit_xmm_load_q(asm, Q_A, *src);
                asm.umov_x(X10, Q_A, 0);
                asm.str_x(X10, X0, mm_off(*dst));
            }
        }
        MovqXmm { dst, src_xmm, mem } => {
            if let Some(m) = mem {
                emit_ea(asm, m, false);
                asm.ldr_x(X10, X_EA, 0);
                asm.str_x(X10, X0, xmm_off(*dst));
                emit_xmm_zero_words(asm, *dst, 2);
            } else if let Some(sx) = src_xmm {
                emit_xmm_load_q(asm, Q_A, *sx);
                asm.umov_x(X10, Q_A, 0);
                asm.str_x(X10, X0, xmm_off(*dst));
                emit_xmm_zero_words(asm, *dst, 2);
            }
            // Sem fonte: o interpretador não faz nada.
        }
        // `movq mm,mm/m64` e `movq m64,mm` (64 bits, arquivo `regs.mm` —
        // NÃO toca os 128 bits do XMM, como o interpretador). O
        // `movq` do `memset` MMX do SND do Batman executa ~51k vezes
        // em 500M; antes caía no interpretador.
        Movq { dst, src_xmm, mem } => {
            if let Some(m) = mem {
                emit_ea(asm, m, false);
                asm.ldr_x(X10, X_EA, 0);
                asm.str_x(X10, X0, mm_off(*dst));
            } else if let Some(sx) = src_xmm {
                asm.ldr_x(X10, X0, mm_off(*sx));
                asm.str_x(X10, X0, mm_off(*dst));
            }
            // Sem fonte: o interpretador não faz nada.
        }
        MovqStore { src, mem } => {
            asm.ldr_x(X10, X0, mm_off(*src));
            emit_ea(asm, mem, false);
            asm.str_x(X10, X_EA, 0);
            if !smc_skip_mem(mem) {
                emit_smc_bump(asm, X3, 8);
            }
        }
        Ldmxcsr(m) => {
            emit_ea(asm, m, false);
            asm.ldr_w(X10, X_EA, 0);
            asm.str_w(X10, X0, MXCSR_OFF);
        }
        Stmxcsr(m) => {
            asm.ldr_w(X10, X0, MXCSR_OFF);
            emit_ea(asm, m, false);
            asm.str_w(X10, X_EA, 0);
            if !smc_skip_mem(m) {
                emit_smc_bump(asm, X3, 4);
            }
        }
        Fence => {}
        // -- (b) aritmética FP, lógicas, shuffles --------------------
        Addps { dst, src, mem } => emit_fp_arith_vec(asm, 0, false, *dst, *src, mem),
        Mulps { dst, src, mem } => emit_fp_arith_vec(asm, 1, false, *dst, *src, mem),
        Subps { dst, src, mem } => emit_fp_arith_vec(asm, 2, false, *dst, *src, mem),
        Divps { dst, src, mem } => emit_fp_arith_vec(asm, 3, false, *dst, *src, mem),
        ArithFp {
            dst,
            src,
            mem,
            op,
            kind,
        } => match kind {
            0 => emit_fp_arith_vec(asm, *op, false, *dst, *src, mem),
            1 => emit_fp_arith_scalar(asm, *op, true, *dst, *src, mem),
            2 => emit_fp_arith_vec(asm, *op, true, *dst, *src, mem),
            _ => emit_fp_arith_scalar(asm, *op, false, *dst, *src, mem),
        },
        Pxor { dst, src, mem, mmx } => {
            emit_vec_load(asm, Q_A, *dst, *mmx);
            emit_vec_src(asm, Q_B, *src, mem, *mmx);
            asm.eor_v(Q_A, Q_A, Q_B);
            emit_vec_store(asm, Q_A, *dst, *mmx);
        }
        Pand { dst, src, mem, mmx } => {
            emit_vec_load(asm, Q_A, *dst, *mmx);
            emit_vec_src(asm, Q_B, *src, mem, *mmx);
            asm.and_v(Q_A, Q_A, Q_B);
            emit_vec_store(asm, Q_A, *dst, *mmx);
        }
        Por { dst, src, mem, mmx } => {
            emit_vec_load(asm, Q_A, *dst, *mmx);
            emit_vec_src(asm, Q_B, *src, mem, *mmx);
            asm.orr_v(Q_A, Q_A, Q_B);
            emit_vec_store(asm, Q_A, *dst, *mmx);
        }
        Pandn { dst, src, mem, mmx } => {
            // `dst = ~dst & src` = `BIC(src, dst)`.
            emit_vec_load(asm, Q_A, *dst, *mmx);
            emit_vec_src(asm, Q_B, *src, mem, *mmx);
            asm.bic_v(Q_A, Q_B, Q_A);
            emit_vec_store(asm, Q_A, *dst, *mmx);
        }
        Shufps { dst, src, mem, imm } => {
            emit_xmm_load_q(asm, Q_A, *dst);
            emit_xmm_src(asm, Q_B, *src, mem);
            for i in 0..4u32 {
                let q = if i < 2 { Q_A } else { Q_B };
                let sel = (imm >> (2 * i)) & 3;
                asm.umov_w(X10, q, sel as u32, 2);
                asm.ins_v_gpr(Q_C, i, X10, 2);
            }
            emit_xmm_store_q(asm, Q_C, *dst);
        }
        Shufpd { dst, src, mem, imm } => {
            // lo = (imm&1) ? src.D1 : dst.D0; hi = (imm&2) ? src.D1
            // : dst.D1. Q_C começa como cópia do destino.
            emit_xmm_load_q(asm, Q_A, *dst);
            emit_xmm_src(asm, Q_B, *src, mem);
            asm.orr_v(Q_C, Q_A, Q_A);
            if imm & 1 != 0 {
                asm.umov_x(X10, Q_B, 1);
                asm.ins_v_gpr(Q_C, 0, X10, 3);
            }
            if imm & 2 != 0 {
                asm.umov_x(X10, Q_B, 1);
                asm.ins_v_gpr(Q_C, 1, X10, 3);
            }
            emit_xmm_store_q(asm, Q_C, *dst);
        }
        Pshuf {
            dst,
            src,
            mem,
            imm,
            kind,
        } => match kind {
            // `pshufw`: 4 words do `mm` fonte (zero-estendido).
            0 => {
                emit_mm_src_d(asm, Q_B, *src, mem);
                for i in 0..4u32 {
                    let sel = (imm >> (2 * i)) & 3;
                    asm.umov_w(X10, Q_B, sel as u32, 1);
                    asm.ins_v_gpr(Q_C, i, X10, 1);
                }
                emit_mm_store_d(asm, Q_C, *dst);
            }
            // `pshufd`: 4 dwords da fonte.
            1 => {
                emit_xmm_src(asm, Q_B, *src, mem);
                for i in 0..4u32 {
                    let sel = (imm >> (2 * i)) & 3;
                    asm.umov_w(X10, Q_B, sel as u32, 2);
                    asm.ins_v_gpr(Q_C, i, X10, 2);
                }
                emit_xmm_store_q(asm, Q_C, *dst);
            }
            // `pshuflw`: words baixas da fonte; altas preservadas.
            2 => {
                emit_xmm_load_q(asm, Q_A, *dst);
                emit_xmm_src(asm, Q_B, *src, mem);
                asm.orr_v(Q_C, Q_A, Q_A);
                for i in 0..4u32 {
                    let sel = (imm >> (2 * i)) & 3;
                    asm.umov_w(X10, Q_B, sel as u32, 1);
                    asm.ins_v_gpr(Q_C, i, X10, 1);
                }
                emit_xmm_store_q(asm, Q_C, *dst);
            }
            // `pshufhw`: words altas da fonte; baixas preservadas.
            _ => {
                emit_xmm_load_q(asm, Q_A, *dst);
                emit_xmm_src(asm, Q_B, *src, mem);
                asm.orr_v(Q_C, Q_A, Q_A);
                for i in 0..4u32 {
                    let sel = (imm >> (2 * i)) & 3;
                    asm.umov_w(X10, Q_B, 4 + sel as u32, 1);
                    asm.ins_v_gpr(Q_C, 4 + i, X10, 1);
                }
                emit_xmm_store_q(asm, Q_C, *dst);
            }
        },
        // -- (c) vetores inteiros --------------------------------------
        Padd {
            dst,
            src,
            mem,
            size,
            mmx,
        } => {
            emit_vec_load(asm, Q_A, *dst, *mmx);
            emit_vec_src(asm, Q_B, *src, mem, *mmx);
            asm.addsub_v(Q_A, Q_A, Q_B, sse_size_log(*size), false);
            emit_vec_store(asm, Q_A, *dst, *mmx);
        }
        Psub {
            dst,
            src,
            mem,
            size,
            mmx,
        } => {
            emit_vec_load(asm, Q_A, *dst, *mmx);
            emit_vec_src(asm, Q_B, *src, mem, *mmx);
            asm.addsub_v(Q_A, Q_A, Q_B, sse_size_log(*size), true);
            emit_vec_store(asm, Q_A, *dst, *mmx);
        }
        Pcmpeq {
            dst,
            src,
            mem,
            size,
            mmx,
        } => {
            emit_vec_load(asm, Q_A, *dst, *mmx);
            emit_vec_src(asm, Q_B, *src, mem, *mmx);
            asm.cmeq_v(Q_A, Q_A, Q_B, sse_size_log(*size));
            emit_vec_store(asm, Q_A, *dst, *mmx);
        }
        Pcmpgt {
            dst,
            src,
            mem,
            size,
            mmx,
        } => {
            emit_vec_load(asm, Q_A, *dst, *mmx);
            emit_vec_src(asm, Q_B, *src, mem, *mmx);
            asm.cmgt_v(Q_A, Q_A, Q_B, sse_size_log(*size));
            emit_vec_store(asm, Q_A, *dst, *mmx);
        }
        Punpck {
            dst,
            src,
            mem,
            high,
            size,
            mmx,
        } => {
            if *mmx {
                // MMX (64 bits, zero-estendido): o `ZIP1` de 128 bits
                // dá o `punpckl*` nos 64 bits baixos (intercala as
                // metades baixas). O `punpckh*` intercala as metades
                // ALTAS dos 64 bits — o `ZIP2` de 128 bits pegaria os
                // elementos 8..15 (zeros), não os 4..7: desloca as duas
                // fontes 32 bits p/ a direita (`USHR 2D`) e usa o
                // `ZIP1`, que então intercala exatamente as metades
                // altas originais.
                emit_mm_load_d(asm, Q_A, *dst);
                emit_mm_src_d(asm, Q_B, *src, mem);
                let sl = sse_size_log(*size);
                if *high {
                    asm.ushr_v_imm(Q_A, Q_A, 32, 3);
                    asm.ushr_v_imm(Q_B, Q_B, 32, 3);
                }
                asm.zip1_v(Q_A, Q_A, Q_B, sl);
                emit_mm_store_d(asm, Q_A, *dst);
            } else {
                emit_xmm_load_q(asm, Q_A, *dst);
                emit_xmm_src(asm, Q_B, *src, mem);
                let sl = sse_size_log(*size);
                if *high {
                    asm.zip2_v(Q_A, Q_A, Q_B, sl);
                } else {
                    asm.zip1_v(Q_A, Q_A, Q_B, sl);
                }
                emit_xmm_store_q(asm, Q_A, *dst);
            }
        }
        Pack {
            dst,
            src,
            mem,
            op,
            mmx,
        } => {
            if *mmx {
                // MMX (64 bits): `SQXTN` (low) estreita os 4H baixos
                // de A p/ os bytes 0..3 de Q_C (bytes 4..7 = estreita
                // dos zeros altos) e o `SQXTN2` (high) põe os 4H de B
                // nos bytes 8..11 de Q_C; o `INS` junta os dois
                // pedaços nos 8 bytes baixos. `packssdw` (op 1) idem
                // com words (4S→4H).
                emit_mm_load_d(asm, Q_A, *dst);
                emit_mm_src_d(asm, Q_B, *src, mem);
                match op {
                    // `packsswb`: 4H→4B com sinal.
                    0 => {
                        asm.sqxtn_v8b(Q_C, Q_A, false);
                        asm.sqxtn_v8b(Q_C, Q_B, true);
                        // Word 2 de Q_C = pack(B) (bytes 0..3).
                        asm.umov_w(X10, Q_C, 2, 2);
                        asm.ins_v_gpr(Q_C, 1, X10, 2);
                    }
                    // `packssdw`: 2S→2H com sinal.
                    1 => {
                        asm.sqxtn_v(Q_C, Q_A, false, false);
                        asm.sqxtn_v(Q_C, Q_B, false, true);
                        // Words 4 e 5 de Q_C = pack(B) (words 0..1).
                        asm.umov_w(X10, Q_C, 4, 1);
                        asm.ins_v_gpr(Q_C, 2, X10, 1);
                        asm.umov_w(X10, Q_C, 5, 1);
                        asm.ins_v_gpr(Q_C, 3, X10, 1);
                    }
                    // `packuswb`: 4H→4B sem sinal.
                    _ => {
                        asm.sqxtun_v8b(Q_C, Q_A, false);
                        asm.sqxtun_v8b(Q_C, Q_B, true);
                        asm.umov_w(X10, Q_C, 2, 2);
                        asm.ins_v_gpr(Q_C, 1, X10, 2);
                    }
                }
                emit_mm_store_d(asm, Q_C, *dst);
            } else {
                emit_xmm_load_q(asm, Q_A, *dst);
                emit_xmm_src(asm, Q_B, *src, mem);
                match op {
                    // `packsswb`: 8H→8B com sinal.
                    0 => {
                        asm.sqxtn_v8b(Q_C, Q_A, false);
                        asm.sqxtn_v8b(Q_C, Q_B, true);
                    }
                    // `packssdw`: 4S→4H com sinal.
                    1 => {
                        asm.sqxtn_v(Q_C, Q_A, false, false);
                        asm.sqxtn_v(Q_C, Q_B, false, true);
                    }
                    // `packuswb`: 8H→8B sem sinal.
                    _ => {
                        asm.sqxtun_v8b(Q_C, Q_A, false);
                        asm.sqxtun_v8b(Q_C, Q_B, true);
                    }
                }
                emit_xmm_store_q(asm, Q_C, *dst);
            }
        }
        Psat {
            dst,
            src,
            mem,
            size,
            is_sub,
            signed,
            mmx,
        } => {
            emit_vec_load(asm, Q_A, *dst, *mmx);
            emit_vec_src(asm, Q_B, *src, mem, *mmx);
            asm.sataddsub_v(Q_A, Q_A, Q_B, sse_size_log(*size), *is_sub, !signed);
            emit_vec_store(asm, Q_A, *dst, *mmx);
        }
        Pmul {
            dst,
            src,
            mem,
            kind,
            mmx,
        } => {
            emit_vec_load(asm, Q_A, *dst, *mmx);
            emit_vec_src(asm, Q_B, *src, mem, *mmx);
            match kind {
                // `pmullw`: low 16 bits do produto.
                0 => {
                    asm.mul_v8h(Q_A, Q_A, Q_B);
                    emit_vec_store(asm, Q_A, *dst, *mmx);
                }
                // `pmulhw`/`pmulhuw`: high 16 bits do produto. O
                // `SMULL2` (metade alta) multiplica zeros nas formas
                // MMX (entradas zero-estendidas) e some no store de
                // 64 bits.
                1 | 3 => {
                    let unsigned = *kind == 3;
                    asm.mull_v(Q_C, Q_A, Q_B, false, false, unsigned);
                    asm.mull_v(Q_D, Q_A, Q_B, false, true, unsigned);
                    asm.ushr_v_imm(Q_C, Q_C, 16, 2);
                    asm.ushr_v_imm(Q_D, Q_D, 16, 2);
                    asm.xtn_v(Q_E, Q_C, false, false);
                    asm.xtn_v(Q_E, Q_D, false, true);
                    emit_vec_store(asm, Q_E, *dst, *mmx);
                }
                // `pmaddwd`: multiplica pares e soma (com wrap). O
                // `ADDP` soma os pares da metade baixa — os 2 dwords
                // do resultado MMX — e zeros na alta.
                2 => {
                    asm.mull_v(Q_C, Q_A, Q_B, false, false, false);
                    asm.mull_v(Q_D, Q_A, Q_B, false, true, false);
                    asm.addp_v4s(Q_E, Q_C, Q_D);
                    emit_vec_store(asm, Q_E, *dst, *mmx);
                }
                // `pmuludq`: dwords pares sem sinal → 64 bits. O
                // `UZP1` pega os dwords pares; o produto baixo
                // (A0*B0) é o único do resultado MMX.
                _ => {
                    asm.uzp1_v4s(Q_C, Q_A, Q_A);
                    asm.uzp1_v4s(Q_D, Q_B, Q_B);
                    asm.mull_v(Q_E, Q_C, Q_D, true, false, true);
                    emit_vec_store(asm, Q_E, *dst, *mmx);
                }
            }
        }
        PminMax {
            dst,
            src,
            mem,
            is_max,
            size,
            mmx,
        } => {
            emit_vec_load(asm, Q_A, *dst, *mmx);
            emit_vec_src(asm, Q_B, *src, mem, *mmx);
            if *size == 2 {
                // words com sinal.
                asm.sminmax_v(Q_A, Q_A, Q_B, 1, *is_max);
            } else {
                // bytes sem sinal.
                asm.uminmax_v(Q_A, Q_A, Q_B, 0, *is_max);
            }
            emit_vec_store(asm, Q_A, *dst, *mmx);
        }
        Psadbw { dst, src, mem, mmx } => {
            emit_vec_load(asm, Q_A, *dst, *mmx);
            emit_vec_src(asm, Q_B, *src, mem, *mmx);
            asm.uabd_v(Q_C, Q_A, Q_B, 0);
            asm.uaddlp_v(Q_D, Q_C, 0);
            asm.uaddlp_v(Q_E, Q_D, 1);
            // `UADDLP V.2D`: soma os pares de 32 bits → as somas de
            // 8 bytes em cada double (palavras altas zeradas). Na forma
            // MMX a soma baixa é o resultado (16 bits) e a alta é 0.
            asm.uaddlp_v(Q_F, Q_E, 2);
            emit_vec_store(asm, Q_F, *dst, *mmx);
        }
        Pshift {
            dst,
            imm,
            op,
            size,
            mmx,
        } => {
            let bits = 8 * (*size as u32);
            let cnt = *imm as u32;
            let sl = sse_size_log(*size);
            if *mmx {
                emit_mm_load_d(asm, Q_A, *dst);
            } else {
                emit_xmm_load_q(asm, Q_A, *dst);
            }
            if cnt == 0 {
                // no-op.
            } else if cnt >= bits {
                match op {
                    // `psra`: count >= bits preenche com o sinal.
                    1 => asm.sshr_v_imm(Q_A, Q_A, bits - 1, sl),
                    _ => asm.eor_v(Q_A, Q_A, Q_A),
                }
            } else {
                match op {
                    0 => asm.ushr_v_imm(Q_A, Q_A, cnt, sl),
                    1 => asm.sshr_v_imm(Q_A, Q_A, cnt, sl),
                    _ => asm.shl_v_imm(Q_A, Q_A, cnt, sl),
                }
            }
            if *mmx {
                emit_mm_store_d(asm, Q_A, *dst);
            } else {
                emit_xmm_store_q(asm, Q_A, *dst);
            }
        }
        PshiftDQ { dst, imm, left } => {
            let n = *imm as u32;
            if n == 0 {
                // no-op.
            } else if n >= 16 {
                emit_xmm_load_q(asm, Q_A, *dst);
                asm.eor_v(Q_A, Q_A, Q_A);
                emit_xmm_store_q(asm, Q_A, *dst);
            } else {
                emit_xmm_load_q(asm, Q_A, *dst);
                asm.eor_v(Q_H, Q_H, Q_H);
                // `EXT` extrai 16 bytes a partir de `imm` na
                // concatenação `Vm:Vn` (Vn = metade baixa).
                // Direita (`psrldq`, n): [old[n..15], 0×n] → Vn=old,
                // Vm=zero, imm=n. Esquerda (`pslldq`, n): [0×n,
                // old[0..15-n]] → Vn=zero, Vm=old, imm=16-n.
                if *left {
                    asm.ext_v(Q_C, Q_H, Q_A, 16 - n);
                } else {
                    asm.ext_v(Q_C, Q_A, Q_H, n);
                }
                emit_xmm_store_q(asm, Q_C, *dst);
            }
        }
        PshiftReg {
            dst,
            src,
            mem,
            op,
            size,
            mmx,
        } => {
            // Count = 64 bits baixos da fonte. O interpretador limita a
            // 255; o `USHL`/`SSHL` lê o count como **byte baixo com
            // sinal** (probe `out/neon-semantics.s`: 0xFF01 → +1), então
            // limitar a 127 dá o mesmo resultado que 255 (128..255 e
            // 127 saturam igual: 0 p/ esquerda e lógico, sinal p/
            // aritmético — probe `out/neon-shift-sat.s`).
            emit_vec_load(asm, Q_A, *dst, *mmx);
            emit_vec_src(asm, Q_B, *src, mem, *mmx);
            asm.umov_x(X10, Q_B, 0);
            asm.mov_imm_x64(X11, 127);
            asm.cmp_imm_x(X10, 127);
            asm.csel_x(X10, X10, X11, crate::aarch64::cond::LS);
            if *op != 2 {
                // Shifts p/ direita: `USHL`/`SSHL` usam count negativo.
                asm.sub_reg_x(X10, 31, X10);
            }
            let sl = sse_size_log(*size);
            asm.dup_v_gpr(Q_C, X10, sl);
            match op {
                0 => asm.ushl_v(Q_A, Q_A, Q_C, sl),
                1 => asm.sshl_v(Q_A, Q_A, Q_C, sl),
                _ => asm.ushl_v(Q_A, Q_A, Q_C, sl),
            }
            emit_vec_store(asm, Q_A, *dst, *mmx);
        }
        Pavg {
            dst,
            src,
            mem,
            size,
            mmx,
        } => {
            emit_vec_load(asm, Q_A, *dst, *mmx);
            emit_vec_src(asm, Q_B, *src, mem, *mmx);
            asm.urhadd_v(Q_A, Q_A, Q_B, sse_size_log(*size));
            emit_vec_store(asm, Q_A, *dst, *mmx);
        }
        // -- (d) FP misc: MinMax/Sqrt/Rsqrt/Cmp/Comis -----------------
        MinMaxFp {
            dst,
            src,
            mem,
            is_max,
            kind,
        } => match kind {
            0 => emit_minmax_fp(asm, *is_max, false, false, *dst, *src, mem),
            1 => emit_minmax_fp(asm, *is_max, false, true, *dst, *src, mem),
            2 => emit_minmax_fp(asm, *is_max, true, false, *dst, *src, mem),
            _ => emit_minmax_fp(asm, *is_max, true, true, *dst, *src, mem),
        },
        SqrtFp {
            dst,
            src,
            mem,
            kind,
        } => match kind {
            0 => emit_sqrt_fp(asm, false, false, *dst, *src, mem),
            1 => emit_sqrt_fp(asm, false, true, *dst, *src, mem),
            2 => emit_sqrt_fp(asm, true, false, *dst, *src, mem),
            _ => emit_sqrt_fp(asm, true, true, *dst, *src, mem),
        },
        RsqrtRcp {
            dst,
            src,
            mem,
            is_rcp,
            scalar,
        } => emit_rsqrt_rcp(asm, *is_rcp, *scalar, *dst, *src, mem),
        CmpFp {
            dst,
            src,
            mem,
            imm,
            kind,
        } => match kind {
            0 => emit_cmp_fp(asm, *imm, false, false, *dst, *src, mem),
            1 => emit_cmp_fp(asm, *imm, false, true, *dst, *src, mem),
            2 => emit_cmp_fp(asm, *imm, true, false, *dst, *src, mem),
            _ => emit_cmp_fp(asm, *imm, true, true, *dst, *src, mem),
        },
        Comis {
            dst,
            src,
            mem,
            double,
        } => {
            emit_xmm_load_q(asm, Q_A, *dst);
            emit_fp_src_scalar(asm, Q_B, *src, mem, !double);
            if *double {
                asm.fcmp_d(Q_A, Q_B);
            } else {
                asm.fcmp_s(Q_A, Q_B);
            }
            // `W_RES` = CF(1) | PF(4) | ZF(64), a partir do NZCV do
            // `FCMP` (N = menor, Z = igual, V = não-ordenado):
            // ZF = EQ | VS, CF = MI | VS, PF = VS.
            use crate::aarch64::cond;
            asm.mov_imm_w(X11, 64);
            asm.csel_w(X12, X11, 31, cond::EQ);
            asm.csel_w(X12, X11, X12, cond::VS);
            asm.mov_imm_w(X11, 4);
            asm.csel_w(X13, X11, 31, cond::VS);
            asm.mov_imm_w(X11, 1);
            asm.csel_w(X14, X11, 31, cond::MI);
            asm.csel_w(X14, X11, X14, cond::VS);
            asm.orr_reg_w(X10, X12, X13);
            asm.orr_reg_w(X10, X10, X14);
            asm.str_w(X10, X0, W_RES * 4);
            asm.mov_imm_w(X10, KIND_COMIS);
            asm.str_w(X10, X0, W_KIND * 4);
            // Comis não usa tamanho nas flags; grava 4 só por
            // uniformidade — o braço `KIND_COMIS` não lê o slot.
            store_flag_size(asm, 4);
        }
        // -- (e) conversões, Movmsk/Pextrw/Pinsrw --------------------
        Cvtsi2s {
            dst,
            src,
            mem,
            single,
            ..
        } => {
            // Fonte i32 (o interpretador lê m32 mesmo no `cvtsi2sd`;
            // o campo `width` é ignorado): GPR ou memória.
            match mem {
                Some(m) => {
                    emit_ea(asm, m, false);
                    asm.ldr_w(X10, X_EA, 0);
                }
                None => asm.ldr_w(X10, X0, *src as u32 * 4),
            }
            emit_xmm_load_q(asm, Q_A, *dst);
            if *single {
                asm.scvtf_s_w(Q_C, X10);
                asm.ins_v_lane0(Q_A, 0, Q_C, 2);
            } else {
                asm.scvtf_d_w(Q_C, X10);
                asm.ins_v_lane0(Q_A, 0, Q_C, 3);
            }
            emit_xmm_store_q(asm, Q_A, *dst);
        }
        Cvt2si {
            dst,
            src,
            mem,
            trunc,
            single,
        } => {
            emit_fp_src_scalar(asm, Q_B, *src, mem, *single);
            emit_frint_mxcsr_scalar(asm, Q_C, Q_B, *single, *trunc);
            // Máscara de inválido ANTES do `FCVTZS` (a máscara usa
            // `X10`, que vai guardar o resultado da conversão).
            emit_fp2int_invalid_mask(asm, Q_C, Q_D, !single);
            if *single {
                asm.fcvtzs_w_s(X10, Q_C);
            } else {
                asm.fcvtzs_w_d(X10, Q_C);
            }
            // Inválido (NaN, ±inf, fora de [-2^31, 2^31)) → 0x80000000.
            asm.umov_w(X11, Q_D, 0, 2);
            asm.mov_imm_w(X12, 0x8000_0000);
            asm.and_reg_w(X12, X12, X11);
            asm.bic_reg_w(X10, X10, X11);
            asm.orr_reg_w(X10, X10, X12);
            asm.str_w(X10, X0, *dst as u32 * 4);
        }
        CvtFp { dst, src, mem, op } => match op {
            // `cvtps2pd`: 2×f32 (baixos) → 2×f64.
            0 => {
                emit_xmm_src(asm, Q_B, *src, mem);
                asm.fcvtl_v2d(Q_C, Q_B);
                emit_xmm_store_q(asm, Q_C, *dst);
            }
            // `cvtpd2ps`: 2×f64 → 2×f32 (baixos), altos zerados.
            1 => {
                emit_xmm_src(asm, Q_B, *src, mem);
                asm.fcvtn_v2s(Q_C, Q_B);
                emit_xmm_store_q(asm, Q_C, *dst);
            }
            // `cvtss2sd`: f32 → f64 no double baixo, alto preservado.
            2 => {
                emit_xmm_load_q(asm, Q_A, *dst);
                emit_fp_src_scalar(asm, Q_B, *src, mem, true);
                asm.fcvt_d_s(Q_C, Q_B);
                asm.ins_v_lane0(Q_A, 0, Q_C, 3);
                emit_xmm_store_q(asm, Q_A, *dst);
            }
            // `cvtsd2ss`: f64 → f32 na lane 0, lanes 1..3 preservadas.
            3 => {
                emit_xmm_load_q(asm, Q_A, *dst);
                emit_fp_src_scalar(asm, Q_B, *src, mem, false);
                asm.fcvt_s_d(Q_C, Q_B);
                asm.ins_v_lane0(Q_A, 0, Q_C, 2);
                emit_xmm_store_q(asm, Q_A, *dst);
            }
            // `cvtdq2ps`: 4×i32 → 4×f32.
            4 => {
                emit_xmm_src(asm, Q_B, *src, mem);
                asm.scvtf_v(Q_C, Q_B, false);
                emit_xmm_store_q(asm, Q_C, *dst);
            }
            // `cvtps2dq` (rounding MXCSR) / `cvttps2dq` (trunca).
            5 | 6 => {
                emit_xmm_src(asm, Q_B, *src, mem);
                emit_frint_mxcsr_vec(asm, Q_C, Q_B, false, *op == 6);
                emit_fp2int_invalid_mask(asm, Q_C, Q_D, false);
                asm.fcvtzs_v(Q_C, Q_C, false);
                emit_fp2int_apply_mask(asm, Q_C, Q_D, false);
                emit_xmm_store_q(asm, Q_C, *dst);
            }
            // `cvtpd2dq` (rounding MXCSR) / `cvttpd2dq` (trunca):
            // 2×f64 → 2×i32 (baixos), altos zerados.
            7 | 8 => {
                emit_xmm_src(asm, Q_B, *src, mem);
                emit_frint_mxcsr_vec(asm, Q_C, Q_B, true, *op == 8);
                emit_fp2int_invalid_mask(asm, Q_C, Q_D, true);
                asm.fcvtzs_v(Q_C, Q_C, true);
                asm.xtn_v(Q_C, Q_C, true, false);
                emit_fp2int_apply_mask(asm, Q_C, Q_D, true);
                emit_xmm_store_q(asm, Q_C, *dst);
            }
            // `cvtdq2pd`: 2×i32 (baixos) → 2×f64.
            _ => {
                emit_xmm_src(asm, Q_B, *src, mem);
                asm.sxtl_v2d(Q_C, Q_B);
                asm.scvtf_v(Q_C, Q_C, true);
                emit_xmm_store_q(asm, Q_C, *dst);
            }
        },
        CvtPi2P {
            dst,
            src_mm,
            mem,
            to_double,
        } => {
            // Fonte: 64 bits do `mm` ou da memória.
            match mem {
                Some(m) => {
                    emit_ea(asm, m, false);
                    asm.ldr_x(X10, X_EA, 0);
                }
                None => asm.ldr_x(X10, X0, mm_off(*src_mm)),
            }
            asm.fmov_d_x(Q_B, X10);
            if *to_double {
                asm.sxtl_v2d(Q_C, Q_B);
                asm.scvtf_v(Q_C, Q_C, true);
            } else {
                asm.scvtf_v(Q_C, Q_B, false);
            }
            emit_xmm_store_q(asm, Q_C, *dst);
        }
        CvtP2Pi {
            dst_mm,
            src,
            mem,
            trunc,
            double,
        } => {
            emit_xmm_src(asm, Q_B, *src, mem);
            if *double {
                emit_frint_mxcsr_vec(asm, Q_C, Q_B, true, *trunc);
                emit_fp2int_invalid_mask(asm, Q_C, Q_D, true);
                asm.fcvtzs_v(Q_C, Q_C, true);
                asm.xtn_v(Q_C, Q_C, true, false);
                emit_fp2int_apply_mask(asm, Q_C, Q_D, true);
            } else {
                emit_frint_mxcsr_vec(asm, Q_C, Q_B, false, *trunc);
                emit_fp2int_invalid_mask(asm, Q_C, Q_D, false);
                asm.fcvtzs_v(Q_C, Q_C, false);
                emit_fp2int_apply_mask(asm, Q_C, Q_D, false);
            }
            // `mm` = low64 do resultado (2×i32 nos S lanes 0-1).
            asm.umov_x(X10, Q_C, 0);
            asm.str_x(X10, X0, mm_off(*dst_mm));
        }
        Movmsk { dst, src, kind } => {
            match kind {
                // `pmovmskb` MMX: MSB de cada byte do `mm` — só a
                // metade baixa do truque do kind 3 (o resultado tem 8
                // bits, não 16).
                2 => {
                    emit_mm_load_d(asm, Q_B, *src);
                    asm.mov_imm_x64(X12, 0x8080_8080_8080_8080);
                    asm.mov_imm_x64(X13, 0x0102_0408_1020_4080);
                    asm.umov_x(X11, Q_B, 0);
                    asm.and_reg_x(X11, X11, X12);
                    asm.lsr_imm_x(X11, X11, 7);
                    asm.mul_x(X11, X11, X13);
                    asm.lsr_imm_x(X11, X11, 56);
                    asm.str_w(X11, X0, *dst as u32 * 4);
                    return;
                }
                _ => {}
            }
            emit_xmm_load_q(asm, Q_B, *src);
            match kind {
                // `movmskps`: bit de sinal dos 4 floats.
                0 => {
                    asm.mov_imm_w(X10, 0);
                    for i in 0..4u32 {
                        asm.umov_w(X11, Q_B, i, 2);
                        asm.lsr_imm_w(X11, X11, 31);
                        asm.lsl_imm_w(X11, X11, i);
                        asm.orr_reg_w(X10, X10, X11);
                    }
                }
                // `movmskpd`: bit de sinal dos 2 doubles (bit 31
                // das palavras altas, lanes 1 e 3).
                1 => {
                    asm.umov_w(X10, Q_B, 1, 2);
                    asm.lsr_imm_w(X10, X10, 31);
                    asm.umov_w(X11, Q_B, 3, 2);
                    asm.lsr_imm_w(X11, X11, 31);
                    asm.lsl_imm_w(X11, X11, 1);
                    asm.orr_reg_w(X10, X10, X11);
                }
                // `pmovmskb` SSE2: MSB de cada byte do `xmm`.
                // Truque por metade de 64 bits: ((w & 0x8080..) >> 7)
                // * 0x0102040810204080 >> 56 (sem carry: cada byte
                // do produto fica < 256 — truque clássico de
                // Hacker's Delight).
                _ => {
                    asm.mov_imm_x64(X12, 0x8080_8080_8080_8080);
                    asm.mov_imm_x64(X13, 0x0102_0408_1020_4080);
                    asm.umov_x(X11, Q_B, 0);
                    asm.and_reg_x(X11, X11, X12);
                    asm.lsr_imm_x(X11, X11, 7);
                    asm.mul_x(X11, X11, X13);
                    asm.lsr_imm_x(X11, X11, 56);
                    asm.umov_x(X14, Q_B, 1);
                    asm.and_reg_x(X14, X14, X12);
                    asm.lsr_imm_x(X14, X14, 7);
                    asm.mul_x(X14, X14, X13);
                    asm.lsr_imm_x(X14, X14, 56);
                    // X14 < 256: o shift de 32 bits basta (o alto
                    // de X14 já é 0).
                    asm.lsl_imm_w(X14, X14, 8);
                    asm.orr_reg_x(X10, X11, X14);
                }
            }
            asm.str_w(X10, X0, *dst as u32 * 4);
        }
        Pextrw {
            dst_gpr,
            src,
            imm,
            mmx,
        } => {
            if *mmx {
                // `pextrw` MMX: word `imm & 3` do `mm`, zero-estendida
                // no GPR (escalar — sem passar pelo NEON).
                asm.ldr_x(X10, X0, mm_off(*src));
                let idx = (imm & 3) as u32;
                if idx != 0 {
                    asm.lsr_imm_x(X10, X10, 16 * idx);
                }
                asm.str_w(X10, X0, *dst_gpr as u32 * 4);
            } else {
                emit_xmm_load_q(asm, Q_B, *src);
                asm.umov_w(X10, Q_B, (imm & 7) as u32, 1);
                asm.str_w(X10, X0, *dst_gpr as u32 * 4);
            }
        }
        Pinsrw {
            dst,
            src_gpr,
            mem,
            imm,
            mmx,
        } => {
            match mem {
                Some(m) => {
                    emit_ea(asm, m, false);
                    asm.ldrh_w(X10, X_EA, 0);
                }
                None => asm.ldr_w(X10, X0, *src_gpr as u32 * 4),
            }
            if *mmx {
                // `pinsrw` MMX: insere os 16 bits baixos na word
                // `imm & 3` do `mm` (o resto é preservado).
                emit_mm_load_d(asm, Q_A, *dst);
                asm.ins_v_gpr(Q_A, (imm & 3) as u32, X10, 1);
                emit_mm_store_d(asm, Q_A, *dst);
            } else {
                emit_xmm_load_q(asm, Q_A, *dst);
                asm.ins_v_gpr(Q_A, (imm & 7) as u32, X10, 1);
                emit_xmm_store_q(asm, Q_A, *dst);
            }
        }
        MmxMovd { dst, src_gpr, mem } => {
            // `movd mm, r/m32`: carrega 32 bits e zera os 32 altos. O
            // `ldr_w` já zero-estende no X10, então um `str_x` grava o
            // `mm` completo (low + zeros).
            if let Some(m) = mem {
                emit_ea(asm, m, false);
                asm.ldr_w(X10, X_EA, 0);
            } else if let Some(g) = src_gpr {
                asm.ldr_w(X10, X0, *g as u32 * 4);
            } else {
                // Sem fonte: o interpretador não faz nada.
                return;
            }
            asm.str_x(X10, X0, mm_off(*dst));
        }
        MmxMovdStore { src, mem } => {
            // `movd m32, mm`: grava só os 32 bits baixos do `mm`.
            asm.ldr_w(X10, X0, mm_off(*src));
            emit_ea(asm, mem, false);
            asm.str_w(X10, X_EA, 0);
            if !smc_skip_mem(mem) {
                emit_smc_bump(asm, X3, 4);
            }
        }
        MmxMovdToGpr { dst_gpr, src } => {
            // `movd r32, mm`: grava os 32 bits baixos do `mm` no GPR.
            asm.ldr_w(X10, X0, mm_off(*src));
            asm.str_w(X10, X0, *dst_gpr as u32 * 4);
        }
        _ => unreachable!("variante Sse aceita sem codegen: {s:?}"),
    }
}

/// Carrega `op` (registrador, imediato ou memória) para `W dst`.
/// `Some((base, disp))` se `m` é `[reg+disp]` de 32 bits com disp em
/// [-256, 255] e sem índice — o acesso pode usar LDUR/STUR direto (o
/// deslocamento vai no próprio load/store) em vez de calcular o EA
/// completo. É o padrão dominante do jogo (`[ebp-X]`, locais da pilha).
/// Vale para os 3 tamanhos (1/2/4 bytes — `LDURB`/`LDURH`/`LDUR`):
/// antes só o tamanho 4 usava a forma rápida e os acessos de 1/2 bytes
/// pagavam o EA completo (`mov_imm`+`add`+`add`, 2–3 insns a mais por
/// acesso). Mix estático no Antz 1B: 2785 acessos 1/2 elegíveis (5,1%
/// dos explícitos).
fn mem_ldur_form(m: &MemOperand) -> Option<(u8, i32)> {
    if m.index.is_none() && (-256..=255).contains(&m.disp) {
        m.base.map(|b| (b, m.disp))
    } else {
        None
    }
}

/// Alcance máximo do imediato sem sinal do `LDR`/`LDRB`/`LDRH` por
/// tamanho (ARM ARM, "Load/store (unsigned immediate)": campo de 12 bits
/// escalado pelo tamanho — 4 bytes: 0..=16380; 2 bytes: 0..=8190;
/// 1 byte: 0..=4095).
fn ldr_imm_max(size: u8) -> i32 {
    match size {
        1 => 4095,
        2 => 8190,
        _ => 16380,
    }
}

/// `Some((base, disp))` se `m` é `[reg+disp]` de 32 bits com disp positivo
/// que cabe no imediato sem sinal do `LDR` (forma com offset imediato) e
/// está alinhado ao tamanho — o complemento do LDUR ([-256, 255]) para
/// deslocamentos grandes. Disp em [0, 255] NÃO entra aqui: o LDUR já o
/// cobre com 1 instrução e igual custo (qualquer alinhamento). Sem índice
/// e sem base `None` (endereço absoluto não tem registrador-base p/ o
/// imediato). Usado pelo `load_op` (fix perf3 LDR) e pelo diagnóstico
/// (`count_mem`, baldes `LDR4`/`LDR2`/`LDR1`).
fn mem_ldr_form(m: &MemOperand) -> Option<(u8, i32)> {
    if m.index.is_some() {
        return None;
    }
    let base = m.base?;
    let d = m.disp;
    if d <= 255 || d > ldr_imm_max(m.size) {
        return None;
    }
    let align = match m.size {
        1 => 1,
        2 => 2,
        _ => 4,
    };
    if d % align != 0 {
        return None;
    }
    Some((base, d))
}

/// `Some(segbase)` se `m` é `[disp]` absoluto com `0 <= disp <= 0xFF_FFFF`
/// — coberto por 1–2 `ADD` imediatos a partir da base do segmento
/// (fix perf3 LABS). O `segbase` segue a mesma regra do `emit_ea`
/// (FS = X2, resto = X1; GS não é suportado, como lá). `disp` negativo
/// (endereço ≥ 0x80000000) e `disp` > 0xFFFFFF ficam no EA completo
/// (com o fold do `emit_ea_raw`).
fn mem_abs_add_seg(m: &MemOperand) -> Option<u32> {
    if m.base.is_some() || m.index.is_some() {
        return None;
    }
    if !(0..=0xFF_FFFF).contains(&m.disp) {
        return None;
    }
    Some(if m.seg == 0x64 { X2 } else { X1 })
}

/// Emite `X_EA = segbase + disp` (`0 <= disp <= 0xFFFFFF`) com 1–2
/// `ADD` imediatos: `disp <= 0xFFF` = 1 insn; senão `hi`
/// (`disp & 0xFFF000`, LSL #12) + `lo` (`disp & 0xFFF`) = 2 insns.
/// Semântica idêntica ao EA completo: a soma é exata (`disp` ≥ 0, sem
/// extensão nem carry p/ fora dos 64 bits do ponteiro — `segbase` é um
/// endereço host válido e `disp` < 2^24). Encodings conferidos com o
/// binutils (ver `labs_mix.rs` / REPORT.md). Usado por `load_op`,
/// `store_op` e `movzx`/`movsx` com fonte absoluta.
fn emit_ea_abs_add(asm: &mut Asm, segbase: u32, disp: i32) {
    let d = disp as u32;
    if d <= 0xFFF {
        asm.add_imm_x(X_EA, segbase, d);
    } else {
        asm.add_imm_x_lsl12(X_EA, segbase, (d >> 12) & 0xFFF);
        asm.add_imm_x(X_EA, X_EA, d & 0xFFF);
    }
}

/// Calcula o ponteiro do host para `[reg+disp]` (caminho rápido LDUR) em
/// `X_EA`: `segbase + reg`. Destrói `W3`.
impl Asm {
    /// Invalida a entrada do cache de EA do GPR `reg` do guest.
    fn ea_invalidate(&mut self, reg: u8) {
        if self.ea_base == Some(reg) {
            self.ea_base = None;
        }
        if self.ea_index == Some(reg) {
            self.ea_index = None;
        }
    }

    /// Invalida o cache de EA inteiro (helpers que escrevem slots direto:
    /// push/pop esp, string-ops, leave, x87/SSE).
    fn ea_invalidate_all(&mut self) {
        self.ea_base = None;
        self.ea_index = None;
    }
}

/// Calcula o ponteiro do host para `[reg+disp]` em `X_EA` (`segbase +
/// reg`): base do caminho rápido LDUR/LDR com offset imediato. Destrói
/// `W3` (e usa o cache de base em X15, como o `emit_ea_raw`).
fn emit_ea_base(asm: &mut Asm, m: &MemOperand, base: u8, regalloc: bool) {
    let segbase = if m.seg == 0x64 { X2 } else { X1 };
    if regalloc {
        if let Some(hr) = alloc_reg32(base as u32) {
            asm.mov_reg_w(X3, hr);
            asm.add_x_xtw(X_EA, segbase, X3);
            return;
        }
    }
    // Base cacheada em X15 (somente-leitura do slot): pula o `ldr`.
    if asm.ea_base == Some(base) {
        asm.add_x_xtw(X_EA, segbase, X15);
        return;
    }
    asm.ldr_w(X3, X0, base as u32 * 4);
    asm.mov_reg_w(X15, X3);
    asm.ea_base = Some(base);
    asm.add_x_xtw(X_EA, segbase, X3);
}

/// Índices de `Asm::mem_mix` / `Block::mem_mix` (ver `aarch64.rs`).
const MIX_L4_OK: usize = 0;
const MIX_L4_NO: usize = 1;
const MIX_L12_OK: usize = 2;
const MIX_L12_NO: usize = 3;
const MIX_S4_OK: usize = 4;
const MIX_S4_NO: usize = 5;
const MIX_S12_OK: usize = 6;
const MIX_S12_NO: usize = 7;
const MIX_LIDX: usize = 8;
const MIX_SIDX: usize = 9;
/// Baldes de diagnóstico da forma `LDR` com offset imediato (só LOADS,
/// ver `Asm::mem_mix` em `aarch64.rs`): disp positivo > 255 elegível por
/// tamanho, disp positivo > 255 não elegível, disp < -256, sem base.
const MIX_LDR4: usize = 10;
const MIX_LDR2: usize = 11;
const MIX_LDR1: usize = 12;
const MIX_LPOS_NO: usize = 13;
const MIX_LNEG: usize = 14;
const MIX_LABS: usize = 15;
/// Baldes de diagnóstico do absoluto (perf3 LABS, só LOADS salvo
/// `SABS*`): faixa de `disp` × tamanho. Faixas: NEG (`disp` < 0, i.e.
/// endereço guest ≥ 0x80000000); R1 (0..=0xFFF — 1× `ADD` imediato);
/// R2 (0x1000..=0xFFFF — `MOVZ` 1 insn); R3 (0x10000..=0xFFFFFF —
/// 2× `ADD` imediato); R4 (> 0xFFFFFF — fora do imediato). A soma
/// `ABS4_*` alimenta a pista LABS4 do `[memcnt2]` e `ABS12_*` a LABS12;
/// a soma por faixa alimenta o `[memcnt3]` (dinâmico).
const MIX_ABS4_NEG: usize = 16;
const MIX_ABS4_R1: usize = 17;
const MIX_ABS4_R2: usize = 18;
const MIX_ABS4_R3: usize = 19;
const MIX_ABS4_R4: usize = 20;
const MIX_ABS12_NEG: usize = 21;
const MIX_ABS12_R1: usize = 22;
const MIX_ABS12_R2: usize = 23;
const MIX_ABS12_R3: usize = 24;
const MIX_ABS12_R4: usize = 25;
/// Stores absolutos por tamanho (só o total — o fix é de loads; o
/// volume de stores decide se a forma simétrica vale a pena).
const MIX_SABS4: usize = 26;
const MIX_SABS12: usize = 27;
/// LNEG/LPOS_NO por cobertura do fold `ADD`/`SUB` imediato (diagnóstico
/// perf4 LNEG): `FOLD` = o candidato cobre (2 insns no máximo — disp em
/// [-0xFFFFFF, -257] ou (255, 0xFFFFFF]); `FAR` = além de ±0xFFFFFF (o
/// fold de 2 insns não alcança; fica no EA completo). Cada família ocupa
/// 4 baldes seguidos (NEG_FOLD, NEG_FAR, POS_FOLD, POS_FAR): loads
/// (`L*`, 28..=31), stores (`S*`, 32..=35 — `store_op` não tem forma
/// `LDR`, então todo disp > 255 conta) e fontes `Mem` de movzx/movsx
/// (`ZX_*`, 36..=39 — idem sem forma `LDR`/`LDUR`).
const MIX_LNEG_FOLD: usize = 28;
const MIX_LNEG_FAR: usize = 29;
const MIX_LPOS_FOLD: usize = 30;
const MIX_LPOS_FAR: usize = 31;
const MIX_SLNEG_FOLD: usize = 32;
const MIX_SLNEG_FAR: usize = 33;
const MIX_SLPOS_FOLD: usize = 34;
const MIX_SLPOS_FAR: usize = 35;
const MIX_ZX_LNEG_FOLD: usize = 36;
const MIX_ZX_LNEG_FAR: usize = 37;
const MIX_ZX_LPOS_FOLD: usize = 38;
const MIX_ZX_LPOS_FAR: usize = 39;
/// Alcance do fold `ADD`/`SUB` imediato (2 insns: imm12 + imm12 LSL #12).
const FOLD_DISP_MAX: i32 = 0xFF_FFFF;

/// Balde FOLD/FAR de um acesso `[base+disp]` sem índice (diagnóstico
/// perf4 LNEG): `None` se o disp está no alcance do LDUR ([-256, 255])
/// ou, p/ loads (`family` 0), na forma `LDR` (já rápida). `family`: 0 =
/// loads (`L*`), 1 = stores (`S*`), 2 = movzx/movsx (`ZX_*`); stores e
/// movzx/movsx não têm forma `LDR`, então todo disp > 255 conta p/ eles.
fn lneg_fold_bucket(m: &MemOperand, family: usize) -> Option<usize> {
    if m.base.is_none() || m.index.is_some() {
        return None;
    }
    if (-256..=255).contains(&m.disp) {
        return None;
    }
    if family == 0 && m.disp > 255 && mem_ldr_form(m).is_some() {
        return None;
    }
    let base = MIX_LNEG_FOLD + family * 4;
    Some(if m.disp < -256 {
        base + if m.disp >= -FOLD_DISP_MAX { 0 } else { 1 }
    } else {
        base + if m.disp <= FOLD_DISP_MAX { 2 } else { 3 }
    })
}

/// Faixa de `disp` de um acesso absoluto (ver `MIX_ABS*_R*`): 0 = NEG,
/// 1 = R1, 2 = R2, 3 = R3, 4 = R4.
fn abs_range(disp: i32) -> usize {
    if disp < 0 {
        0
    } else if disp <= 0xFFF {
        1
    } else if disp <= 0xFFFF {
        2
    } else if disp <= 0xFF_FFFF {
        3
    } else {
        4
    }
}

/// Conta UM acesso explícito à memória (`load_op`/`store_op`) no mix
/// estático do bloco. `ok` = elegível à forma LDUR/STUR (sem índice,
/// disp em [-256, 255]) — a regra atual só aceita tamanho 4, então os
/// contadores `12ok` medem exatamente o que a extensão LDUR 1/2 bytes
/// alcançaria. Para loads, classifica ainda o deslocamento positivo
/// grande nos baldes `LDR*` (ver `mem_ldr_form`).
fn count_mem(asm: &mut Asm, m: &MemOperand, is_store: bool) {
    let ok = m.index.is_none() && (-256..=255).contains(&m.disp);
    let idx = match (is_store, m.size == 4, ok) {
        (false, true, true) => MIX_L4_OK,
        (false, true, false) => MIX_L4_NO,
        (false, false, true) => MIX_L12_OK,
        (false, false, false) => MIX_L12_NO,
        (true, true, true) => MIX_S4_OK,
        (true, true, false) => MIX_S4_NO,
        (true, false, true) => MIX_S12_OK,
        (true, false, false) => MIX_S12_NO,
    };
    asm.mem_mix[idx] += 1;
    if m.index.is_some() {
        asm.mem_mix[if is_store { MIX_SIDX } else { MIX_LIDX }] += 1;
    }
    // Baldes LDR (só loads): onde mora o deslocamento que o LDUR não
    // alcança. `LDR4/2/1` = o que o fix converte; `LPOS_NO` = positivo
    // grande mas desalinhado/acima do alcance (segue pagando o EA
    // completo); `LNEG`/`LABS` = fora do alcance do imediato sem sinal.
    if !is_store {
        let ldr_idx = if m.index.is_some() {
            None
        } else if m.base.is_none() {
            Some(MIX_LABS)
        } else if m.disp < -256 {
            Some(MIX_LNEG)
        } else if m.disp > 255 {
            match mem_ldr_form(m) {
                Some(_) => Some(match m.size {
                    4 => MIX_LDR4,
                    2 => MIX_LDR2,
                    _ => MIX_LDR1,
                }),
                None => Some(MIX_LPOS_NO),
            }
        } else {
            None
        };
        if let Some(i) = ldr_idx {
            asm.mem_mix[i] += 1;
        }
    }
    // Baldes LNEG/LPOS_NO por cobertura do fold (diagnóstico perf4):
    // loads e stores de `load_op`/`store_op` com base e sem índice.
    if let Some(i) = lneg_fold_bucket(m, if is_store { 1 } else { 0 }) {
        asm.mem_mix[i] += 1;
    }
    // Baldes LABS (diagnóstico perf3): absoluto sem índice, por faixa
    // de `disp` × tamanho (loads) e por tamanho (stores). O `disp`
    // aqui é o endereço guest absoluto (base `None`).
    if m.base.is_none() && m.index.is_none() {
        if is_store {
            asm.mem_mix[if m.size == 4 { MIX_SABS4 } else { MIX_SABS12 }] += 1;
        } else {
            let r = abs_range(m.disp);
            let base_idx = if m.size == 4 {
                MIX_ABS4_NEG
            } else {
                MIX_ABS12_NEG
            };
            asm.mem_mix[base_idx + r] += 1;
            asm.labs_addrs.push(m.disp as u32);
        }
    }
}

/// Conta UMA fonte `Mem` de movzx/movsx no mix estático (diagnóstico
/// perf4 LNEG): só os baldes `ZX_*` — o resto do `[memmix]` não cobre
/// movzx/movsx (ver o braço `Movzx`/`Movsx`).
fn count_mem_zx(asm: &mut Asm, m: &MemOperand) {
    if let Some(i) = lneg_fold_bucket(m, 2) {
        asm.mem_mix[i] += 1;
    }
}

fn load_op(asm: &mut Asm, op: &Operand, dst: u32, regalloc: bool) -> u32 {
    match op {
        Operand::Reg32(i) => {
            if regalloc {
                if let Some(hr) = alloc_reg32(*i as u32) {
                    return hr;
                }
            }
            asm.ldr_w(dst, X0, *i as u32 * 4);
            dst
        }
        // `Reg8` idx 4..7 (ah/ch/dh/bh) é bits [15:8] do registrador
        // correspondente (mesmo padrão do `movzx`).
        Operand::Reg8(i) => {
            let (reg, immr, imms) = if *i < 4 { (*i, 0, 7) } else { (*i - 4, 8, 15) };
            // Com regalloc o valor vivo está no registrador host (o slot
            // está stale): extrai dele, não do array.
            if regalloc {
                if let Some(hr) = alloc_reg32(reg as u32) {
                    asm.mov_reg_w(dst, hr);
                    asm.ubfm_w(dst, dst, immr, imms);
                    return dst;
                }
            }
            asm.ldr_w(dst, X0, reg as u32 * 4);
            asm.ubfm_w(dst, dst, immr, imms);
            dst
        }
        Operand::Reg16(i) => {
            if regalloc {
                if let Some(hr) = alloc_reg32(*i as u32) {
                    asm.mov_reg_w(dst, hr);
                    asm.ubfm_w(dst, dst, 0, 15);
                    return dst;
                }
            }
            asm.ldr_w(dst, X0, *i as u32 * 4);
            asm.ubfm_w(dst, dst, 0, 15);
            dst
        }
        Operand::Imm(v, _) => {
            asm.mov_imm_w(dst, *v as u32);
            dst
        }
        Operand::Mem(m) => {
            let size = m.size;
            count_mem(asm, m, false);
            if let Some((base, disp)) = mem_ldur_form(m) {
                emit_ea_base(asm, m, base, regalloc);
                match size {
                    1 => asm.ldur_b(dst, X_EA, disp),
                    2 => asm.ldur_h(dst, X_EA, disp),
                    _ => asm.ldur_w(dst, X_EA, disp),
                }
                return dst;
            }
            // Forma `LDR` com offset imediato (fix perf3): disp positivo
            // grande que cabe no imediato sem sinal e está alinhado —
            // `X_EA = segbase + base` (1–2 insns, base cacheada em X15)
            // + `LDR [X_EA, #disp]` (1), em vez do EA completo
            // (`mov_imm` + `add` + `add` + `ldr`, 2–3 insns a mais).
            // Semântica idêntica ao caminho antigo: mesmo endereço
            // (`segbase + base + disp`), mesmo tamanho, mesma extensão
            // (zero — `ldrb`/`ldrh`/`ldr` já estendem como antes). Os
            // emissores `ldr_w`/`ldrb_w`/`ldrh_w` já codificavam a forma
            // com imediato (usada com imm 0 no EA completo); os encodings
            // foram conferidos com `aarch64-linux-gnu-as` (ver REPORT.md).
            if let Some((base, disp)) = mem_ldr_form(m) {
                emit_ea_base(asm, m, base, regalloc);
                match size {
                    1 => asm.ldrb_w(dst, X_EA, disp as u32),
                    2 => asm.ldrh_w(dst, X_EA, disp as u32),
                    _ => asm.ldr_w(dst, X_EA, disp as u32),
                }
                return dst;
            }
            // Forma `ADD` imediato (fix perf3 LABS): absoluto com disp
            // em [0, 0xFFFFFF] — `X_EA = segbase + disp` em 1–2 insns +
            // `LDR [X_EA, 0]`, em vez do EA completo (5–6 insns). Cobre
            // R1+R2+R3: no Antz 1B, 99,999% dos loads absolutos
            // executados; no Batman 0,06% (lá domina R4, que fica no EA
            // completo com o fold do `emit_ea_raw`). Semântica idêntica:
            // mesmo endereço, tamanho e extensão zero. `X_EA` é setado
            // como nos outros caminhos rápidos; `X3` não é tocado —
            // nenhum chamador de `load_op` com `Mem` lê `X3`/`X_EA`
            // depois (o `Pusha` usa `load_op` só com `Reg32`; todo
            // acesso seguinte recalcula o EA via `emit_ea`/`store_op`).
            if let Some(segbase) = mem_abs_add_seg(m) {
                emit_ea_abs_add(asm, segbase, m.disp);
                match size {
                    1 => asm.ldrb_w(dst, X_EA, 0),
                    2 => asm.ldrh_w(dst, X_EA, 0),
                    _ => asm.ldr_w(dst, X_EA, 0),
                }
                return dst;
            }
            emit_ea(asm, m, regalloc);
            match size {
                1 => asm.ldrb_w(dst, X_EA, 0),
                2 => asm.ldrh_w(dst, X_EA, 0),
                _ => asm.ldr_w(dst, X_EA, 0),
            }
            dst
        }
    }
}

/// Como `load_op`, mas o valor SEMPRE fica no registrador `dst`
/// (p/ operandos que não podem ser modificados in-place: destino de
/// `cmp`/`test`, que não escrevem o registrador do guest).
fn load_op_scratch(asm: &mut Asm, op: &Operand, dst: u32, regalloc: bool) -> u32 {
    let r = load_op(asm, op, dst, regalloc);
    if r != dst {
        asm.mov_reg_w(dst, r);
    }
    dst
}

/// Guarda `W src` em `op` (registrador ou memória).
///
/// `Reg8`/`Reg16` fazem read-modify-write no slot de 32 bits (preservam os
/// outros bytes do registrador). `src` é sempre `X_VAL` nos call sites (nunca
/// `X_VAL2`); o rascunho é `X_VAL2` e a máscara é `X10` (morto no caminho do
/// `mov` — e os braços novos só são alcançáveis pelo `mov`, pois `supported`
/// só aceita `Reg8`/`Reg16` nele).
fn store_op(asm: &mut Asm, op: &Operand, src: u32, regalloc: bool) {
    // Escrita em registrador do guest invalida o cache de EA dele.
    match op {
        Operand::Reg32(i) => asm.ea_invalidate(*i),
        Operand::Reg16(i) => asm.ea_invalidate(*i),
        Operand::Reg8(i) => asm.ea_invalidate(if *i < 4 { *i } else { *i - 4 }),
        _ => {}
    }
    match op {
        Operand::Reg32(i) => {
            if regalloc {
                if let Some(hr) = alloc_reg32(*i as u32) {
                    if src != hr {
                        asm.mov_reg_w(hr, src);
                    }
                    return;
                }
            }
            asm.str_w(src, X0, *i as u32 * 4);
        }
        Operand::Reg8(i) => {
            let (reg, shift) = if *i < 4 { (*i, 0) } else { (*i - 4, 8) };
            let mask: u32 = if shift == 0 { 0xFF } else { 0xFF00 };
            if regalloc {
                if let Some(hr) = alloc_reg32(reg as u32) {
                    // RMW no próprio registrador host (alias src==hr via cópia).
                    let s = if src == hr {
                        asm.mov_reg_w(X_VAL2, hr);
                        X_VAL2
                    } else {
                        src
                    };
                    asm.mov_imm_w(X10, mask);
                    asm.bic_reg_w(hr, hr, X10);
                    if shift != 0 {
                        asm.lsl_imm_w(s, s, shift);
                    }
                    asm.and_reg_w(s, s, X10);
                    asm.orr_reg_w(hr, hr, s);
                    return;
                }
            }
            asm.ldr_w(X_VAL2, X0, reg as u32 * 4);
            asm.mov_imm_w(X10, mask);
            asm.bic_reg_w(X_VAL2, X_VAL2, X10);
            if shift != 0 {
                asm.lsl_imm_w(src, src, shift);
            }
            asm.and_reg_w(src, src, X10);
            asm.orr_reg_w(X_VAL2, X_VAL2, src);
            asm.str_w(X_VAL2, X0, reg as u32 * 4);
        }
        Operand::Reg16(i) => {
            if regalloc {
                if let Some(hr) = alloc_reg32(*i as u32) {
                    let s = if src == hr {
                        asm.mov_reg_w(X_VAL2, hr);
                        X_VAL2
                    } else {
                        src
                    };
                    asm.mov_imm_w(X10, 0xFFFF);
                    asm.bic_reg_w(hr, hr, X10);
                    asm.and_reg_w(s, s, X10);
                    asm.orr_reg_w(hr, hr, s);
                    return;
                }
            }
            asm.ldr_w(X_VAL2, X0, *i as u32 * 4);
            asm.mov_imm_w(X10, 0xFFFF);
            asm.bic_reg_w(X_VAL2, X_VAL2, X10);
            asm.and_reg_w(src, src, X10);
            asm.orr_reg_w(X_VAL2, X_VAL2, src);
            asm.str_w(X_VAL2, X0, *i as u32 * 4);
        }
        Operand::Mem(m) => {
            let size = m.size;
            count_mem(asm, m, true);
            if let Some((base, disp)) = mem_ldur_form(m) {
                emit_ea_base(asm, m, base, regalloc);
                match size {
                    1 => asm.stur_b(src, X_EA, disp),
                    2 => asm.stur_h(src, X_EA, disp),
                    _ => asm.stur_w(src, X_EA, disp),
                }
                if !smc_skip_mem(m) {
                    // EA guest em X4 (pós-store: src já consumido; a
                    // base não muda com o store).
                    if regalloc {
                        if let Some(hr) = alloc_reg32(base as u32) {
                            asm.mov_reg_w(X4, hr);
                        } else {
                            asm.ldr_w(X4, X0, base as u32 * 4);
                        }
                    } else if asm.ea_base == Some(base) {
                        asm.mov_reg_w(X4, X15);
                    } else {
                        asm.ldr_w(X4, X0, base as u32 * 4);
                    }
                    if disp > 0 {
                        asm.add_imm_w(X4, X4, disp as u32);
                    } else if disp < 0 {
                        asm.sub_imm_w(X4, X4, (-disp) as u32);
                    }
                    emit_smc_bump(asm, X4, size as u32);
                }
                return;
            }
            // Forma `ADD` imediato (fix perf3 LABS, simétrica à de
            // `load_op`): store absoluto com disp em [0, 0xFFFFFF].
            // No Antz 1B os stores absolutos são 3,3M/1B (21,6% do
            // volume absoluto executado); no Batman são 22k/500M.
            if let Some(segbase) = mem_abs_add_seg(m) {
                emit_ea_abs_add(asm, segbase, m.disp);
                match size {
                    1 => asm.strb_w(src, X_EA, 0),
                    2 => asm.strh_w(src, X_EA, 0),
                    _ => asm.str_w(src, X_EA, 0),
                }
                if !smc_skip_mem(m) {
                    asm.mov_imm_w(X4, m.disp as u32);
                    emit_smc_bump(asm, X4, size as u32);
                }
                return;
            }
            emit_ea(asm, m, regalloc);
            match size {
                1 => asm.strb_w(src, X_EA, 0),
                2 => asm.strh_w(src, X_EA, 0),
                _ => asm.str_w(src, X_EA, 0),
            }
            if !smc_skip_mem(m) {
                emit_smc_bump(asm, X3, size as u32);
            }
        }
        // Imediato como destino não existe (`supported` rejeita); inalcançável.
        Operand::Imm(_, _) => {}
    }
}

/// Calcula o endereço efetivo (valor guest, sem a base do segmento) de `m`
/// em `X3`.
///
/// Destrói `W3`/`W4`.
fn emit_ea_raw(asm: &mut Asm, m: &MemOperand, regalloc: bool) {
    // Absoluto puro (`[disp]`, sem base nem índice): o disp JÁ é o EA
    // guest — materializa direto em X3 (fix perf3 LABS, -2 insns: sem
    // o `movz w3, #0` e sem o `add w3, w3, w4`). Semântica idêntica:
    // W3 = `disp` como `u32` (o `add_x_xtw` do `emit_ea` estende por
    // zero igual ao `0 + disp` anterior, inclusive p/ `disp` negativo
    // — endereço guest ≥ 0x80000000). W4 não é tocado aqui (o contrato
    // é "destrói W3/W4", não "escreve W4").
    if m.base.is_none() && m.index.is_none() {
        asm.mov_imm_w(X3, m.disp as u32);
        return;
    }
    match m.base {
        Some(b) => {
            let alloc_hr = if regalloc {
                alloc_reg32(b as u32)
            } else {
                None
            };
            if let Some(hr) = alloc_hr {
                asm.mov_reg_w(X3, hr);
            } else if asm.ea_base == Some(b) {
                asm.mov_reg_w(X3, X15);
            } else {
                asm.ldr_w(X3, X0, b as u32 * 4);
                asm.mov_reg_w(X15, X3);
                asm.ea_base = Some(b);
            }
        }
        None => asm.mov_imm_w(X3, 0),
    }
    if let Some(idx) = m.index {
        let alloc_hr = if regalloc {
            alloc_reg32(idx as u32)
        } else {
            None
        };
        if alloc_hr.is_none() && asm.ea_index == Some(idx) && m.scale == 1 {
            // Índice cacheado em X16 com escala 1: soma direto.
            asm.add_reg_w(X3, X3, X16);
        } else {
            if let Some(hr) = alloc_hr {
                asm.mov_reg_w(X4, hr);
            } else if asm.ea_index == Some(idx) {
                asm.mov_reg_w(X4, X16);
            } else {
                asm.ldr_w(X4, X0, idx as u32 * 4);
                asm.mov_reg_w(X16, X4);
                asm.ea_index = Some(idx);
            }
            // `m.scale` é o multiplicador real (1, 2, 4, 8) → desloca por log2.
            match m.scale {
                2 => asm.lsl_imm_w(X4, X4, 1),
                4 => asm.lsl_imm_w(X4, X4, 2),
                8 => asm.lsl_imm_w(X4, X4, 3),
                _ => {}
            }
            asm.add_reg_w(X3, X3, X4);
        }
    }
    if m.disp != 0 {
        asm.mov_imm_w(X4, m.disp as u32);
        asm.add_reg_w(X3, X3, X4);
    }
}

/// Calcula o endereço efetivo de `m` em `X_EA` (ponteiro absoluto no host,
/// já somado à base correta: `X1` para DS/SS ou `X2` para FS).
///
/// Destrói `W3`/`W4`.
fn emit_ea(asm: &mut Asm, m: &MemOperand, regalloc: bool) {
    // `[reg]` puro com a base cacheada em X15: soma o segmento direto,
    // sem passar pelo `emit_ea_raw` (que materializaria X3 à toa).
    if m.index.is_none() && m.disp == 0 {
        if let Some(b) = m.base {
            let is_alloc = regalloc && alloc_reg32(b as u32).is_some();
            if !is_alloc && asm.ea_base == Some(b) {
                let segbase = if m.seg == 0x64 { X2 } else { X1 };
                // X3 = EA guest também neste atalho (o bump SMC dos
                // funis de store lê o EA de X3 — ver `emit_smc_bump`).
                asm.mov_reg_w(X3, X15);
                asm.add_x_xtw(X_EA, segbase, X15);
                return;
            }
        }
    }
    emit_ea_raw(asm, m, regalloc);
    let segbase = if m.seg == 0x64 { X2 } else { X1 };
    asm.add_x_xtw(X_EA, segbase, X3);
}

fn is_reg32(op: &Operand) -> bool {
    matches!(op, Operand::Reg32(_))
}

/// Tamanho em bytes de um operando com tamanho fixo (`None` para imediato,
/// que já vem estendido pelo decoder e é agnóstico ao tamanho do destino).
fn op_size(op: &Operand) -> Option<u32> {
    match op {
        Operand::Reg32(_) => Some(4),
        Operand::Reg16(_) => Some(2),
        Operand::Reg8(_) => Some(1),
        Operand::Mem(m) => Some(m.size as u32),
        Operand::Imm(_, _) => None,
    }
}

/// Truque do operando no topo para ALU de 8/16 bits: `(shift, bits)` para
/// posicionar o valor no topo do registrador (8 bits → shift 24, 16 bits →
/// shift 16) e mascarar com `UBFM 0..bits`. Para 32 bits, `(0, 31)` (sem
/// truque — o chamador só usa quando `shift != 0`).
fn top_shift(op: &Operand) -> (u32, u32) {
    match op_size(op) {
        Some(1) => (24, 7),
        Some(2) => (16, 15),
        _ => (0, 31),
    }
}

/// Regalloc de GPRs: EAX/ECX/EDX/EBX vivem em X19–X22 durante o bloco
/// (callee-saved: sobrevivem aos `BL` do resolvedor e aos elos da cadeia).
/// Entrada pelo despachante carrega do array (prólogo); entrada pela cadeia
/// pula o prólogo (`Block::chain_offset`). Saídas ao despachante e
/// fault-guards descarregam (`emit_spill_alloc`, só os sujos).
/// Desligável p/ A/B (`false` = codegen antigo, byte a byte).
/// Medido no Antz (2026-12-10): ligado em tudo (sem SSE) = 14,6s e com SSE
/// = 15,0s contra desligado = 13,6s — o spill de EAX–EBX a cada fault-guard
/// e salto de cadeia custa mais do que economiza em blocos com acesso
/// frequente à memória. Por isso o uso é SELETIVO por bloco
/// (`pre_scan_regalloc`: sem SSE/x87/string, >=8 insns, <=1/3 acessos à
/// memória; `EMU_REGALLOC=0/1` força desligado/tudo p/ A/B).
const REGALLOC: bool = true;

/// Teto de instruções x86 por bloco (Fase 4, ACHADO-017: blocos
/// maiores). A janela de código que o `Machine` entrega é
/// `EMU_JIT_BLOCK_BYTES` (default 128, era 64); o teto de contagem
/// acompanha p/ blocos de instruções curtas não pararem em 64.
/// O `packed` do guarda de fault comporta count < 256 (8 bits).
pub const MAX_BLOCK_INSNS: u32 = 128;

/// Registrador host de um GPR alocado (eax=0, ecx=1, edx=2, ebx=3).
fn alloc_reg32(i: u32) -> Option<u32> {
    // `REGALLOC` é só o gate de compilação da maquinaria; o uso por bloco
    // é decidido em `pre_scan_regalloc` (parâmetro `regalloc`).
    match i {
        0 => Some(X19),
        1 => Some(X20),
        2 => Some(X21),
        3 => Some(X22),
        _ => None,
    }
}

/// Bit (na dirty-mask por índice de GPR 0..3) se o operando é um GPR alocado.
fn alloc_bit(op: &Operand) -> u32 {
    match op {
        Operand::Reg32(i) => {
            if alloc_reg32(*i as u32).is_some() {
                1 << *i
            } else {
                0
            }
        }
        Operand::Reg8(i) => {
            let r = if *i < 4 { *i } else { *i - 4 };
            if alloc_reg32(r as u32).is_some() {
                1 << r
            } else {
                0
            }
        }
        Operand::Reg16(i) => {
            if alloc_reg32(*i as u32).is_some() {
                1 << *i
            } else {
                0
            }
        }
        _ => 0,
    }
}

/// Máscara de GPRs alocados ESCRITOS por esta instrução (p/ sujar/perder a
/// sincronia com o array). Cmp/Test não escrevem; string ops são tratadas
/// no braço próprio (reload explícito).
fn insn_alloc_dst(insn: &Insn) -> u32 {
    match insn {
        Insn::Mov { dst, .. }
        | Insn::Movzx { dst, .. }
        | Insn::Movsx { dst, .. }
        | Insn::Add { dst, .. }
        | Insn::Adc { dst, .. }
        | Insn::Sbb { dst, .. }
        | Insn::Sub { dst, .. }
        | Insn::And { dst, .. }
        | Insn::Or { dst, .. }
        | Insn::Xor { dst, .. } => alloc_bit(dst),
        Insn::Inc(op) | Insn::Dec(op) | Insn::Neg(op) | Insn::Not(op) => alloc_bit(op),
        Insn::Shl { dst, .. }
        | Insn::Shr { dst, .. }
        | Insn::Sar { dst, .. }
        | Insn::Rol { dst, .. }
        | Insn::Ror { dst, .. }
        | Insn::BitTest { dst, .. }
        | Insn::BitScan { dst, .. } => alloc_bit(dst),
        Insn::Bswap(i) => {
            if alloc_reg32(*i as u32).is_some() {
                1 << *i
            } else {
                0
            }
        }
        Insn::PopRm(op) => alloc_bit(op),
        Insn::Imul { dst: Some(d), .. } => alloc_bit(d),
        Insn::Lea { dst, .. } => {
            if alloc_reg32(*dst as u32).is_some() {
                1 << *dst
            } else {
                0
            }
        }
        Insn::Pop(i) => {
            if alloc_reg32(*i as u32).is_some() {
                1 << *i
            } else {
                0
            }
        }
        Insn::Setcc { dst, .. } => alloc_bit(dst),
        Insn::Cmov { dst, .. } => alloc_bit(dst),
        Insn::Xchg { a, b } => alloc_bit(a) | alloc_bit(b),
        Insn::Cdq => 1 << 2,
        Insn::Idiv(_) => alloc_bit(&Operand::Reg32(0)) | alloc_bit(&Operand::Reg32(2)),
        Insn::Mul(_) | Insn::Div(_) | Insn::Imul { dst: None, .. } => {
            alloc_bit(&Operand::Reg32(0)) | alloc_bit(&Operand::Reg32(2))
        }
        Insn::Cwde => 1 << 0,
        Insn::Lahf => 1 << 0,
        // `cpuid` escreve eax/ecx/edx/ebx; `popa` escreve eax/ecx/edx/
        // ebx (edi/esi/ebp não são alocados). `pusha` não escreve GPR.
        Insn::Cpuid | Insn::Popa => 0b1111,
        _ => 0,
    }
}

/// Descarrega os GPRs alocados sujos (máscara) de volta aos slots 0..3.
fn emit_spill_alloc(asm: &mut Asm, dirty: u32, regalloc: bool) {
    if !regalloc || dirty == 0 {
        return;
    }
    for i in 0..4u32 {
        if dirty & (1 << i) != 0 {
            asm.str_w(alloc_reg32(i).unwrap(), X0, i * 4);
        }
    }
}

/// Recarrega os 4 GPRs alocados dos slots (após string op, que mexe nos
/// slots diretamente).
fn emit_reload_alloc(asm: &mut Asm, regalloc: bool) {
    if !regalloc {
        return;
    }
    for i in 0..4u32 {
        asm.ldr_w(alloc_reg32(i).unwrap(), X0, i * 4);
    }
}

/// Operando de memória?
fn is_mem(op: &Operand) -> bool {
    matches!(op, Operand::Mem(_))
}

/// A instrução toca (lê ou escreve) memória do guest?
///
/// `call`/`ret`/`jmp` indireto tocam a pilha ou o alvo na memória; `push`/
/// `pop`/`leave` tocam a pilha. Toda instrução que retorna `true` aqui
/// recebe o guarda de fault (valor empacotado no slot `W_FAULT_INFO`) antes
/// do acesso.
fn insn_touches_mem(insn: &Insn) -> bool {
    match insn {
        Insn::Mov { dst, src }
        | Insn::Add { dst, src }
        | Insn::Sub { dst, src }
        | Insn::And { dst, src }
        | Insn::Or { dst, src }
        | Insn::Xor { dst, src }
        | Insn::Cmp { dst, src }
        | Insn::Test { dst, src } => is_mem(dst) || is_mem(src),
        Insn::Xchg { a, b } => is_mem(a) || is_mem(b),
        Insn::Inc(op) | Insn::Dec(op) | Insn::Neg(op) | Insn::Not(op) => is_mem(op),
        Insn::Setcc { dst, .. } => is_mem(dst),
        Insn::Cmov { dst, src, .. } => is_mem(dst) || is_mem(src),
        Insn::Movs(..) | Insn::Stos(..) | Insn::Lods(..) => true,
        Insn::Shl { dst, .. }
        | Insn::Shr { dst, .. }
        | Insn::Sar { dst, .. }
        | Insn::Rol { dst, .. }
        | Insn::Ror { dst, .. } => is_mem(dst),
        Insn::BitScan { src, .. } => is_mem(src),
        Insn::PopRm(_) => true,
        Insn::Imul { src, .. } => is_mem(src),
        Insn::Movzx { src, .. } | Insn::Movsx { src, .. } => is_mem(src),
        Insn::Push(_) => true,
        Insn::Pop(_) | Insn::Leave => true,
        // Pilha: `pushf`/`popf`/`pusha`/`popa` (o `pusha`/`popa` usa o
        // padrão "esp só no fim", então o fault é reexecutável).
        Insn::Pushf(_) | Insn::Popf(_) | Insn::Pusha | Insn::Popa => true,
        Insn::CallRel(_) | Insn::CallRm(_) | Insn::JmpRm(_) | Insn::Ret | Insn::RetImm(_) => true,
        // x87 com operando de memória (load, store, binário, compare,
        // `fnstsw`/`fnstcw`/`fldcw`).
        Insn::X87(x) => matches!(
            x,
            X87::Load { .. }
                | X87::Store { .. }
                | X87::StorePop { .. }
                | X87::BinaryMem { .. }
                | X87::CompareMem { .. }
                | X87::StoreStatusMem(_)
                | X87::StoreControlMem(_)
                | X87::LoadControlMem(_)
        ),
        Insn::Sse(s) => sse_touches_mem(s),
        _ => false,
    }
}

/// A instrução escreve na memória do guest?
fn insn_writes_mem(insn: &Insn) -> bool {
    let dst_mem = |o: &Operand| is_mem(o);
    match insn {
        Insn::Mov { dst, .. }
        | Insn::Add { dst, .. }
        | Insn::Sub { dst, .. }
        | Insn::And { dst, .. }
        | Insn::Or { dst, .. }
        | Insn::Xor { dst, .. }
        | Insn::Inc(dst)
        | Insn::Dec(dst)
        | Insn::Neg(dst)
        | Insn::Not(dst)
        | Insn::Setcc { dst, .. }
        | Insn::Cmov { dst, .. }
        | Insn::Shl { dst, .. }
        | Insn::Shr { dst, .. }
        | Insn::Sar { dst, .. }
        | Insn::Rol { dst, .. }
        | Insn::Ror { dst, .. }
        | Insn::BitTest { dst, .. } => dst_mem(dst),
        Insn::Push(_) => true,
        Insn::Xchg { a, b } => dst_mem(a) || dst_mem(b),
        // `call` empilha o endereço de retorno.
        Insn::CallRel(_) | Insn::CallRm(_) => true,
        // Stores x87 (`fst`/`fstp`/`fnstsw`/`fnstcw`).
        Insn::X87(x) => matches!(
            x,
            X87::Store { .. }
                | X87::StorePop { .. }
                | X87::StoreStatusMem(_)
                | X87::StoreControlMem(_)
        ),
        Insn::Sse(s) => sse_writes_mem(s),
        _ => false,
    }
}

/// Valor imediato, se houver.
fn imm(op: &Operand) -> Option<u32> {
    match op {
        Operand::Imm(v, _) => Some(*v as u32),
        _ => None,
    }
}
