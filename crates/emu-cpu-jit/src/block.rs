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
use emu_cpu::decode::{decode, Insn, MemOperand, Operand};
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

/// Slot de recuperação: `eip` gravado antes de cada acesso à memória do guest.
///
/// A memória do guest é acessada **diretamente** pelo código gerado para os
/// operandos de 32 bits. Se o endereço cair fora do espaço mapeado, o host
/// levaria SIGSEGV — o tratamento de sinal (em `emu-core`) lê este slot e
/// retoma no interpretador. Ele fica separado do `eip` (slot 8) porque o
/// `eip` de bloco é sobrescrito no fim, quando o acesso já passou.
const W_FAULT_EIP: u32 = 13;

/// Slot da contagem de instruções **executadas** pelo bloco.
///
/// O `run_block` (em `jit.rs`) lê este slot como `covered` para o orçamento:
/// no epílogo ele recebe o total traduzido; num stub de `jcc` tomado, só as
/// instruções até o salto — as do caminho reto após ele não executaram, então
/// contá-las inflaria o orçamento (e o `guard` do verificador diferencial).
/// O slot 14 estava livre na área de trabalho (10..=15).
const W_COUNT: u32 = 14;

const KIND_ADD: u32 = 1;
const KIND_SUB: u32 = 2;
const KIND_LOGIC: u32 = 3;
const KIND_INC: u32 = 4;
const KIND_DEC: u32 = 5;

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
    // EIP final forçado (por um `jmp` incondicional).
    let mut final_eip: Option<u32> = None;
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
        emit_insn(&mut asm, &insn, insn_eip);
        if sets_flags_insn(&insn) {
            sets_flags = true;
        }
        // Atualiza o rastreio de flags vivas em `NZCV`. `mov`/`push`/`pop`/etc.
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
        // Leitura de memória é **idempotente**: se o bloco faultar depois, o
        // interpretador pode reexecutar tudo desde o início sem efeito colateral.
        // Já uma **escrita** não é — por isso o bloco termina nela. Isso permite
        // encadear cadeias de `mov reg,[mem]` (o padrão quente do jogo) sem
        // perder a recuperação exata de fault.
        if insn_writes_mem(&insn) || matches!(insn, Insn::Push(_) | Insn::Pop(_) | Insn::Leave) {
            break;
        }
    }

    if count == 0 {
        return Err(BlockError::Empty);
    }

    let end_eip = final_eip.unwrap_or_else(|| start_eip.wrapping_add(pos as u32));
    // O último acesso a memória (se houve) aponta para o início da *última*
    // instrução do bloco, não para o fim: se o SIGSEGV vier no meio do bloco, o
    // interpretador retoma exatamente na instrução que faltou.
    asm.mov_imm_w(X10, end_eip);
    asm.str_w(X10, X0, 8 * 4);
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
/// Aceitamos registrador/imediato de 32 bits e, agora, operandos de **memória
/// de 32 bits** (o `mov_r_m`/`mov_m_r` domina o jogo). O acesso direto à
/// memória é protegido pelo slot `W_FAULT_EIP` + handler de SIGSEGV: se o
/// endereço não estiver mapeado, o host retoma no interpretador na instrução
/// exata. Operações de 8/16 bits continuam no interpretador (evita flags e
/// semânticas erradas), assim como `push`/`pop`/`leave`. `jmp`/`jcc` são
/// tratados antes desta função (ver `translate`) e nunca chegam aqui.
fn supported(insn: &Insn) -> bool {
    let reg_or_imm = |o: &Operand| is_reg32(o) || imm(o).is_some();
    // Memória só com tamanho 4.
    let mem32 = |o: &Operand| match o {
        Operand::Mem(m) => m.size == 4,
        _ => false,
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
        | Insn::Test { dst, src } => reg_or_imm(dst) && reg_or_imm(src),
        Insn::Inc(op) | Insn::Dec(op) => reg_or_imm(op),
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
    )
}

