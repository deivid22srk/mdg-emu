//! Um bloco básico x86 decodificado e traduzido para AArch64.
//!
//! O tradutor cobre um subconjunto das instruções que o interpretador entende.
//! O bloco **sempre** termina com `ret` para o host, gravando antes o `eip`
//! x86 da próxima instrução no array de registradores (índice 8). Assim o
//! `Machine` retoma exatamente onde o bloco nativo parou — em particular
//! quando encontra uma instrução que o JIT ainda não suporta.

use emu_api::cpu::Registers;
use emu_cpu::decode::{decode, Insn, Operand};

/// Resultado da tradução de um bloco.
pub struct Block {
    /// Código AArch64 (palavras de 32 bits).
    pub code: Vec<u32>,
    /// Número de bytes x86 cobertos pelo bloco.
    pub x86_len: u32,
    /// `true` se o bloco produz flags (NZCV em `X12` e resultado em `X11`) que o
    /// host precisa converter para o formato x86.
    pub sets_flags: bool,
}

/// Erro da tradução.
#[derive(Debug)]
pub enum BlockError {
    /// Nenhuma instrução pôde ser traduzida (use o interpretador).
    Empty,
}

/// Convenção do código gerado:
///   `x0` = ponteiro para o array de registradores (`u32`):
///   `eax[0], ecx[1], edx[2], ebx[3], esp[4], ebp[5], esi[6], edi[7], eip[8],
///   eflags[9]`.
///
/// A função nativa retorna ao host sempre que o bloco básico termina (via o
/// `ret` final que emitimos). O host lê o `eip` atualizado e continua.
pub fn translate(code: &[u8], start_eip: u32, regs: &Registers) -> Result<Block, BlockError> {
    use crate::aarch64::*;
    let mut asm = Asm::new();
    let mut pos = 0usize;
    let mut count = 0u32;
    let mut sets_flags = false;

    while pos < code.len() && count < 64 {
        // Instruções de controle de fluxo e não suportadas terminam o bloco
        // (o interpretador as executa a seguir).
        let (insn, n) = match decode(&code[pos..], regs) {
            Ok(v) => v,
            Err(_) => break,
        };
        let ok = match &insn {
            Insn::Nop => true,
            Insn::Mov { dst, src } => {
                reg_out(dst).is_some() && (imm(src).is_some() || reg_out(src).is_some())
            }
            Insn::Add { dst, src }
            | Insn::Sub { dst, src }
            | Insn::And { dst, src }
            | Insn::Or { dst, src }
            | Insn::Xor { dst, src } => {
                reg_out(dst).is_some() && (imm(src).is_some() || reg_out(src).is_some())
            }
            Insn::Inc(op) | Insn::Dec(op) => reg_out(op).is_some(),
            _ => false,
        };
        if !ok {
            break;
        }
        emit_insn(&mut asm, &insn, X0);
        if matches!(
            insn,
            Insn::Add { .. }
                | Insn::Sub { .. }
                | Insn::And { .. }
                | Insn::Or { .. }
                | Insn::Xor { .. }
                | Insn::Inc(_)
                | Insn::Dec(_)
        ) {
            sets_flags = true;
        }
        pos += n as usize;
        count += 1;
    }

    if count == 0 {
        return Err(BlockError::Empty);
    }

    // Grava o eip final no array (índice 8) e retorna ao host.
    let end_eip = start_eip.wrapping_add(pos as u32);
    asm.mov_imm_w(X10, end_eip);
    asm.str_w(X10, X0, 8 * 4);
    asm.ret();

    Ok(Block {
        code: asm.code,
        x86_len: pos as u32,
        sets_flags,
    })
}

fn emit_insn(asm: &mut crate::aarch64::Asm, insn: &Insn, rbase: u32) {
    use crate::aarch64::*;
    match insn {
        Insn::Nop => {}
        Insn::Mov { dst, src } => {
            let dr = reg_out(dst).unwrap();
            load_operand(asm, src, rbase, X11);
            asm.str_w(X11, rbase, dr * 4);
        }
        Insn::Add { dst, src } | Insn::Sub { dst, src } => {
            let dr = reg_out(dst).unwrap();
            load_operand(asm, src, rbase, X11); // X11 = b
            asm.ldr_w(X10, rbase, dr * 4); // X10 = a
            asm.str_w(X11, rbase, 12 * 4); // b
            asm.str_w(X10, rbase, 11 * 4); // a
            if matches!(insn, Insn::Add { .. }) {
                asm.adds_reg_w(X10, X10, X11);
            } else {
                asm.subs_reg_w(X10, X10, X11);
            }
            asm.str_w(X10, rbase, dr * 4); // resultado no registrador
            asm.str_w(X10, rbase, 15 * 4); // resultado p/ o host
            let kind = if matches!(insn, Insn::Add { .. }) {
                1
            } else {
                2
            };
            asm.mov_imm_w(X10, kind);
            asm.str_w(X10, rbase, 10 * 4);
        }
        Insn::And { dst, src } | Insn::Or { dst, src } | Insn::Xor { dst, src } => {
            let dr = reg_out(dst).unwrap();
            load_operand(asm, src, rbase, X11);
            asm.ldr_w(X10, rbase, dr * 4);
            match insn {
                Insn::And { .. } => asm.ands_reg_w(X10, X10, X11),
                Insn::Or { .. } => asm.orrs_reg_w(X10, X10, X11),
                _ => asm.eor_reg_w(X10, X10, X11),
            }
            asm.str_w(X10, rbase, dr * 4);
            asm.str_w(X10, rbase, 15 * 4);
            asm.mov_imm_w(X10, 3); // lógica
            asm.str_w(X10, rbase, 10 * 4);
        }
        Insn::Inc(op) | Insn::Dec(op) => {
            let dr = reg_out(op).unwrap();
            asm.ldr_w(X10, rbase, dr * 4); // a = valor antigo
            let inc = matches!(insn, Insn::Inc(_));
            asm.str_w(X10, rbase, 11 * 4); // a
            asm.mov_imm_w(X11, 1);
            asm.str_w(X11, rbase, 12 * 4); // b = 1
            if inc {
                asm.adds_imm_w(X10, X10, 1);
            } else {
                asm.subs_imm_w(X10, X10, 1);
            }
            asm.str_w(X10, rbase, dr * 4);
            asm.str_w(X10, rbase, 15 * 4);
            asm.mov_imm_w(X10, if inc { 4 } else { 5 });
            asm.str_w(X10, rbase, 10 * 4);
        }
        _ => {}
    }
}

/// Carrega um operando (registrador ou imediato) no registrador `xt`.
fn load_operand(asm: &mut crate::aarch64::Asm, op: &Operand, rbase: u32, xt: u32) {
    if let Some(v) = imm(op) {
        asm.mov_imm_w(xt, v);
    } else if let Some(r) = reg_out(op) {
        asm.ldr_w(xt, rbase, r * 4);
    }
}

/// Índice do registrador de destino (só suporta 32 bits por ora).
fn reg_out(op: &Operand) -> Option<u32> {
    match op {
        Operand::Reg32(i) => Some(*i as u32),
        _ => None,
    }
}

/// Valor imediato, se houver.
fn imm(op: &Operand) -> Option<u32> {
    match op {
        Operand::Imm(v, _) => Some(*v as u32),
        _ => None,
    }
}
