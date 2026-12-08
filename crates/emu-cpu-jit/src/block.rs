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
const W_COUNT: u32 = 14;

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

/// Registrador temporário que guarda o endereço efetivo calculado.
const X_EA: u32 = X5;
/// Registrador temporário do valor do operando.
const X_VAL: u32 = X6;
/// Segundo temporário do valor (ex.: operando `b`).
const X_VAL2: u32 = X7;

/// Traduz um bloco x86 a partir de `start_eip`.
pub fn translate(code: &[u8], start_eip: u32, regs: &Registers) -> Result<Block, BlockError> {
    let mut asm = Asm::new();
    let mut pos = 0usize;
    let mut count = 0u32;
    let mut sets_flags = false;
    let mut writes_mem = false;
    let mut touches_mem = false;
    // Tipo da última operação do bloco que deixou `NZCV` consistente com as
    // flags x86 (necessário para decidir um `jcc` nativamente).
    let mut last_flag: Option<FlagOp> = None;
    // Kind da última instrução que mexeu em flags no bloco (para o guarda do
    // `imul`: ele preserva SF/ZF/AF/PF, então só pode seguir outro `imul` —
    // ver o guarda antes de `emit_insn`).
    let mut last_flag_kind: Option<u32> = None;
    // EIP final forçado (por um `jmp` incondicional).
    let mut final_eip: Option<u32> = None;
    // `true` se o EIP final já está no slot 8 (alvo dinâmico: `call [mem]`,
    // `jmp [mem]`, `ret`): o epílogo NÃO deve sobrescrevê-lo com o EIP de
    // fall-through. `call rel32`/`jmp rel32` têm alvo estático e usam
    // `final_eip`.
    let mut dynamic_eip = false;
    // `(posição do desvio, EIP-alvo, nº de instruções executadas até o salto)`
    // de cada `jcc` tomado.
    let mut jcc_stubs: Vec<(usize, u32, u32)> = Vec::new();

    while pos < code.len() && count < 64 {
        let (insn, n) = match decode(&code[pos..], regs) {
            Ok(v) => v,
            Err(_) => break,
        };
        let insn_eip = start_eip.wrapping_add(pos as u32);
        let next_eip = insn_eip.wrapping_add(n as u32);
        // Desvios. O bloco **não** desvia nativamente para o alvo: no caminho
        // tomado ele grava o EIP-alvo e retorna; no caminho reto continua
        // traduzindo. Isso estende blocos longos no caso comum (predicado falso
        // ou `jmp` de cauda) sem precisar de controle de fluxo intra-bloco.
        match &insn {
            Insn::JmpRel(rel) => {
                // `jmp` incondicional: termina o bloco no alvo.
                let target = (next_eip as i32).wrapping_add(*rel) as u32;
                // Salto para o próprio início do bloco não faz progresso: o
                // verificador diferencial compararia o estado pós-bloco com o
                // estado *inicial* (o interpretador não executa nada), então
                // deixamos o `jmp` para o interpretador.
                if target == start_eip {
                    break;
                }
                final_eip = Some(target);
                pos += n as usize;
                count += 1;
                break;
            }
            Insn::Jcc { cond, rel } => {
                // Só decidimos nativamente se as flags testadas estão vivas em
                // `NZCV` (operações do próprio bloco). Senão, o bloco termina
                // antes do `jcc` e o interpretador resolve — sem regressão.
                match last_flag.and_then(|op| arm_cond(*cond, op)) {
                    Some(c) => {
                        let target = (next_eip as i32).wrapping_add(*rel) as u32;
                        // Ver comentário do `jmp`: alvo == início = sem progresso.
                        if target == start_eip {
                            break;
                        }
                        let at = asm.len();
                        asm.b_cond(c, 0); // alvo preenchido no epílogo
                        pos += n as usize;
                        count += 1;
                        // Instruções executadas se este `jcc` for tomado: todas
                        // até ele, inclusive.
                        jcc_stubs.push((at, target, count));
                        // `jcc` não altera flags: segue pelo caminho reto.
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
                emit_fault_guard(&mut asm, pos as u32, count);
                asm.mov_imm_w(X_VAL, next_eip);
                emit_push_xval(&mut asm);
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
                emit_fault_guard(&mut asm, pos as u32, count);
                load_op(&mut asm, op, X_VAL2);
                asm.mov_imm_w(X_VAL, next_eip);
                emit_push_xval(&mut asm);
                // Idem ao `call rel32`: o `push` escreve memória.
                writes_mem = true;
                touches_mem = true;
                asm.str_w(X_VAL2, X0, 8 * 4); // eip = alvo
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
                emit_fault_guard(&mut asm, pos as u32, count);
                load_op(&mut asm, op, X_VAL);
                // O alvo indireto é lido (da memória ou do registrador);
                // este braço também sai do laço antes da atualização.
                touches_mem = true;
                asm.str_w(X_VAL, X0, 8 * 4); // eip = alvo
                dynamic_eip = true;
                pos += n as usize;
                count += 1;
                break;
            }
            // `ret`: desempilha o endereço de retorno para o EIP. O `pop`
            // pode faltar (pilha inválida) — o guarda cobre o acesso.
            Insn::Ret => {
                emit_fault_guard(&mut asm, pos as u32, count);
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
                emit_fault_guard(&mut asm, pos as u32, count);
                emit_pop_xval(&mut asm, *extra as u32);
                touches_mem = true;
                asm.str_w(X_VAL, X0, 8 * 4); // eip = [esp]
                dynamic_eip = true;
                pos += n as usize;
                count += 1;
                break;
            }
            _ => {}
        }
        if !supported(&insn) {
            break;
        }
        // `inc`/`dec` preservam o CF: se já houve flags no bloco, termina aqui
        // para o CF de entrada do próximo bloco ser o correto.
        if count > 0 && sets_flags && matches!(insn, Insn::Inc(_) | Insn::Dec(_)) {
            break;
        }
        // `imul` preserva SF/ZF/AF/PF (só muda CF/OF): se já houve outra
        // instrução que mexe em flags no bloco, termina aqui — senão o
        // `flags_to_x86` (kind IMUL) reconstruiria SF/ZF/AF/PF a partir das
        // flags de entrada do bloco, não das da instrução anterior.
        // Divergência real em 0x4decf3 (VERIFY): `add $0xc,%esp` (AF=1, PF=0)
        // seguido de `imul $0x18,%ecx,%ecx` — o JIT devolveu PF=1/AF=0.
        // `imul` após `imul` é seguro (o primeiro não muda SF/ZF/AF/PF).
        if count > 0
            && sets_flags
            && matches!(insn, Insn::Imul { .. })
            && last_flag_kind != Some(KIND_IMUL)
        {
            break;
        }
        emit_insn(&mut asm, &insn, pos as u32, count);
        if sets_flags_insn(&insn) {
            sets_flags = true;
            last_flag_kind = Some(flag_kind(&insn));
        }
        // Atualiza o rastreio de flags vivas em `NZCV`. `mov`/`push`/`pop`/`lea`
        // não mexem em flags (nem no x86 nem no ARM), então preservam o estado.
        match &insn {
            Insn::Add { .. } => last_flag = Some(FlagOp::Add),
            Insn::Sub { .. } | Insn::Cmp { .. } => last_flag = Some(FlagOp::Sub),
            Insn::And { .. } | Insn::Test { .. } => last_flag = Some(FlagOp::Logic),
            // `or`/`xor` zeram o rastreio por conservadorismo: o `xor` usa
            // `EOR` (sem `S`), então NZCV fica obsoleto; o `or` é agrupado
            // com ele. `inc`/`dec` têm semântica de CF diferente: as flags
            // ficam inconsistentes para um `jcc`.
            Insn::Or { .. } | Insn::Xor { .. } | Insn::Inc(_) | Insn::Dec(_) => last_flag = None,
            // `shl $1` usa `ADDS x,x`: as flags são exatamente as de uma soma,
            // então o NZCV fica vivo com o mapeamento Add. Os outros shifts
            // usam LSL/LSR/ASR (sem `S`) e zeram o rastreio — exceto com
            // contagem 0, que não toca nas flags e preserva o estado.
            Insn::Shl { count, .. } => {
                let n = match count {
                    ShiftCount::One => 1,
                    ShiftCount::Imm(v) => (*v as u32) & 31,
                    ShiftCount::Cl => 0,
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
                    ShiftCount::Cl => 0,
                };
                if n != 0 {
                    last_flag = None;
                }
            }
            // `imul` usa `MUL` (sem `S`): NZCV fica obsoleto.
            Insn::Imul { .. } => last_flag = None,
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
    // Epílogo: EIP final (exceto quando ele já está no slot 8 por um alvo
    // dinâmico — `call [mem]`/`jmp [mem]`/`ret` — ver `dynamic_eip`).
    if !dynamic_eip {
        asm.mov_imm_w(X10, end_eip);
        asm.str_w(X10, X0, 8 * 4);
    }
    // Caminho reto: todas as instruções do bloco executaram.
    asm.mov_imm_w(X10, count);
    asm.str_w(X10, X0, W_COUNT * 4);
    asm.ret();

    // Stubs dos `jcc` tomados: gravam o EIP-alvo e retornam. Os desvios
    // condicionais emitidos no corpo são preenchidos para pular para cá.
    for (branch_pos, target, executed) in jcc_stubs {
        let stub = asm.len();
        // Só as instruções até este `jcc` executaram.
        asm.mov_imm_w(X10, executed);
        asm.str_w(X10, X0, W_COUNT * 4);
        asm.mov_imm_w(X10, target);
        asm.str_w(X10, X0, 8 * 4);
        asm.ret();
        asm.patch_bcond(branch_pos, stub);
    }

    Ok(Block {
        code: asm.code,
        x86_len: pos as u32,
        insn_count: count,
        writes_mem,
        touches_mem,
        sets_flags,
    })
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
    })
}

/// Esta instrução é traduzível?
///
/// Aceitamos registrador/imediato de 32 bits e operandos de **memória de 32
/// bits** (o `mov_r_m`/`mov_m_r` domina o jogo). O acesso direto à memória é
/// protegido pelo slot `W_FAULT_INFO` + handler de SIGSEGV: se o endereço não
/// estiver mapeado, o host retoma no interpretador na instrução exata
/// (precise resume). Operações de 8/16 bits continuam no interpretador
/// (evita flags e semânticas erradas). `jmp`/`jcc`/`call`/`ret` são tratados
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
fn supported(insn: &Insn) -> bool {
    let reg_or_imm = |o: &Operand| is_reg32(o) || imm(o).is_some();
    // Memória só com tamanho 4.
    let mem32 = |o: &Operand| match o {
        Operand::Mem(m) => m.size == 4,
        _ => false,
    };
    // ALU com no máximo um operando de memória (32 bits): o outro é
    // registrador ou imediato.
    let alu_ok = |dst: &Operand, src: &Operand| {
        (is_reg32(dst) && (reg_or_imm(src) || mem32(src)))
            || (mem32(dst) && reg_or_imm(src))
    };
    match insn {
        Insn::Nop => true,
        // `mov` com memória é o padrão dominante (≈11M no jogo) e **não mexe em
        // flags**, então é seguro traduzir nativamente. As operações que mexem
        // em flags com operandos de memória continuam no interpretador até o
        // cálculo de flags do host cobrir todos os casos com exatidão.
        Insn::Mov { dst, src } => {
            (reg_or_imm(dst) || mem32(dst))
                && (reg_or_imm(src) || mem32(src))
                && !(mem32(dst) && mem32(src))
        }
        Insn::Lea { mem, .. } => mem.seg == 0 || mem.seg == 0x64,
        // `push`/`pop`/`leave`: só mexem em `esp`/`ebp` e na pilha; não alteram
        // flags. São recuperáveis por SIGSEGV se a pilha estiver fora do espaço.
        Insn::Push(op) => reg_or_imm(op) || mem32(op),
        Insn::Pop(_) => true,
        Insn::Leave => true,
        Insn::Add { dst, src }
        | Insn::Sub { dst, src }
        | Insn::And { dst, src }
        | Insn::Or { dst, src }
        | Insn::Xor { dst, src }
        | Insn::Cmp { dst, src }
        | Insn::Test { dst, src } => alu_ok(dst, src),
        Insn::Inc(op) | Insn::Dec(op) => reg_or_imm(op) || mem32(op),
        Insn::Shl { dst, count } | Insn::Shr { dst, count } | Insn::Sar { dst, count } => {
            (is_reg32(dst) || mem32(dst))
                && matches!(count, ShiftCount::One | ShiftCount::Imm(_))
        }
        Insn::Imul { dst, src, imm } => match (dst, imm) {
            (Some(d), _) => is_reg32(d) && (reg_or_imm(src) || mem32(src)),
            _ => false,
        },
        Insn::Movzx { dst, src } | Insn::Movsx { dst, src } => {
            is_reg32(dst)
                && (matches!(src, Operand::Reg8(_) | Operand::Reg16(_))
                    || matches!(src, Operand::Mem(m) if m.size == 1 || m.size == 2))
        }
        _ => false,
    }
}

/// A instrução escreve flags?
fn sets_flags_insn(insn: &Insn) -> bool {
    matches!(
        insn,
        Insn::Add { .. }
            | Insn::Sub { .. }
            | Insn::And { .. }
            | Insn::Or { .. }
            | Insn::Xor { .. }
            | Insn::Cmp { .. }
            | Insn::Test { .. }
            | Insn::Inc(_)
            | Insn::Dec(_)
            | Insn::Shl { .. }
            | Insn::Shr { .. }
            | Insn::Sar { .. }
            | Insn::Imul { .. }
    )
}

/// Kind de flags (`W_KIND`) que uma instrução grava — usado pelo guarda do
/// `imul` (só pode seguir outro `imul`) e pelo `flags_to_x86`.
fn flag_kind(insn: &Insn) -> u32 {
    match insn {
        Insn::Add { .. } => KIND_ADD,
        Insn::Sub { .. } | Insn::Cmp { .. } => KIND_SUB,
        Insn::And { .. } | Insn::Or { .. } | Insn::Xor { .. } | Insn::Test { .. } => {
            KIND_LOGIC
        }
        Insn::Inc(_) => KIND_INC,
        Insn::Dec(_) => KIND_DEC,
        Insn::Shl { .. } => KIND_SHIFT_SHL,
        Insn::Shr { .. } => KIND_SHIFT_SHR,
        Insn::Sar { .. } => KIND_SHIFT_SAR,
        Insn::Imul { .. } => KIND_IMUL,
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
fn emit_fault_guard(asm: &mut Asm, delta: u32, count_before: u32) {
    debug_assert!(
        delta < 1024,
        "delta do guarda de fault fora do alcance: {delta}"
    );
    debug_assert!(
        count_before < 64,
        "count do guarda de fault fora do alcance: {count_before}"
    );
    let packed = (delta << 6) | count_before;
    asm.mov_imm_w(X10, packed);
    asm.str_w(X10, X0, W_FAULT_INFO * 4);
}

/// Empilha o valor em `X_VAL` (`push`/`call`): `[esp-4] = X_VAL; esp -= 4`.
///
/// A ordem é proposital: o `esp` do array só é atualizado DEPOIS do store.
/// Se o store faltar, o estado sincronizado é o pré-`push` e o interpretador
/// reexecuta a instrução (faltando dentro dela, com `esp` já decrementado),
/// exatamente como sem JIT.
fn emit_push_xval(asm: &mut Asm) {
    asm.ldr_w(X3, X0, 4 * 4); // esp
    asm.sub_imm_x_sp(X3, X3, 4);
    // ponteiro do host = base do guest + esp
    asm.add_x_xtw(X_EA, X1, X3);
    asm.str_w(X_VAL, X_EA, 0);
    asm.str_w(X3, X0, 4 * 4); // salva esp (só depois do store)
}

/// Desempilha para `X_VAL` (`pop`/`ret`): `X_VAL = [esp]; esp += 4 + extra`.
///
/// A leitura vem antes do avanço do `esp`: se ela faltar, o `esp`
/// sincronizado é o pré-`pop` e o interpretador reexecuta a instrução
/// (faltando na leitura, com `esp` inalterado), exatamente como sem JIT.
/// `extra` é o imediato do `ret imm16` (0 para `pop`/`ret`).
fn emit_pop_xval(asm: &mut Asm, extra: u32) {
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
        | Insn::Shl { dst, .. }
        | Insn::Shr { dst, .. }
        | Insn::Sar { dst, .. } => match dst {
            Operand::Mem(m) => Some(m),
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

fn emit_insn(asm: &mut Asm, insn: &Insn, delta: u32, count_before: u32) {
    // Guarda de fault: antes de qualquer acesso à memória do guest, grava
    // o offset desta instrução e quantas instruções já foram completadas.
    // Se o acesso faltar, `run_block` retoma exatamente aqui, com o estado
    // parcial já sincronizado (precise resume). Ver o design em
    // `out/validate-render/jit-speed-findings.md` §2.
    if insn_touches_mem(insn) {
        emit_fault_guard(asm, delta, count_before);
    }
    match insn {
        Insn::Nop => {}
        Insn::Mov { dst, src } => {
            load_op(asm, src, X_VAL);
            store_op(asm, dst, X_VAL);
        }
        Insn::Add { dst, src } | Insn::Sub { dst, src } => {
            load_op(asm, dst, X_VAL);
            load_op(asm, src, X_VAL2);
            asm.str_w(X_VAL, X0, W_OPA * 4);
            asm.str_w(X_VAL2, X0, W_OPB * 4);
            if matches!(insn, Insn::Add { .. }) {
                asm.adds_reg_w(X_VAL, X_VAL, X_VAL2);
            } else {
                asm.subs_reg_w(X_VAL, X_VAL, X_VAL2);
            }
            // Metadados de flags ANTES do store: se o destino for memória e
            // o store faltar, o interpretador já teria as flags novas (ele
            // calcula as flags antes de escrever o destino).
            asm.str_w(X_VAL, X0, W_RES * 4);
            let kind = if matches!(insn, Insn::Add { .. }) {
                KIND_ADD
            } else {
                KIND_SUB
            };
            asm.mov_imm_w(X10, kind);
            asm.str_w(X10, X0, W_KIND * 4);
            store_op(asm, dst, X_VAL);
        }
        Insn::And { dst, src } | Insn::Or { dst, src } | Insn::Xor { dst, src } => {
            load_op(asm, dst, X_VAL);
            load_op(asm, src, X_VAL2);
            match insn {
                Insn::And { .. } => asm.ands_reg_w(X_VAL, X_VAL, X_VAL2),
                Insn::Or { .. } => asm.orrs_reg_w(X_VAL, X_VAL, X_VAL2),
                _ => asm.eor_reg_w(X_VAL, X_VAL, X_VAL2),
            }
            asm.str_w(X_VAL, X0, W_RES * 4);
            asm.mov_imm_w(X10, KIND_LOGIC);
            asm.str_w(X10, X0, W_KIND * 4);
            store_op(asm, dst, X_VAL);
        }
        Insn::Cmp { dst, src } => {
            load_op(asm, dst, X_VAL);
            load_op(asm, src, X_VAL2);
            asm.str_w(X_VAL, X0, W_OPA * 4);
            asm.str_w(X_VAL2, X0, W_OPB * 4);
            asm.subs_reg_w(X_VAL, X_VAL, X_VAL2);
            asm.str_w(X_VAL, X0, W_RES * 4);
            asm.mov_imm_w(X10, KIND_SUB);
            asm.str_w(X10, X0, W_KIND * 4);
        }
        Insn::Test { dst, src } => {
            load_op(asm, dst, X_VAL);
            load_op(asm, src, X_VAL2);
            asm.ands_reg_w(X_VAL, X_VAL, X_VAL2);
            asm.str_w(X_VAL, X0, W_RES * 4);
            asm.mov_imm_w(X10, KIND_LOGIC);
            asm.str_w(X10, X0, W_KIND * 4);
        }
        Insn::Inc(op) | Insn::Dec(op) => {
            load_op(asm, op, X_VAL);
            let inc = matches!(insn, Insn::Inc(_));
            asm.str_w(X_VAL, X0, W_OPA * 4);
            asm.mov_imm_w(X10, 1);
            asm.str_w(X10, X0, W_OPB * 4);
            if inc {
                asm.adds_imm_w(X_VAL, X_VAL, 1);
            } else {
                asm.subs_imm_w(X_VAL, X_VAL, 1);
            }
            asm.str_w(X_VAL, X0, W_RES * 4);
            asm.mov_imm_w(X10, if inc { KIND_INC } else { KIND_DEC });
            asm.str_w(X10, X0, W_KIND * 4);
            store_op(asm, op, X_VAL);
        }
        Insn::Shl { dst, count } | Insn::Shr { dst, count } | Insn::Sar { dst, count } => {
            // Contagem efetiva (o interpretador mascara com & 31).
            let n = match count {
                ShiftCount::One => 1,
                ShiftCount::Imm(v) => (*v as u32) & 31,
                ShiftCount::Cl => unreachable!("shift por %cl não é traduzido"),
            };
            let dir = if matches!(insn, Insn::Shl { .. }) {
                0
            } else if matches!(insn, Insn::Shr { .. }) {
                1
            } else {
                2
            };
            if n == 0 {
                // Sem efeito em valor nem flags. Para destino em memória o
                // load/store ainda é necessário (o endereço pode faltar);
                // para registrador é um no-op total.
                if is_mem(dst) {
                    load_op(asm, dst, X_VAL);
                    store_op(asm, dst, X_VAL);
                }
            } else {
                load_op(asm, dst, X_VAL);
                // Valor original e contagem para o cálculo de CF/OF no host.
                asm.str_w(X_VAL, X0, W_OPA * 4);
                asm.mov_imm_w(X10, n);
                asm.str_w(X10, X0, W_OPB * 4);
                match dir {
                    0 => {
                        if n == 1 {
                            // `ADDS x,x`: as flags do shl-by-1 são exatamente
                            // as de uma soma (C=CF, V=OF, N=SF, Z=ZF), então
                            // o NZCV fica vivo para um `jcc` seguinte.
                            asm.adds_reg_w(X_VAL, X_VAL, X_VAL);
                        } else {
                            asm.lsl_imm_w(X_VAL, X_VAL, n);
                        }
                    }
                    1 => asm.lsr_imm_w(X_VAL, X_VAL, n),
                    _ => asm.asr_imm_w(X_VAL, X_VAL, n),
                }
                asm.str_w(X_VAL, X0, W_RES * 4);
                let kind = match dir {
                    0 => KIND_SHIFT_SHL,
                    1 => KIND_SHIFT_SHR,
                    _ => KIND_SHIFT_SAR,
                };
                asm.mov_imm_w(X10, kind);
                asm.str_w(X10, X0, W_KIND * 4);
                store_op(asm, dst, X_VAL);
            }
        }
        Insn::Imul { dst, src, imm } => {
            // `supported()` garante `dst = Some(reg32)`.
            let Some(d) = dst else {
                unreachable!("imul de 1 operando não é traduzido");
            };
            if let Some(iv) = imm {
                // 3 operandos: prod = src * imm.
                load_op(asm, src, X_VAL);
                asm.mov_imm_w(X_VAL2, *iv as u32);
            } else {
                // 2 operandos: prod = dst * src.
                load_op(asm, d, X_VAL);
                load_op(asm, src, X_VAL2);
            }
            asm.str_w(X_VAL, X0, W_OPA * 4);
            asm.str_w(X_VAL2, X0, W_OPB * 4);
            asm.mul_w(X_VAL, X_VAL, X_VAL2);
            asm.str_w(X_VAL, X0, W_RES * 4);
            asm.mov_imm_w(X10, KIND_IMUL);
            asm.str_w(X10, X0, W_KIND * 4);
            store_op(asm, d, X_VAL);
        }
        Insn::Lea { dst, mem } => {
            // Só calcula o endereço efetivo (sem acesso à memória) e guarda
            // no registrador de destino. Não mexe em flags.
            emit_ea_raw(asm, mem);
            if mem.seg == 0x64 {
                // fs_base = X2 - X1 (o JIT recebe o ponteiro FS em X2 e a
                // base do guest em X1).
                asm.sub_reg_x(X4, X2, X1);
                asm.add_reg_w(X3, X3, X4);
            }
            store_op(asm, &Operand::Reg32(*dst), X3);
        }
        Insn::Movzx { dst, src } | Insn::Movsx { dst, src } => {
            // Não mexe em flags. `Reg8` idx 4..7 (ah/ch/dh/bh) é bits [15:8]
            // do registrador correspondente (ver `reg8_get` no interpretador).
            let sx = matches!(insn, Insn::Movsx { .. });
            match src {
                Operand::Reg8(i) => {
                    let (reg, immr, imms) = if *i < 4 {
                        (*i, 0, 7)
                    } else {
                        (*i - 4, 8, 15)
                    };
                    asm.ldr_w(X_VAL, X0, reg as u32 * 4);
                    if sx {
                        asm.sbfm_w(X_VAL, X_VAL, immr, imms);
                    } else {
                        asm.ubfm_w(X_VAL, X_VAL, immr, imms);
                    }
                }
                Operand::Reg16(i) => {
                    asm.ldr_w(X_VAL, X0, *i as u32 * 4);
                    if sx {
                        asm.sbfm_w(X_VAL, X_VAL, 0, 15);
                    } else {
                        asm.ubfm_w(X_VAL, X_VAL, 0, 15);
                    }
                }
                Operand::Mem(m) => {
                    emit_ea(asm, m);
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
            store_op(asm, dst, X_VAL);
        }
        Insn::Push(op) => {
            load_op(asm, op, X_VAL);
            // O `esp` do array só é atualizado DEPOIS do store: se o store
            // faltar, o estado sincronizado é o pré-`push` — o interpretador
            // reexecuta a instrução e falta dentro dela (com `esp` já
            // decrementado), exatamente como sem JIT. Ver §2 do design.
            emit_push_xval(asm);
        }
        Insn::Pop(i) => {
            emit_pop_xval(asm, 0);
            store_op(asm, &Operand::Reg32(*i), X_VAL);
        }
        Insn::Leave => {
            // esp = ebp; ebp = [esp]; esp += 4
            asm.ldr_w(X3, X0, 5 * 4); // ebp
            asm.str_w(X3, X0, 4 * 4); // esp = ebp
            asm.add_x_xtw(X_EA, X1, X3);
            asm.ldr_w(X_VAL, X_EA, 0);
            asm.str_w(X_VAL, X0, 5 * 4); // ebp = [esp]
            asm.add_imm_x_sp(X3, X3, 4);
            asm.str_w(X3, X0, 4 * 4);
        }
        _ => {}
    }
}

/// Carrega `op` (registrador, imediato ou memória) para `W dst`.
/// `Some((base, disp))` se `m` é `[reg+disp]` de 32 bits com disp em
/// [-256, 255] e sem índice — o acesso pode usar LDUR/STUR direto (o
/// deslocamento vai no próprio load/store) em vez de calcular o EA
/// completo. É o padrão dominante do jogo (`[ebp-X]`, locais da pilha).
fn mem_ldur_form(m: &MemOperand) -> Option<(u8, i32)> {
    if m.size == 4 && m.index.is_none() && (-256..=255).contains(&m.disp) {
        m.base.map(|b| (b, m.disp))
    } else {
        None
    }
}

/// Calcula o ponteiro do host para `[reg+disp]` (caminho rápido LDUR) em
/// `X_EA`: `segbase + reg`. Destrói `W3`.
fn emit_ea_ldur(asm: &mut Asm, m: &MemOperand, base: u8) {
    let segbase = if m.seg == 0x64 { X2 } else { X1 };
    asm.ldr_w(X3, X0, base as u32 * 4);
    asm.add_x_xtw(X_EA, segbase, X3);
}

fn load_op(asm: &mut Asm, op: &Operand, dst: u32) {
    match op {
        Operand::Reg32(i) => asm.ldr_w(dst, X0, *i as u32 * 4),
        Operand::Imm(v, _) => asm.mov_imm_w(dst, *v as u32),
        Operand::Mem(m) => {
            let size = m.size;
            if let Some((base, disp)) = mem_ldur_form(m) {
                emit_ea_ldur(asm, m, base);
                asm.ldur_w(dst, X_EA, disp);
                return;
            }
            emit_ea(asm, m);
            match size {
                1 => asm.ldrb_w(dst, X_EA, 0),
                2 => asm.ldrh_w(dst, X_EA, 0),
                _ => asm.ldr_w(dst, X_EA, 0),
            }
        }
        _ => asm.mov_imm_w(dst, 0),
    }
}

/// Guarda `W src` em `op` (registrador ou memória).
fn store_op(asm: &mut Asm, op: &Operand, src: u32) {
    match op {
        Operand::Reg32(i) => asm.str_w(src, X0, *i as u32 * 4),
        Operand::Mem(m) => {
            let size = m.size;
            if let Some((base, disp)) = mem_ldur_form(m) {
                emit_ea_ldur(asm, m, base);
                asm.stur_w(src, X_EA, disp);
                return;
            }
            emit_ea(asm, m);
            match size {
                1 => asm.strb_w(src, X_EA, 0),
                2 => asm.strh_w(src, X_EA, 0),
                _ => asm.str_w(src, X_EA, 0),
            }
        }
        _ => {}
    }
}

/// Calcula o endereço efetivo (valor guest, sem a base do segmento) de `m`
/// em `X3`.
///
/// Destrói `W3`/`W4`.
fn emit_ea_raw(asm: &mut Asm, m: &MemOperand) {
    match m.base {
        Some(b) => asm.ldr_w(X3, X0, b as u32 * 4),
        None => asm.mov_imm_w(X3, 0),
    }
    if let Some(idx) = m.index {
        asm.ldr_w(X4, X0, idx as u32 * 4);
        // `m.scale` é o multiplicador real (1, 2, 4, 8) → desloca por log2.
        match m.scale {
            2 => asm.lsl_imm_w(X4, X4, 1),
            4 => asm.lsl_imm_w(X4, X4, 2),
            8 => asm.lsl_imm_w(X4, X4, 3),
            _ => {}
        }
        asm.add_reg_w(X3, X3, X4);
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
fn emit_ea(asm: &mut Asm, m: &MemOperand) {
    emit_ea_raw(asm, m);
    let segbase = if m.seg == 0x64 { X2 } else { X1 };
    asm.add_x_xtw(X_EA, segbase, X3);
}

fn is_reg32(op: &Operand) -> bool {
    matches!(op, Operand::Reg32(_))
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
        Insn::Inc(op) | Insn::Dec(op) => is_mem(op),
        Insn::Shl { dst, .. } | Insn::Shr { dst, .. } | Insn::Sar { dst, .. } => is_mem(dst),
        Insn::Imul { src, .. } => is_mem(src),
        Insn::Movzx { src, .. } | Insn::Movsx { src, .. } => is_mem(src),
        Insn::Push(_) => true,
        Insn::Pop(_) | Insn::Leave => true,
        Insn::CallRel(_) | Insn::CallRm(_) | Insn::JmpRm(_) | Insn::Ret | Insn::RetImm(_) => {
            true
        }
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
        | Insn::Shl { dst, .. }
        | Insn::Shr { dst, .. }
        | Insn::Sar { dst, .. } => dst_mem(dst),
        Insn::Push(_) => true,
        // `call` empilha o endereço de retorno.
        Insn::CallRel(_) | Insn::CallRm(_) => true,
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