fn emit_insn(asm: &mut Asm, insn: &Insn, insn_eip: u32) {
    // Grava o eip da instrução no slot de recuperação **antes** de qualquer
    // acesso à memória. Se o acesso faltar, o handler retoma aqui.
    let has_mem = match insn {
        Insn::Mov { dst, src }
        | Insn::Add { dst, src }
        | Insn::Sub { dst, src }
        | Insn::And { dst, src }
        | Insn::Or { dst, src }
        | Insn::Xor { dst, src }
        | Insn::Cmp { dst, src }
        | Insn::Test { dst, src } => is_mem(dst) || is_mem(src),
        Insn::Inc(op) | Insn::Dec(op) => is_mem(op),
        _ => false,
    };
    if has_mem {
        asm.mov_imm_w(X10, insn_eip);
        asm.str_w(X10, X0, W_FAULT_EIP * 4);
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
            store_op(asm, dst, X_VAL);
            asm.str_w(X_VAL, X0, W_RES * 4);
            let kind = if matches!(insn, Insn::Add { .. }) {
                KIND_ADD
            } else {
                KIND_SUB
            };
            asm.mov_imm_w(X10, kind);
            asm.str_w(X10, X0, W_KIND * 4);
        }
        Insn::And { dst, src } | Insn::Or { dst, src } | Insn::Xor { dst, src } => {
            load_op(asm, dst, X_VAL);
            load_op(asm, src, X_VAL2);
            match insn {
                Insn::And { .. } => asm.ands_reg_w(X_VAL, X_VAL, X_VAL2),
                Insn::Or { .. } => asm.orrs_reg_w(X_VAL, X_VAL, X_VAL2),
                _ => asm.eor_reg_w(X_VAL, X_VAL, X_VAL2),
            }
            store_op(asm, dst, X_VAL);
            asm.str_w(X_VAL, X0, W_RES * 4);
            asm.mov_imm_w(X10, KIND_LOGIC);
            asm.str_w(X10, X0, W_KIND * 4);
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
            store_op(asm, op, X_VAL);
            asm.str_w(X_VAL, X0, W_RES * 4);
            asm.mov_imm_w(X10, if inc { KIND_INC } else { KIND_DEC });
            asm.str_w(X10, X0, W_KIND * 4);
        }
        Insn::Push(op) => {
            load_op(asm, op, X_VAL);
            asm.ldr_w(X3, X0, 4 * 4); // esp
            asm.sub_imm_x_sp(X3, X3, 4);
            asm.str_w(X3, X0, 4 * 4); // salva esp
            // ponteiro do host = base do guest + esp
            asm.add_x_xtw(X_EA, X1, X3);
            asm.str_w(X_VAL, X_EA, 0);
        }
        Insn::Pop(i) => {
            asm.ldr_w(X3, X0, 4 * 4); // esp
            asm.add_x_xtw(X_EA, X1, X3);
            asm.ldr_w(X_VAL, X_EA, 0);
            asm.add_imm_x_sp(X3, X3, 4);
            asm.str_w(X3, X0, 4 * 4);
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
fn load_op(asm: &mut Asm, op: &Operand, dst: u32) {
    match op {
        Operand::Reg32(i) => asm.ldr_w(dst, X0, *i as u32 * 4),
        Operand::Imm(v, _) => asm.mov_imm_w(dst, *v as u32),
        Operand::Mem(m) => {
            let size = m.size;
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

/// Calcula o endereço efetivo de `m` em `X_EA` (ponteiro absoluto no host,
/// já somado à base correta: `X1` para DS/SS ou `X2` para FS).
///
/// Destrói `W3`/`W4`.
fn emit_ea(asm: &mut Asm, m: &MemOperand) {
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
        Insn::Push(_) => true,
        Insn::Pop(_) | Insn::Leave => true,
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
        | Insn::Dec(dst) => dst_mem(dst),
        Insn::Push(_) => true,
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
