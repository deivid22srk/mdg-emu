//! Decodificador x86-32 (subconjunto do M3, expandido no M4).

use crate::flags::Cond;

/// Registradores na ordem de codificação x86.
pub mod reg {
    pub const EAX: u8 = 0;
    pub const ECX: u8 = 1;
    pub const EDX: u8 = 2;
    pub const EBX: u8 = 3;
    pub const ESP: u8 = 4;
    pub const EBP: u8 = 5;
    pub const ESI: u8 = 6;
    pub const EDI: u8 = 7;
}

/// Operando de memória.
#[derive(Debug, Clone, Copy)]
pub struct MemOperand {
    pub base: Option<u8>,
    pub index: Option<u8>,
    pub scale: u8,
    pub disp: i32,
    /// Tamanho do acesso em bytes (1, 2, 4).
    pub size: u8,
    /// Prefixo de segmento (0 = default DS/SS, 0x64 = FS, 0x65 = GS).
    pub seg: u8,
}

/// Operando genérico.
#[derive(Debug, Clone, Copy)]
pub enum Operand {
    /// Registrador de 32 bits (`idx` 0..7).
    Reg32(u8),
    /// Registrador de 8 bits (`idx` 0..7, mapear depois).
    Reg8(u8),
    /// Registrador de 16 bits.
    Reg16(u8),
    /// Memória.
    Mem(MemOperand),
    /// Imediato (já estendido para 32 bits) e tamanho.
    Imm(i32, u8),
}

/// Contagem de deslocamento (`shl`/`shr`/`sar`/...).
#[derive(Debug, Clone, Copy)]
pub enum ShiftCount {
    One,
    Imm(u8),
    Cl,
}

/// Instrução decodificada.
#[derive(Debug, Clone, Copy)]
pub enum Insn {
    Mov {
        dst: Operand,
        src: Operand,
    },
    Lea {
        dst: u8,
        mem: MemOperand,
    },
    Push(Operand),
    Pop(u8),
    /// `pop r/m` (8F /0): tira o topo da pilha para um operando de
    /// memória/registrador. É o idioma de teardown SEH do Delphi
    /// (`pop dword ptr fs:[0]`, 64 8F 05 …) — sem ele nenhum app
    /// Delphi/Inno roda. O JIT não traduz (cai para o interpretador).
    PopRm(Operand),
    Add {
        dst: Operand,
        src: Operand,
    },
    Sub {
        dst: Operand,
        src: Operand,
    },
    Adc {
        dst: Operand,
        src: Operand,
    },
    Sbb {
        dst: Operand,
        src: Operand,
    },
    And {
        dst: Operand,
        src: Operand,
    },
    Or {
        dst: Operand,
        src: Operand,
    },
    Xor {
        dst: Operand,
        src: Operand,
    },
    Cmp {
        dst: Operand,
        src: Operand,
    },
    Test {
        dst: Operand,
        src: Operand,
    },
    Inc(Operand),
    Dec(Operand),
    Neg(Operand),
    Not(Operand),
    Imul {
        dst: Option<Operand>,
        src: Operand,
        imm: Option<i32>,
    },
    Mul(Operand),
    Div(Operand),
    Idiv(Operand),
    Shl {
        dst: Operand,
        count: ShiftCount,
    },
    Shr {
        dst: Operand,
        count: ShiftCount,
    },
    Sar {
        dst: Operand,
        count: ShiftCount,
    },
    Rol {
        dst: Operand,
        count: ShiftCount,
    },
    Ror {
        dst: Operand,
        count: ShiftCount,
    },
    CallRel(i32),
    CallRm(Operand),
    JmpRel(i32),
    JmpRm(Operand),
    Jcc {
        cond: Cond,
        rel: i32,
    },
    Ret,
    RetImm(u16),
    Leave,
    Pushf(u8),
    Popf(u8),
    Sahf,
    Lahf,
    Cpuid,
    Rdtsc,
    Xchg {
        a: Operand,
        b: Operand,
    },
    Setcc {
        cond: Cond,
        dst: Operand,
    },
    Cmov {
        cond: Cond,
        dst: Operand,
        src: Operand,
    },
    Movzx {
        dst: Operand,
        src: Operand,
    },
    Movsx {
        dst: Operand,
        src: Operand,
    },
    Nop,
    /// `EMMS` (0F 77): esvazia o estado MMX (marca os 8 regs x87 como vazios).
    /// O Batman executa EMMS após MMX antes de voltar ao x87; sem ele o
    /// decoder rejeita a instrução e o jogo morre.
    Emms,
    /// `shld r/m, r, imm8|CL` (0F A4/A5): shift duplo para a esquerda.
    Shld {
        dst: Operand,
        src: Operand,
        count: ShiftCount,
    },
    /// `shrd r/m, r, imm8|CL` (0F AC/AD): shift duplo para a direita.
    Shrd {
        dst: Operand,
        src: Operand,
        count: ShiftCount,
    },
    /// `bt/bts/btr/btc r/m, r|imm8` (0F A3/AB/B3/BB + 0F BA /4–/7).
    /// `op`: 0=BT, 1=BTS, 2=BTR, 3=BTC. Só o CF é afetado.
    BitTest {
        dst: Operand,
        src: Operand,
        op: u8,
    },
    /// `bsf/bsr r, r/m` (0F BC/BD): `reverse=false` → BSF (bit menos
    /// significativo), `true` → BSR (bit mais significativo).
    BitScan {
        dst: Operand,
        src: Operand,
        reverse: bool,
    },
    /// `cmpxchg r/m, r` (0F B0/B1): compara AL/AX/EAX com o destino.
    Cmpxchg {
        dst: Operand,
        src: Operand,
    },
    /// `xadd r/m, r` (0F C0/C1).
    Xadd {
        dst: Operand,
        src: Operand,
    },
    /// `cmpxchg8b m64` (0F C7 /1): compara EDX:EAX com a memória.
    Cmpxchg8b {
        mem: MemOperand,
    },
    /// `bswap r32` (0F C8–CF): troca de endian (sempre 32 bits; o prefixo
    /// 66 é ignorado).
    Bswap(u8),
    /// Instrução `int3`/`int n`: no guest vira ponto de parada/HLE.
    Int(u8),
    Hlt,
    Ud2,
    /// Instruções de string (`movs`/`stos`/`lods`/`scas`/`cmps`).
    /// O segundo campo é o prefixo REP (0, 0xF2 ou 0xF3).
    Movs(u8, u8),
    Stos(u8, u8),
    Lods(u8, u8),
    Scas(u8, u8),
    Cmps(u8, u8),
    /// Exceção de divisão por zero.
    DivZero,
    /// Instrução x87 (`0xD8..=0xDF`).
    X87(crate::x87::X87),
    /// `xlat` (`0xD7`): `AL = [DS:(E)BX + AL]` (tabela de tradução).
    Xlat,
    /// `pushad`.
    Pusha,
    /// `popad`.
    Popa,
    /// `fwait` (síncrono aqui).
    Fwait,
    /// `cwde`.
    Cwde,
    /// `cdq`.
    Cdq,
    /// `enter imm16, imm8`.
    Enter(u16, u8),
    /// `cld`.
    Cld,
    /// `std`.
    Std,
    /// Instrução SSE/SSE2.
    Sse(crate::sse::Sse),
    /// `jecxz rel8` (E3); `addr16` = prefixo 67 (testa CX, não ECX).
    Jecxz {
        rel: i32,
        addr16: bool,
    },
    /// `loopne`/`loope`/`loop rel8` (E0/E1/E2, ACHADO-001): decrementa
    /// ECX (CX com prefixo 67) e salta se != 0; `kind`: 0 = loopne
    /// (exige ZF=0), 1 = loope (exige ZF=1), 2 = loop (só a contagem).
    /// Não toca em flags.
    Loop {
        rel: i32,
        kind: u8,
        addr16: bool,
    },
}

/// Erros do decodificador.
#[derive(Debug, Clone, Copy)]
pub enum DecodeError {
    /// Faltam bytes.
    Truncated,
    /// Opcode não reconhecido.
    Unknown,
    /// Prefixo não suportado.
    UnsupportedPrefix,
}

struct Decoder<'a> {
    b: &'a [u8],
    pos: usize,
    /// Prefixo 66: operand-size 16.
    op16: bool,
    /// Prefixo 67: address-size 16 (só LOOP/JECXZ consultam hoje —
    /// o endereçamento 16-bit geral segue fora de escopo).
    addr16: bool,
    /// Último prefixo de segmento (0x26=ES,0x2E=CS,0x36=SS,0x3E=DS,0x64=FS,0x65=GS).
    seg: u8,
    /// Prefixo REP/REPE (0xF3) ou REPNE (0xF2); 0 = nenhum.
    rep: u8,
}

impl<'a> Decoder<'a> {
    fn u8(&mut self) -> Result<u8, DecodeError> {
        let v = *self.b.get(self.pos).ok_or(DecodeError::Truncated)?;
        self.pos += 1;
        Ok(v)
    }
    fn i8(&mut self) -> Result<i8, DecodeError> {
        Ok(self.u8()? as i8)
    }
    fn u16(&mut self) -> Result<u16, DecodeError> {
        let lo = self.u8()? as u16;
        let hi = self.u8()? as u16;
        Ok(lo | (hi << 8))
    }
    fn u32(&mut self) -> Result<u32, DecodeError> {
        let lo = self.u16()? as u32;
        let hi = self.u16()? as u32;
        Ok(lo | (hi << 16))
    }
    fn i16(&mut self) -> Result<i16, DecodeError> {
        Ok(self.u16()? as i16)
    }
    fn i32(&mut self) -> Result<i32, DecodeError> {
        Ok(self.u32()? as i32)
    }
    /// Imediato sensível ao prefixo 0x66 (16 ou 32 bits).
    fn imm(&mut self) -> Result<i32, DecodeError> {
        if self.op16 {
            Ok(self.i16()? as i32)
        } else {
            self.i32()
        }
    }

    /// Operando de registrador de uso geral para um campo `reg`/`r/m` de 8/16/32
    /// bits, respeitando o prefixo `0x66` (operand-size 16). Sem isso o campo
    /// `reg` ficava sempre em 32 bits (ex.: `cmp bx, [mem]` virava `cmp ebx, mem`).
    ///
    /// `size` é o tamanho base da instrução (1 para formas de byte, 4 para as
    /// demais). Retorna `Reg16` quando o prefixo `0x66` está ativo e a forma é
    /// de 16/32 bits.
    fn reg(&self, idx: u8, size: u8) -> Operand {
        match size {
            1 => Operand::Reg8(idx),
            _ if self.op16 => Operand::Reg16(idx),
            _ => Operand::Reg32(idx),
        }
    }
}

fn gpr(regs: &emu_api::cpu::Registers, idx: u8) -> u32 {
    match idx {
        0 => regs.eax,
        1 => regs.ecx,
        2 => regs.edx,
        3 => regs.ebx,
        4 => regs.esp,
        5 => regs.ebp,
        6 => regs.esi,
        _ => regs.edi,
    }
}

/// Decodifica um operando `r/m` (o campo `reg` já foi lido pelo chamador).
fn decode_rm(
    d: &mut Decoder,
    reg32: &emu_api::cpu::Registers,
    modbits: u8,
    rm: u8,
    size: u8,
) -> Result<Operand, DecodeError> {
    // Prefixo 0x66: operand-size 16 para formas de 32 bits.
    let size = if size == 4 && d.op16 { 2 } else { size };
    if modbits == 3 {
        return Ok(match size {
            1 => Operand::Reg8(rm),
            2 => Operand::Reg16(rm),
            _ => Operand::Reg32(rm),
        });
    }
    // Memória.
    let mut base = None;
    let mut index = None;
    let mut scale = 0u8;
    let mut disp: i32 = 0;
    let mut need_disp32 = false;

    if rm == 4 {
        // SIB.
        let sib = d.u8()?;
        scale = 1u8 << (sib >> 6);
        let idx = (sib >> 3) & 7;
        let bas = sib & 7;
        if idx != 4 {
            index = Some(idx);
        }
        if bas == 5 && modbits == 0 {
            need_disp32 = true;
        } else {
            base = Some(bas);
        }
    } else if rm == 5 && modbits == 0 {
        need_disp32 = true;
    } else {
        base = Some(rm);
    }

    match modbits {
        0 => {
            if need_disp32 {
                disp = d.i32()?;
            }
        }
        1 => disp = d.i8()? as i32,
        2 => disp = d.i32()?,
        _ => {}
    }
    let _ = reg32;
    Ok(Operand::Mem(MemOperand {
        base,
        index,
        scale,
        disp,
        size,
        seg: d.seg,
    }))
}

/// Decodifica uma instrução x87 (`0xD8..=0xDF`) a partir do segundo byte.
fn decode_x87(
    op: u8,
    d: &mut Decoder,
    regs: &emu_api::cpu::Registers,
) -> Result<Insn, DecodeError> {
    use crate::x87::{BinOp, X87MemKind, X87};
    let b = d.u8()?;
    let reg = (b >> 3) & 7;
    let rm = b & 7;
    let modbits = b >> 6;

    if modbits != 3 {
        // Operando de memória: lê o ModRM completo.
        let mem = match decode_rm(d, regs, modbits, rm, 4)? {
            Operand::Mem(m) => m,
            _ => unreachable!(),
        };
        let f32m = |k: X87MemKind| k;
        let _ = f32m;
        let insn = match op {
            0xD8 => match reg {
                0 => X87::BinaryMem {
                    op: BinOp::Add,
                    mem,
                    kind: X87MemKind::F32,
                    pop: false,
                },
                1 => X87::BinaryMem {
                    op: BinOp::Mul,
                    mem,
                    kind: X87MemKind::F32,
                    pop: false,
                },
                2 => X87::CompareMem {
                    mem,
                    kind: X87MemKind::F32,
                    pop: false,
                },
                3 => X87::CompareMem {
                    mem,
                    kind: X87MemKind::F32,
                    pop: true,
                },
                4 => X87::BinaryMem {
                    op: BinOp::Sub,
                    mem,
                    kind: X87MemKind::F32,
                    pop: false,
                },
                5 => X87::BinaryMem {
                    op: BinOp::SubRev,
                    mem,
                    kind: X87MemKind::F32,
                    pop: false,
                },
                6 => X87::BinaryMem {
                    op: BinOp::Div,
                    mem,
                    kind: X87MemKind::F32,
                    pop: false,
                },
                _ => X87::BinaryMem {
                    op: BinOp::DivRev,
                    mem,
                    kind: X87MemKind::F32,
                    pop: false,
                },
            },
            0xD9 => match reg {
                0 => X87::Load {
                    mem,
                    kind: X87MemKind::F32,
                },
                2 => X87::Store {
                    mem,
                    kind: X87MemKind::F32,
                    integer: false,
                },
                3 => X87::StorePop {
                    mem,
                    kind: X87MemKind::F32,
                    integer: false,
                },
                5 => X87::LoadControlMem(mem),
                6 => X87::StoreControlMem(mem),
                7 => X87::StoreStatusMem(mem),
                _ => X87::Nop,
            },
            0xDA => match reg {
                0 => X87::BinaryMem {
                    op: BinOp::Add,
                    mem,
                    kind: X87MemKind::I32,
                    pop: false,
                },
                1 => X87::BinaryMem {
                    op: BinOp::Mul,
                    mem,
                    kind: X87MemKind::I32,
                    pop: false,
                },
                2 => X87::CompareMem {
                    mem,
                    kind: X87MemKind::I32,
                    pop: false,
                },
                3 => X87::CompareMem {
                    mem,
                    kind: X87MemKind::I32,
                    pop: true,
                },
                4 => X87::BinaryMem {
                    op: BinOp::Sub,
                    mem,
                    kind: X87MemKind::I32,
                    pop: false,
                },
                5 => X87::BinaryMem {
                    op: BinOp::SubRev,
                    mem,
                    kind: X87MemKind::I32,
                    pop: false,
                },
                6 => X87::BinaryMem {
                    op: BinOp::Div,
                    mem,
                    kind: X87MemKind::I32,
                    pop: false,
                },
                _ => X87::BinaryMem {
                    op: BinOp::DivRev,
                    mem,
                    kind: X87MemKind::I32,
                    pop: false,
                },
            },
            0xDB => match reg {
                0 => X87::Load {
                    mem,
                    kind: X87MemKind::I32,
                },
                1 => X87::StorePop {
                    mem,
                    kind: X87MemKind::I32,
                    integer: true,
                },
                // DB /2 = FIST m32int (store sem pop). Antes caía em Nop.
                2 => X87::Store {
                    mem,
                    kind: X87MemKind::I32,
                    integer: true,
                },
                3 => X87::StorePop {
                    mem,
                    kind: X87MemKind::I32,
                    integer: true,
                },
                5 => X87::Load {
                    mem,
                    kind: X87MemKind::F64,
                },
                7 => X87::StorePop {
                    mem,
                    kind: X87MemKind::I64,
                    integer: true,
                },
                _ => X87::Nop,
            },
            0xDC => match reg {
                0 => X87::BinaryMem {
                    op: BinOp::Add,
                    mem,
                    kind: X87MemKind::F64,
                    pop: false,
                },
                1 => X87::BinaryMem {
                    op: BinOp::Mul,
                    mem,
                    kind: X87MemKind::F64,
                    pop: false,
                },
                2 => X87::CompareMem {
                    mem,
                    kind: X87MemKind::F64,
                    pop: false,
                },
                3 => X87::CompareMem {
                    mem,
                    kind: X87MemKind::F64,
                    pop: true,
                },
                4 => X87::BinaryMem {
                    op: BinOp::Sub,
                    mem,
                    kind: X87MemKind::F64,
                    pop: false,
                },
                5 => X87::BinaryMem {
                    op: BinOp::SubRev,
                    mem,
                    kind: X87MemKind::F64,
                    pop: false,
                },
                6 => X87::BinaryMem {
                    op: BinOp::Div,
                    mem,
                    kind: X87MemKind::F64,
                    pop: false,
                },
                _ => X87::BinaryMem {
                    op: BinOp::DivRev,
                    mem,
                    kind: X87MemKind::F64,
                    pop: false,
                },
            },
            0xDD => match reg {
                0 => X87::Load {
                    mem,
                    kind: X87MemKind::F64,
                },
                2 => X87::Store {
                    mem,
                    kind: X87MemKind::F64,
                    integer: false,
                },
                3 => X87::StorePop {
                    mem,
                    kind: X87MemKind::F64,
                    integer: false,
                },
                7 => X87::StoreStatusMem(mem),
                _ => X87::Nop,
            },
            0xDE => match reg {
                0 => X87::BinaryMem {
                    op: BinOp::Add,
                    mem,
                    kind: X87MemKind::I16,
                    pop: false,
                },
                1 => X87::BinaryMem {
                    op: BinOp::Mul,
                    mem,
                    kind: X87MemKind::I16,
                    pop: false,
                },
                2 => X87::CompareMem {
                    mem,
                    kind: X87MemKind::I16,
                    pop: false,
                },
                3 => X87::CompareMem {
                    mem,
                    kind: X87MemKind::I16,
                    pop: true,
                },
                4 => X87::BinaryMem {
                    op: BinOp::Sub,
                    mem,
                    kind: X87MemKind::I16,
                    pop: false,
                },
                5 => X87::BinaryMem {
                    op: BinOp::SubRev,
                    mem,
                    kind: X87MemKind::I16,
                    pop: false,
                },
                6 => X87::BinaryMem {
                    op: BinOp::Div,
                    mem,
                    kind: X87MemKind::I16,
                    pop: false,
                },
                _ => X87::BinaryMem {
                    op: BinOp::DivRev,
                    mem,
                    kind: X87MemKind::I16,
                    pop: false,
                },
            },
            0xDF => match reg {
                0 => X87::Load {
                    mem,
                    kind: X87MemKind::I16,
                },
                1 => X87::StorePop {
                    mem,
                    kind: X87MemKind::I16,
                    integer: true,
                },
                // DF /2 = FIST m16int (store sem pop). Antes caía em Nop.
                2 => X87::Store {
                    mem,
                    kind: X87MemKind::I16,
                    integer: true,
                },
                3 => X87::StorePop {
                    mem,
                    kind: X87MemKind::I16,
                    integer: true,
                },
                // DF /5 = FILD m64int (não FLD m64real!). Antes era F64:
                // o inteiro de 64 bits era lido como float (denormal ~0),
                // o que zerava o delta de tempo do Antz ([0xb6c534]) e
                // travava o jogo no loop de fade do título para sempre.
                5 => X87::Load {
                    mem,
                    kind: X87MemKind::I64,
                },
                6 => X87::StorePop {
                    mem,
                    kind: X87MemKind::I64,
                    integer: true,
                },
                7 => X87::StorePop {
                    mem,
                    kind: X87MemKind::I64,
                    integer: true,
                },
                _ => X87::Nop,
            },
            _ => X87::Nop,
        };
        return Ok(Insn::X87(insn));
    }

    // Formas com registrador (mod == 3).
    let insn = match op {
        0xD8 => match reg {
            0 => X87::BinarySt {
                op: BinOp::Add,
                i: rm,
                pop: false,
            },
            1 => X87::BinarySt {
                op: BinOp::Mul,
                i: rm,
                pop: false,
            },
            2 => X87::CompareSt { i: rm, pops: 0 },
            3 => X87::CompareSt { i: rm, pops: 1 },
            4 => X87::BinarySt {
                op: BinOp::Sub,
                i: rm,
                pop: false,
            },
            5 => X87::BinarySt {
                op: BinOp::SubRev,
                i: rm,
                pop: false,
            },
            6 => X87::BinarySt {
                op: BinOp::Div,
                i: rm,
                pop: false,
            },
            _ => X87::BinarySt {
                op: BinOp::DivRev,
                i: rm,
                pop: false,
            },
        },
        0xD9 => match reg {
            0 => X87::LoadSt(rm),
            1 => X87::Exchange(rm),
            4 => match rm {
                0 => X87::Neg,
                1 => X87::Abs,
                4 => X87::Test,
                5 => X87::Examine,
                _ => X87::Nop,
            },
            5 => match rm {
                // D9 E8-EE: `fld1`, `fldl2t`, `fldl2e`, `fldpi`, `fldlg2`,
                // `fldln2`, `fldz` — empilham a constante. O código anterior
                // mapeava EC/ED para `Sqrt` e o resto para `Nop`, então o
                // jogo (434 ocorrências) não empilhava nada e a pilha x87
                // ficava dessincronizada.
                0 => X87::LoadConst(1),
                1 => X87::LoadConst(2),
                2 => X87::LoadConst(3),
                3 => X87::LoadConst(4),
                4 => X87::LoadConst(5),
                5 => X87::LoadConst(6),
                6 => X87::LoadConst(0),
                _ => X87::Nop,
            },
            6 => match rm {
                // D9 F0 (`f2xm1`), F1 (`fyl2x`), F2 (`fptan`), F3 (`fpatan`),
                // F5 (`fprem1`). F4 (`fxtract`) não é usado pelo jogo.
                0 => X87::F2xm1,
                1 => X87::Yl2x,
                2 => X87::Tan,
                3 => X87::Atan2,
                5 => X87::Prem1,
                6 => X87::DecStp,
                7 => X87::IncStp,
                _ => X87::Nop,
            },
            7 => match rm {
                // D9 F8 (`fprem`), FA (`fsqrt`), FB (`fsincos`),
                // FC (`frndint`), FD (`fscale`), FE (`fsin`), FF (`fcos`).
                0 => X87::Prem,
                2 => X87::Sqrt,
                3 => X87::SinCos,
                4 => X87::Round,
                5 => X87::Scale,
                6 => X87::Sin,
                7 => X87::Cos,
                _ => X87::Nop,
            },
            _ => X87::Nop,
        },
        0xDA => match reg {
            // DA E8-EF (reg 5) = `fucompp`: compara st(0) com st(1) e dá
            // dois pops. O código anterior mapeava reg 0-6 para `LoadConst`
            // (tabela do D9), então `fucompp` empilhava `fldlg2` em vez de
            // comparar — o status word ficava obsoleto e o idioma
            // `fucompp; fnstsw; test $0x44,%ah; jnp` do laço temporal do
            // Madagascar (`0x424c40`) nunca saía (350 ocorrências).
            // Reg 0-3 são `fcmovcc` (não usados pelo jogo); 4, 6, 7 reservados.
            5 => X87::ComparePop2,
            _ => X87::Nop,
        },
        0xDB => match reg {
            0..=3 => X87::CompareInt {
                i: rm,
                pop: false,
                unord: false,
            },
            4 => match rm {
                2 => X87::StoreStatusAx,
                3 => X87::Nop,
                _ => X87::Nop,
            },
            5 => X87::CompareInt {
                i: rm,
                pop: false,
                unord: true,
            },
            // DB /6 (F0+i) = `fcomi` real (objdump: `DB F1` = `fcomi
            // st,st(1)`). Antes caía no `_ => Nop` — o `fcomi` real nunca
            // chegava nem ao interpretador nem ao JIT (e o histograma da
            // rodada 10 não podia tê-lo visto mesmo que existisse). O
            // interpretador (`CompareInt`, sem `pop`) e o JIT (kind
            // `KIND_FCOMI`) já tratam a forma; só faltava decodificar.
            6 => X87::CompareInt {
                i: rm,
                pop: false,
                unord: false,
            },
            7 => X87::CompareInt {
                i: rm,
                pop: true,
                unord: true,
            },
            _ => X87::Nop,
        },
        0xDC => match reg {
            0 => X87::BinaryStDest {
                op: BinOp::Add,
                i: rm,
                rev: false,
            },
            1 => X87::BinaryStDest {
                op: BinOp::Mul,
                i: rm,
                rev: false,
            },
            4 => X87::BinaryStDest {
                op: BinOp::Sub,
                i: rm,
                rev: true,
            },
            5 => X87::BinaryStDest {
                op: BinOp::Sub,
                i: rm,
                rev: false,
            },
            6 => X87::BinaryStDest {
                op: BinOp::Div,
                i: rm,
                rev: true,
            },
            7 => X87::BinaryStDest {
                op: BinOp::Div,
                i: rm,
                rev: false,
            },
            _ => X87::Nop,
        },
        0xDD => match reg {
            0 => X87::Free(rm),
            1 => X87::Exchange(rm),
            2 => X87::StoreSt { i: rm, pop: false },
            3 => X87::StoreSt { i: rm, pop: true },
            4 => X87::UCompareSt { i: rm, pops: 0 },
            5 => X87::CompareInt {
                i: rm,
                pop: true,
                unord: false,
            },
            _ => X87::Nop,
        },
        0xDE => match reg {
            0 => X87::BinaryPAdd(rm),
            1 => X87::BinaryPMul(rm),
            3 => X87::ComparePop2,
            4 => X87::BinaryPSubR(rm),
            5 => X87::BinaryPSub(rm),
            6 => X87::BinaryPDivR(rm),
            7 => X87::BinaryPDiv(rm),
            _ => X87::Nop,
        },
        0xDF => match reg {
            4 => match rm {
                // `fnstsw ax` (`DF E0`) e `fnstcw` (`DF E1`)? O primeiro é o
                // usado pelo laço temporal do Madagascar em 0x574039.
                0 => X87::StoreStatusAx,
                _ => X87::Nop,
            },
            5 => X87::CompareInt {
                i: rm,
                pop: true,
                unord: true,
            },
            6 => X87::CompareInt {
                i: rm,
                pop: true,
                unord: false,
            },
            _ => X87::Nop,
        },
        _ => X87::Nop,
    };
    Ok(Insn::X87(insn))
}

/// Decodifica uma instrução SSE/SSE2. Devolve `None` se não for SSE.
fn decode_sse(
    op2: u8,
    d: &mut Decoder,
    regs: &emu_api::cpu::Registers,
    p66: bool,
) -> Result<Option<crate::sse::Sse>, DecodeError> {
    use crate::sse::Sse;
    // Lê o ModRM sem consumir quando não for SSE.
    let start = d.pos;
    let sse = match op2 {
        0x10 => {
            // `F3 0F 10` = `movss` (escalar f32); `F2 0F 10` = `movsd`
            // (escalar f64); `66 0F 10` = `movupd` (128 bits, igual ao
            // `movups` aqui); sem prefixo = `movups` (128 bits).
            if d.rep == 0xF3 {
                let m = d.u8()?;
                let dst = (m >> 3) & 7;
                if m >> 6 == 3 {
                    Sse::MovssLoad {
                        dst,
                        src_xmm: Some(m & 7),
                        mem: None,
                    }
                } else {
                    let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                        Operand::Mem(x) => x,
                        _ => return Ok(None),
                    };
                    Sse::MovssLoad {
                        dst,
                        src_xmm: None,
                        mem: Some(mem),
                    }
                }
            } else if d.rep == 0xF2 {
                let m = d.u8()?;
                let dst = (m >> 3) & 7;
                if m >> 6 == 3 {
                    Sse::MovsdLoad {
                        dst,
                        src_xmm: Some(m & 7),
                        mem: None,
                    }
                } else {
                    let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                        Operand::Mem(x) => x,
                        _ => return Ok(None),
                    };
                    Sse::MovsdLoad {
                        dst,
                        src_xmm: None,
                        mem: Some(mem),
                    }
                }
            } else {
                let m = d.u8()?;
                if m >> 6 == 3 {
                    Sse::MovReg {
                        dst: (m >> 3) & 7,
                        src: m & 7,
                    }
                } else {
                    let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                        Operand::Mem(x) => x,
                        _ => return Ok(None),
                    };
                    Sse::Load {
                        dst: (m >> 3) & 7,
                        mem,
                        prefix: 0,
                    }
                }
            }
        }
        0x28 => {
            let m = d.u8()?;
            if m >> 6 == 3 {
                Sse::MovReg {
                    dst: (m >> 3) & 7,
                    src: m & 7,
                }
            } else {
                let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                    Operand::Mem(x) => x,
                    _ => return Ok(None),
                };
                Sse::Load {
                    dst: (m >> 3) & 7,
                    mem,
                    prefix: 0,
                }
            }
        }
        0x11 => {
            // `F3 0F 11` = `movss` store escalar; `F2 0F 11` = `movsd`
            // store (double baixo); sem prefixo = `movups` store.
            if d.rep == 0xF3 {
                let m = d.u8()?;
                let src = (m >> 3) & 7;
                if m >> 6 == 3 {
                    // reg-reg: `movss xmm_rm, xmm_reg` (dst[0] = src[0]).
                    Sse::MovssLoad {
                        dst: m & 7,
                        src_xmm: Some(src),
                        mem: None,
                    }
                } else {
                    let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                        Operand::Mem(x) => x,
                        _ => return Ok(None),
                    };
                    Sse::MovssStore { src, mem }
                }
            } else if d.rep == 0xF2 {
                let m = d.u8()?;
                let src = (m >> 3) & 7;
                if m >> 6 == 3 {
                    // reg-reg: `movsd xmm_rm, xmm_reg` (dst[0..1] = src[0..1]).
                    Sse::MovsdLoad {
                        dst: m & 7,
                        src_xmm: Some(src),
                        mem: None,
                    }
                } else {
                    let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                        Operand::Mem(x) => x,
                        _ => return Ok(None),
                    };
                    Sse::MovsdStore { src, mem }
                }
            } else {
                let m = d.u8()?;
                if m >> 6 == 3 {
                    Sse::MovReg {
                        dst: m & 7,
                        src: (m >> 3) & 7,
                    }
                } else {
                    let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                        Operand::Mem(x) => x,
                        _ => return Ok(None),
                    };
                    Sse::Store {
                        src: (m >> 3) & 7,
                        mem,
                        prefix: 0,
                    }
                }
            }
        }
        0x29 => {
            let m = d.u8()?;
            if m >> 6 == 3 {
                Sse::MovReg {
                    dst: m & 7,
                    src: (m >> 3) & 7,
                }
            } else {
                let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                    Operand::Mem(x) => x,
                    _ => return Ok(None),
                };
                Sse::Store {
                    src: (m >> 3) & 7,
                    mem,
                    prefix: 0,
                }
            }
        }
        // `movhlps xmm1, xmm2` (reg-reg, `0F 12`): dst[0..1] = src[2..3].
        // `movlps xmm1, m64` (memória, `0F 12`): dst[0..1] = m64, dst[2..3]
        // preservado. Com `66` é `movlpd` (mesma operação de 64 bits).
        // `F3 0F 12` = `movsldup`, `F2 0F 12` = `movddup` (SSE3,
        // ACHADO-001 — antes caíam em Unimplemented/exit(3)).
        0x12 if d.rep == 0xF3 || d.rep == 0xF2 => {
            let kind = if d.rep == 0xF3 { 0 } else { 2 };
            sse_bin1(op2, d, regs, |dst, src, mem| Sse::MovDup {
                dst,
                src,
                mem,
                kind,
            })?
        }
        0x12 => {
            let m = d.u8()?;
            if m >> 6 == 3 {
                Sse::Movhlps {
                    dst: (m >> 3) & 7,
                    src: m & 7,
                }
            } else {
                let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                    Operand::Mem(x) => x,
                    _ => return Ok(None),
                };
                Sse::MovLps {
                    dst: (m >> 3) & 7,
                    src: 0,
                    mem: Some(mem),
                    high: false,
                    store: false,
                }
            }
        }
        // `movlps m64, xmm` (`0F 13`): store dos 64 bits baixos.
        // Com `66` é `movlpd`. Só memória (mod=3 é #UD).
        0x13 => {
            if d.rep == 0xF2 || d.rep == 0xF3 {
                return Ok(None);
            }
            let m = d.u8()?;
            if m >> 6 == 3 {
                return Ok(None);
            }
            let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                Operand::Mem(x) => x,
                _ => return Ok(None),
            };
            Sse::MovLps {
                dst: 0,
                src: (m >> 3) & 7,
                mem: Some(mem),
                high: false,
                store: true,
            }
        }
        // `unpcklps` (`0F 14`) / `unpckhps` (`0F 15`); com `66`,
        // `unpcklpd`/`unpckhpd` (intercala de 64 bits).
        0x14 | 0x15 => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Punpck {
            dst,
            src,
            mem,
            high: op2 == 0x15,
            size: if p66 { 8 } else { 4 },
            mmx: false,
        })?,
        // `movhps xmm1, m64` (memória, `0F 16`): dst[2..3] = m64,
        // dst[0..1] preservado. Reg-reg é `movlhps`: dst[2..3] =
        // src[0..1]. Com `66` é `movhpd`. `F3 0F 16` é `movshdup`
        // (SSE3, ACHADO-001); `F2 0F 16` não existe (#UD -> None).
        0x16 if d.rep == 0xF3 => sse_bin1(op2, d, regs, |dst, src, mem| Sse::MovDup {
            dst,
            src,
            mem,
            kind: 1,
        })?,
        0x16 => {
            if d.rep == 0xF2 {
                return Ok(None);
            }
            let m = d.u8()?;
            if m >> 6 == 3 {
                Sse::MovLps {
                    dst: (m >> 3) & 7,
                    src: m & 7,
                    mem: None,
                    high: true,
                    store: false,
                }
            } else {
                let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                    Operand::Mem(x) => x,
                    _ => return Ok(None),
                };
                Sse::MovLps {
                    dst: (m >> 3) & 7,
                    src: 0,
                    mem: Some(mem),
                    high: true,
                    store: false,
                }
            }
        }
        // `movhps m64, xmm` (`0F 17`): store dos 64 bits altos.
        // Com `66` é `movhpd`. Só memória (mod=3 é #UD).
        0x17 => {
            if d.rep == 0xF2 || d.rep == 0xF3 {
                return Ok(None);
            }
            let m = d.u8()?;
            if m >> 6 == 3 {
                return Ok(None);
            }
            let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                Operand::Mem(x) => x,
                _ => return Ok(None),
            };
            Sse::MovLps {
                dst: 0,
                src: (m >> 3) & 7,
                mem: Some(mem),
                high: true,
                store: true,
            }
        }
        // Aritmética packed single (`addps`/`mulps`/`subps`/`divps`)
        // sem prefixo; `F3` = escalar single (`addss`/… — só a lane 0);
        // `F2` = escalar double (`addsd`/… — só o double baixo);
        // `66` = packed double (`addpd`/…).
        //
        // O código anterior ignorava o prefixo e decodificava tudo
        // como packed single: `addss` somava 4 lanes e destruía as
        // lanes 1–3, `addsd` somava floats em vez de doubles.
        0x58 => {
            if d.rep == 0xF3 {
                sse_bin1(op2, d, regs, |dst, src, mem| Sse::ArithFp {
                    dst,
                    src,
                    mem,
                    op: 0,
                    kind: 1,
                })?
            } else if d.rep == 0xF2 {
                sse_bin1(op2, d, regs, |dst, src, mem| Sse::ArithFp {
                    dst,
                    src,
                    mem,
                    op: 0,
                    kind: 3,
                })?
            } else if p66 {
                sse_bin1(op2, d, regs, |dst, src, mem| Sse::ArithFp {
                    dst,
                    src,
                    mem,
                    op: 0,
                    kind: 2,
                })?
            } else {
                sse_bin1(op2, d, regs, |dst, src, mem| Sse::Addps { dst, src, mem })?
            }
        }
        0x59 => {
            if d.rep == 0xF3 {
                sse_bin1(op2, d, regs, |dst, src, mem| Sse::ArithFp {
                    dst,
                    src,
                    mem,
                    op: 1,
                    kind: 1,
                })?
            } else if d.rep == 0xF2 {
                sse_bin1(op2, d, regs, |dst, src, mem| Sse::ArithFp {
                    dst,
                    src,
                    mem,
                    op: 1,
                    kind: 3,
                })?
            } else if p66 {
                sse_bin1(op2, d, regs, |dst, src, mem| Sse::ArithFp {
                    dst,
                    src,
                    mem,
                    op: 1,
                    kind: 2,
                })?
            } else {
                sse_bin1(op2, d, regs, |dst, src, mem| Sse::Mulps { dst, src, mem })?
            }
        }
        0x5C => {
            if d.rep == 0xF3 {
                sse_bin1(op2, d, regs, |dst, src, mem| Sse::ArithFp {
                    dst,
                    src,
                    mem,
                    op: 2,
                    kind: 1,
                })?
            } else if d.rep == 0xF2 {
                sse_bin1(op2, d, regs, |dst, src, mem| Sse::ArithFp {
                    dst,
                    src,
                    mem,
                    op: 2,
                    kind: 3,
                })?
            } else if p66 {
                sse_bin1(op2, d, regs, |dst, src, mem| Sse::ArithFp {
                    dst,
                    src,
                    mem,
                    op: 2,
                    kind: 2,
                })?
            } else {
                sse_bin1(op2, d, regs, |dst, src, mem| Sse::Subps { dst, src, mem })?
            }
        }
        0x5E => {
            if d.rep == 0xF3 {
                sse_bin1(op2, d, regs, |dst, src, mem| Sse::ArithFp {
                    dst,
                    src,
                    mem,
                    op: 3,
                    kind: 1,
                })?
            } else if d.rep == 0xF2 {
                sse_bin1(op2, d, regs, |dst, src, mem| Sse::ArithFp {
                    dst,
                    src,
                    mem,
                    op: 3,
                    kind: 3,
                })?
            } else if p66 {
                sse_bin1(op2, d, regs, |dst, src, mem| Sse::ArithFp {
                    dst,
                    src,
                    mem,
                    op: 3,
                    kind: 2,
                })?
            } else {
                sse_bin1(op2, d, regs, |dst, src, mem| Sse::Divps { dst, src, mem })?
            }
        }
        // `minps`/`maxps` (`0F 5D/5F`); `F3` = `minss`/`maxss`,
        // `F2` = `minsd`/`maxsd`, `66` = `minpd`/`maxpd`.
        0x5D | 0x5F => {
            let kind = if d.rep == 0xF3 {
                1
            } else if d.rep == 0xF2 {
                3
            } else if p66 {
                2
            } else {
                0
            };
            sse_bin1(op2, d, regs, |dst, src, mem| Sse::MinMaxFp {
                dst,
                src,
                mem,
                is_max: op2 == 0x5F,
                kind,
            })?
        }
        // `cvtps2pd` (sem prefixo), `cvtpd2ps` (`66`), `cvtss2sd`
        // (`F3`), `cvtsd2ss` (`F2`) — `0F 5A`.
        0x5A => {
            let op = if d.rep == 0xF3 {
                2
            } else if d.rep == 0xF2 {
                3
            } else if p66 {
                1
            } else {
                0
            };
            sse_bin1(op2, d, regs, |dst, src, mem| Sse::CvtFp {
                dst,
                src,
                mem,
                op,
            })?
        }
        // `cvtdq2ps` (sem prefixo), `cvtps2dq` (`66`, rounding MXCSR),
        // `cvttps2dq` (`F3`, truncamento) — `0F 5B`.
        0x5B => {
            let op = if d.rep == 0xF3 {
                6
            } else if p66 {
                5
            } else {
                4
            };
            sse_bin1(op2, d, regs, |dst, src, mem| Sse::CvtFp {
                dst,
                src,
                mem,
                op,
            })?
        }
        // `movmskps` (`0F 50`) / `movmskpd` (`66 0F 50`).
        0x50 => {
            let m = d.u8()?;
            if m >> 6 != 3 {
                return Ok(None);
            }
            Sse::Movmsk {
                dst: (m >> 3) & 7,
                src: m & 7,
                kind: if p66 { 1 } else { 0 },
            }
        }
        // `sqrtps` (`0F 51`); `F3` = `sqrtss`, `F2` = `sqrtsd`,
        // `66` = `sqrtpd`.
        0x51 => {
            let kind = if d.rep == 0xF3 {
                1
            } else if d.rep == 0xF2 {
                3
            } else if p66 {
                2
            } else {
                0
            };
            sse_bin1(op2, d, regs, |dst, src, mem| Sse::SqrtFp {
                dst,
                src,
                mem,
                kind,
            })?
        }
        // `rsqrtps` (`0F 52`); `F3` = `rsqrtss` (escalar).
        0x52 => {
            if p66 || d.rep == 0xF2 {
                return Ok(None);
            }
            let scalar = d.rep == 0xF3;
            sse_bin1(op2, d, regs, |dst, src, mem| Sse::RsqrtRcp {
                dst,
                src,
                mem,
                is_rcp: false,
                scalar,
            })?
        }
        // `rcpps` (`0F 53`); `F3` = `rcpss` (escalar).
        0x53 => {
            if p66 || d.rep == 0xF2 {
                return Ok(None);
            }
            let scalar = d.rep == 0xF3;
            sse_bin1(op2, d, regs, |dst, src, mem| Sse::RsqrtRcp {
                dst,
                src,
                mem,
                is_rcp: true,
                scalar,
            })?
        }
        // `andps`/`andpd` (`0F 54`, `66` = double), `orps`/`orpd`
        // (`0F 55`) e `andnps`/`andnpd` (`0F 56`): bitwise de 128
        // bits, igual ao `pand`/`por`/`pandn` SSE2.
        0x54 => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Pand {
            dst,
            src,
            mem,
            mmx: false,
        })?,
        0x55 => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Por {
            dst,
            src,
            mem,
            mmx: false,
        })?,
        0x56 => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Pandn {
            dst,
            src,
            mem,
            mmx: false,
        })?,
        // `shufps xmm1, xmm2/m128, imm8` (`0F C6`); com `66` é
        // `shufpd` (shuffle de 2 doubles — o código anterior
        // decodificava como `shufps`, com lanes errados).
        0xC6 => {
            let m = d.u8()?;
            let dst = (m >> 3) & 7;
            let (src, mem) = if m >> 6 == 3 {
                (m & 7, None)
            } else {
                let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                    Operand::Mem(x) => x,
                    _ => return Ok(None),
                };
                (0, Some(mem))
            };
            let imm = d.u8()?;
            if p66 {
                Sse::Shufpd { dst, src, mem, imm }
            } else {
                Sse::Shufps { dst, src, mem, imm }
            }
        }
        // `punpcklqdq`/`punpckhqdq` (`66 0F 6C/6D`, 128 bits).
        0x6C | 0x6D => {
            if !p66 {
                return Ok(None);
            }
            sse_bin1(op2, d, regs, |dst, src, mem| Sse::Punpck {
                dst,
                src,
                mem,
                high: op2 == 0x6D,
                size: 8,
                mmx: false,
            })?
        }
        0x6E if p66 => {
            let m = d.u8()?;
            let dst = (m >> 3) & 7;
            if m >> 6 == 3 {
                // `movd xmm, r32`: a fonte é um GPR. O código anterior
                // produzia `Movd` com `src_xmm`, que lê de `xmm` —
                // registrador errado.
                Sse::MovdGpr {
                    dst,
                    src_gpr: m & 7,
                }
            } else {
                let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                    Operand::Mem(x) => x,
                    _ => return Ok(None),
                };
                Sse::Movd {
                    dst,
                    mem: Some(mem),
                    src_xmm: None,
                }
            }
        }
        0x6E => {
            // `F2`/`F3 0F 6E` são inválidas (#UD no hardware): sem
            // este retorno decodificariam como `movd mm` (MMX).
            if d.rep == 0xF2 || d.rep == 0xF3 {
                return Ok(None);
            }
            // `movd mm, r/m32` (MMX, 64 bits): carrega 32 bits no
            // `mm` (low) e zera os 32 altos. Reg-reg: a fonte é um
            // GPR, não um `mm`.
            let m = d.u8()?;
            let dst = (m >> 3) & 7;
            if m >> 6 == 3 {
                Sse::MmxMovd {
                    dst,
                    src_gpr: Some(m & 7),
                    mem: None,
                }
            } else {
                let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                    Operand::Mem(x) => x,
                    _ => return Ok(None),
                };
                Sse::MmxMovd {
                    dst,
                    src_gpr: None,
                    mem: Some(mem),
                }
            }
        }
        0x7E if d.rep == 0xF3 => {
            // `movq xmm, xmm/m64` (`F3 0F 7E`): move 64 bits e zera os
            // 64 altos do destino. Sem este braço a instrução caía no
            // braço MMX abaixo e executava como `movd` (store de 32
            // bits a partir de `mm`) — corrupção silenciosa em
            // helpers de double do Game.exe (ex.: `f3 0f 7e 44 24 04`
            // sobrescrevia o slot de stack do argumento double).
            let m = d.u8()?;
            let dst = (m >> 3) & 7;
            if m >> 6 == 3 {
                Sse::MovqXmm {
                    dst,
                    src_xmm: Some(m & 7),
                    mem: None,
                }
            } else {
                let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                    Operand::Mem(x) => x,
                    _ => return Ok(None),
                };
                Sse::MovqXmm {
                    dst,
                    src_xmm: None,
                    mem: Some(mem),
                }
            }
        }
        0x7E if p66 => {
            let m = d.u8()?;
            let reg = (m >> 3) & 7;
            if m >> 6 == 3 {
                // `movd r32, xmm`: o destino é um GPR. O código anterior
                // produzia `Movd { dst: 0, ... }`, que escrevia em
                // `xmm0` em vez do GPR.
                Sse::MovdToGpr {
                    dst_gpr: m & 7,
                    src: reg,
                }
            } else {
                let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                    Operand::Mem(x) => x,
                    _ => return Ok(None),
                };
                // `movd m32, xmm`: só 32 bits (o `Store` genérico
                // escreveria 128 bits).
                Sse::MovdStore { src: reg, mem }
            }
        }
        0x7E => {
            // `F2 0F 7E` é inválida (#UD no hardware); `F3` já foi
            // tratada pelo braço `MovqXmm` acima.
            if d.rep == 0xF2 {
                return Ok(None);
            }
            // `movd r/m32, mm` (MMX, 64 bits): grava os 32 bits
            // baixos do `mm`. Reg-reg: o destino é um GPR.
            let m = d.u8()?;
            let reg = (m >> 3) & 7;
            if m >> 6 == 3 {
                Sse::MmxMovdToGpr {
                    dst_gpr: m & 7,
                    src: reg,
                }
            } else {
                let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                    Operand::Mem(x) => x,
                    _ => return Ok(None),
                };
                Sse::MmxMovdStore { src: reg, mem }
            }
        }
        0x6F | 0x7F => {
            let m = d.u8()?;
            let reg = (m >> 3) & 7;
            if m >> 6 == 3 {
                if p66 || d.rep == 0xF3 {
                    // `movdqa` (`66`) e `movdqu` (`F3`): 128 bits.
                    // Sem prefixo é `movq` (64 bits, MMX).
                    Sse::MovReg {
                        dst: if op2 == 0x6F { reg } else { m & 7 },
                        src: if op2 == 0x6F { m & 7 } else { reg },
                    }
                } else {
                    // `movq mm,mm` (64 bits). Sem o prefixo `66` não é
                    // `movdqa`: decodificar como 128 bits escrevia 16
                    // bytes e corrompia a pilha do chamador (o `memset`
                    // MMX do SND do Batman: Vengeance sobrescrevia o
                    // `ebp` salvo e o `ret` do init pulava para 0).
                    Sse::Movq {
                        dst: if op2 == 0x6F { reg } else { m & 7 },
                        src_xmm: Some(if op2 == 0x6F { m & 7 } else { reg }),
                        mem: None,
                    }
                }
            } else {
                let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                    Operand::Mem(x) => x,
                    _ => return Ok(None),
                };
                if p66 || d.rep == 0xF3 {
                    // `movdqa` (`66`, prefix 1) e `movdqu` (`F3`,
                    // prefix 2): 128 bits. O código anterior
                    // decodificava `F3 0F 6F/7F` como `movq` (64 bits
                    // — metade do vetor).
                    if op2 == 0x6F {
                        Sse::Load {
                            dst: reg,
                            mem,
                            prefix: if p66 { 1 } else { 2 },
                        }
                    } else {
                        Sse::Store {
                            src: reg,
                            mem,
                            prefix: if p66 { 1 } else { 2 },
                        }
                    }
                } else if op2 == 0x6F {
                    // `movq mm,m64` (64 bits).
                    Sse::Movq {
                        dst: reg,
                        src_xmm: None,
                        mem: Some(mem),
                    }
                } else {
                    // `movq m64,mm` (64 bits).
                    Sse::MovqStore { src: reg, mem }
                }
            }
        }
        // `pxor` (MMX `0F EF` sem `66`, 64 bits; SSE2 `66 0F EF`,
        // 128 bits). `0F 57` é `xorps` (SSE, sempre 128 bits).
        0xEF => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Pxor {
            dst,
            src,
            mem,
            mmx: !p66,
        })?,
        0x57 => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Pxor {
            dst,
            src,
            mem,
            mmx: false,
        })?,
        // `pand` (MMX `0F DB` sem `66`, 64 bits; SSE2 com `66`).
        0xDB => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Pand {
            dst,
            src,
            mem,
            mmx: !p66,
        })?,
        // `por` (MMX `0F EB` sem `66`, 64 bits; SSE2 com `66`).
        0xEB => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Por {
            dst,
            src,
            mem,
            mmx: !p66,
        })?,
        // `pandn` (MMX `0F DF` sem `66`; SSE2 com `66`).
        0xDF => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Pandn {
            dst,
            src,
            mem,
            mmx: !p66,
        })?,
        0x74..=0x76 => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Pcmpeq {
            dst,
            src,
            mem,
            size: if op2 == 0x74 {
                1
            } else if op2 == 0x75 {
                2
            } else {
                4
            },
            mmx: !p66,
        })?,
        // `pcmpgtb/w/d` (`0F 64/65/66`; MMX sem `66`, SSE2 com `66`).
        0x64..=0x66 => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Pcmpgt {
            dst,
            src,
            mem,
            size: if op2 == 0x64 {
                1
            } else if op2 == 0x65 {
                2
            } else {
                4
            },
            mmx: !p66,
        })?,
        // `punpcklbw/lwd/ldq` (`0F 60/61/62`) e `punpckhbw/hwd/hdq`
        // (`0F 68/69/6A`); MMX sem `66`, SSE2 com `66`.
        0x60 | 0x61 | 0x62 | 0x68 | 0x69 | 0x6A => {
            sse_bin1(op2, d, regs, |dst, src, mem| Sse::Punpck {
                dst,
                src,
                mem,
                high: matches!(op2, 0x68 | 0x69 | 0x6A),
                size: if matches!(op2, 0x60 | 0x68) {
                    1
                } else if matches!(op2, 0x61 | 0x69) {
                    2
                } else {
                    4
                },
                mmx: !p66,
            })?
        }
        // `packsswb` (0x63), `packssdw` (0x6B), `packuswb` (0x67).
        0x63 | 0x6B | 0x67 => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Pack {
            dst,
            src,
            mem,
            op: if op2 == 0x63 {
                0
            } else if op2 == 0x6B {
                1
            } else {
                2
            },
            mmx: !p66,
        })?,
        // `paddb/w/d/q` (`0F FC/FD/FE/D4`); MMX sem `66`, SSE2 com `66`.
        // Antes só com `66` — sem ele, o Madagascar morria com
        // "instrução não implementada".
        0xFC | 0xFD | 0xFE | 0xD4 => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Padd {
            dst,
            src,
            mem,
            size: if op2 == 0xFC {
                1
            } else if op2 == 0xFD {
                2
            } else if op2 == 0xFE {
                4
            } else {
                8
            },
            mmx: !p66,
        })?,
        // `psubb/w/d/q` SSE2 (`66 0F F8/F9/FA/FB`, 128 bits).
        0xF8..=0xFB if p66 => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Psub {
            dst,
            src,
            mem,
            size: if op2 == 0xF8 {
                1
            } else if op2 == 0xF9 {
                2
            } else if op2 == 0xFA {
                4
            } else {
                8
            },
            mmx: false,
        })?,
        // `psubb/w/d/q` MMX (`0F F8/F9/FA/FB` sem `66`, 64 bits).
        0xF8 | 0xF9 | 0xFA | 0xFB => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Psub {
            dst,
            src,
            mem,
            size: if op2 == 0xF8 {
                1
            } else if op2 == 0xF9 {
                2
            } else if op2 == 0xFA {
                4
            } else {
                8
            },
            mmx: true,
        })?,
        // CORREÇÃO (auditoria §2.4/§5 errou aqui, e o código também):
        // `0F E8` NÃO é `psubb` e `0F EA` NÃO é `psubd` — o mapa real
        // (Intel SDM / kernel x86-opcode-map.txt) é `E8` = `psubsb`,
        // `E9` = `psubsw`, `EA` = `pminsw`, `EC` = `paddsb`. O código
        // anterior decodificava saturação como subtração comum e
        // `pminsw` como `psubd` — cálculo errado em silêncio.
        // Saturação com sinal: `psubsb` (0xE8), `psubsw` (0xE9),
        // `paddsb` (0xEC), `paddsw` (0xED).
        0xE8 | 0xE9 | 0xEC | 0xED => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Psat {
            dst,
            src,
            mem,
            size: if matches!(op2, 0xE8 | 0xEC) { 1 } else { 2 },
            is_sub: matches!(op2, 0xE8 | 0xE9),
            signed: true,
            mmx: !p66,
        })?,
        // Saturação sem sinal: `psubusb` (0xD8), `psubusw` (0xD9),
        // `paddusb` (0xDC), `paddusw` (0xDD).
        0xD8 | 0xD9 | 0xDC | 0xDD => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Psat {
            dst,
            src,
            mem,
            size: if matches!(op2, 0xD8 | 0xDC) { 1 } else { 2 },
            is_sub: matches!(op2, 0xD8 | 0xD9),
            signed: false,
            mmx: !p66,
        })?,
        // CORREÇÃO (mesmo erro acima): `0F E0` NÃO é `paddsb` e
        // `0F E2` NÃO é `psubsb` — `E0` = `pavgb`, `E1` = `psraw`,
        // `E2` = `psrad`, `E3` = `pavgw`.
        // `pavgb` (0xE0) / `pavgw` (0xE3).
        0xE0 | 0xE3 => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Pavg {
            dst,
            src,
            mem,
            size: if op2 == 0xE0 { 1 } else { 2 },
            mmx: !p66,
        })?,
        // `psraw`/`psrad` por registrador (`0F E1/E2`).
        0xE1 | 0xE2 => sse_bin1(op2, d, regs, |dst, src, mem| Sse::PshiftReg {
            dst,
            src,
            mem,
            op: 1,
            size: if op2 == 0xE1 { 2 } else { 4 },
            mmx: !p66,
        })?,
        // `psllw`/`pslld`/`psllq` por registrador (`0F F1/F2/F3`).
        0xF1 | 0xF2 | 0xF3 => sse_bin1(op2, d, regs, |dst, src, mem| Sse::PshiftReg {
            dst,
            src,
            mem,
            op: 2,
            size: if op2 == 0xF1 {
                2
            } else if op2 == 0xF2 {
                4
            } else {
                8
            },
            mmx: !p66,
        })?,
        // Multiplicação: `pmullw` (0xD5), `pmulhw` (0xE5), `pmulhuw`
        // (0xE4), `pmaddwd` (0xF5), `pmuludq` (0xF4).
        0xD5 | 0xE5 | 0xF5 | 0xE4 | 0xF4 => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Pmul {
            dst,
            src,
            mem,
            kind: if op2 == 0xD5 {
                0
            } else if op2 == 0xE5 {
                1
            } else if op2 == 0xF5 {
                2
            } else if op2 == 0xE4 {
                3
            } else {
                4
            },
            mmx: !p66,
        })?,
        // `pminub` (0xDA) / `pmaxub` (0xDE) / `pminsw` (0xEA) /
        // `pmaxsw` (0xEE).
        0xDA | 0xDE | 0xEA | 0xEE => sse_bin1(op2, d, regs, |dst, src, mem| Sse::PminMax {
            dst,
            src,
            mem,
            is_max: matches!(op2, 0xDE | 0xEE),
            size: if matches!(op2, 0xEA | 0xEE) { 2 } else { 1 },
            mmx: !p66,
        })?,
        // `cvttpd2dq` (`66 0F E6`, trunca), `cvtpd2dq` (`F2 0F E6`,
        // rounding MXCSR), `cvtdq2pd` (`F3 0F E6`).
        0xE6 => {
            let op = if d.rep == 0xF3 {
                9
            } else if d.rep == 0xF2 {
                7
            } else if p66 {
                8
            } else {
                return Ok(None);
            };
            sse_bin1(op2, d, regs, |dst, src, mem| Sse::CvtFp {
                dst,
                src,
                mem,
                op,
            })?
        }
        // `movntq m64, mm` (`0F E7`); com `66` é `movntdq`
        // (store de 128 bits). Só memória (mod=3 é #UD).
        0xE7 => {
            let m = d.u8()?;
            if m >> 6 == 3 {
                return Ok(None);
            }
            let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                Operand::Mem(x) => x,
                _ => return Ok(None),
            };
            if p66 {
                Sse::Store {
                    src: (m >> 3) & 7,
                    mem,
                    prefix: 1,
                }
            } else {
                Sse::MovqStore {
                    src: (m >> 3) & 7,
                    mem,
                }
            }
        }
        // `lddqu xmm, m128` (`F2 0F F0`): load desalinhado de 128 bits.
        0xF0 => {
            if d.rep != 0xF2 {
                return Ok(None);
            }
            let m = d.u8()?;
            if m >> 6 == 3 {
                return Ok(None);
            }
            let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                Operand::Mem(x) => x,
                _ => return Ok(None),
            };
            Sse::Load {
                dst: (m >> 3) & 7,
                mem,
                prefix: 2,
            }
        }
        // `psadbw` (0xF6).
        0xF6 => sse_bin1(op2, d, regs, |dst, src, mem| Sse::Psadbw {
            dst,
            src,
            mem,
            mmx: !p66,
        })?,
        // Deslocamentos imediatos, grupos `0F 71` (word), `0F 72`
        // (dword), `0F 73` (qword). O campo `reg` do ModRM é a
        // extensão: 2 = `psrl`, 6 = `psll`, 4 = `psra` (71/72).
        // `66 0F 73 /3` = `psrldq` e `/7` = `pslldq` (deslocamento de
        // BYTES no vetor de 128 bits); sem o `66`, `/3` é reservado
        // (não existe `psraq`) — o código anterior decodificava
        // `/3` como `psra` de 64 bits (errado) — e `/7` não existia.
        // O destino é sempre um registrador (mod=3).
        0x71 | 0x72 | 0x73 => {
            let m = d.u8()?;
            if m >> 6 != 3 {
                return Ok(None);
            }
            let reg = (m >> 3) & 7;
            if op2 == 0x73 && p66 && (reg == 3 || reg == 7) {
                let imm = d.u8()?;
                return Ok(Some(Sse::PshiftDQ {
                    dst: m & 7,
                    imm,
                    left: reg == 7,
                }));
            }
            let op = match reg {
                2 => 0u8,                // psrl
                6 => 2u8,                // psll
                4 if op2 != 0x73 => 1u8, // psra (71/72)
                _ => return Ok(None),
            };
            let imm = d.u8()?;
            Sse::Pshift {
                dst: m & 7,
                imm,
                op,
                size: if op2 == 0x71 {
                    2
                } else if op2 == 0x72 {
                    4
                } else {
                    8
                },
                mmx: !p66,
            }
        }
        // `pshufw` (`0F 70`, MMX); `66` = `pshufd`, `F2` = `pshuflw`,
        // `F3` = `pshufhw` (SSE2).
        0x70 => {
            let kind = if p66 {
                1
            } else if d.rep == 0xF2 {
                2
            } else if d.rep == 0xF3 {
                3
            } else {
                0
            };
            let m = d.u8()?;
            let dst = (m >> 3) & 7;
            let (src, mem) = if m >> 6 == 3 {
                (m & 7, None)
            } else {
                let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                    Operand::Mem(x) => x,
                    _ => return Ok(None),
                };
                (0, Some(mem))
            };
            let imm = d.u8()?;
            Sse::Pshuf {
                dst,
                src,
                mem,
                imm,
                kind,
            }
        }
        // `psrlw`/`psrld`/`psrlq` por registrador (`0F D1/D2/D3`):
        // o count é o valor de 64 bits da fonte.
        0xD1 | 0xD2 | 0xD3 => sse_bin1(op2, d, regs, |dst, src, mem| Sse::PshiftReg {
            dst,
            src,
            mem,
            op: 0,
            size: if op2 == 0xD1 {
                2
            } else if op2 == 0xD2 {
                4
            } else {
                8
            },
            mmx: !p66,
        })?,
        // `movq2dq xmm, mm` (`F3 0F D6`), `movdq2q mm, xmm`
        // (`F2 0F D6`), `movq xmm, xmm/m64` (`66 0F D6`).
        0xD6 => {
            if d.rep == 0xF3 || d.rep == 0xF2 {
                let m = d.u8()?;
                if m >> 6 != 3 {
                    return Ok(None);
                }
                Sse::MovQ2 {
                    dst: (m >> 3) & 7,
                    src: m & 7,
                    to_xmm: d.rep == 0xF3,
                }
            } else if p66 {
                let m = d.u8()?;
                let dst = (m >> 3) & 7;
                if m >> 6 == 3 {
                    Sse::MovqXmm {
                        dst,
                        src_xmm: Some(m & 7),
                        mem: None,
                    }
                } else {
                    let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                        Operand::Mem(x) => x,
                        _ => return Ok(None),
                    };
                    Sse::MovqXmm {
                        dst,
                        src_xmm: None,
                        mem: Some(mem),
                    }
                }
            } else {
                return Ok(None);
            }
        }
        // `pmovmskb r32, mm` (`0F D7`) / `pmovmskb r32, xmm`
        // (`66 0F D7`): o MSB de cada byte vira um bit do GPR.
        // O código anterior lia o ModRM e devolvia `None` nos dois
        // casos — a instrução não existia, apesar de `Sse::Movmsk`
        // ter execução (morta) e a auditoria listá-la como
        // implementada.
        0xD7 => {
            let m = d.u8()?;
            if m >> 6 != 3 {
                return Ok(None);
            }
            Sse::Movmsk {
                dst: (m >> 3) & 7,
                src: m & 7,
                kind: if p66 { 3 } else { 2 },
            }
        }
        0x2A => {
            // `cvtpi2ps` (sem prefixo: 2×i32 do `mm` → 2×f32),
            // `cvtpi2pd` (`66`: 2×i32 → 2×f64), `cvtsi2ss` (`F3`:
            // r/m32 → f32), `cvtsi2sd` (`F2`: r/m32 → f64).
            //
            // O código anterior decodificava tudo como `cvtsi2sd`
            // (`single=false`, `width=4`): `cvtpi2ps` virava uma
            // instrução completamente diferente e `cvtsi2ss` virava
            // double.
            let m = d.u8()?;
            let dst = (m >> 3) & 7;
            if d.rep == 0xF3 || d.rep == 0xF2 {
                if m >> 6 == 3 {
                    Sse::Cvtsi2s {
                        dst,
                        src: m & 7,
                        mem: None,
                        width: 4,
                        single: d.rep == 0xF3,
                    }
                } else {
                    let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                        Operand::Mem(x) => x,
                        _ => return Ok(None),
                    };
                    Sse::Cvtsi2s {
                        dst,
                        src: 0,
                        mem: Some(mem),
                        width: 4,
                        single: d.rep == 0xF3,
                    }
                }
            } else {
                // `cvtpi2ps`/`cvtpi2pd`: fonte é `mm` (reg) ou m64.
                let to_double = p66;
                if m >> 6 == 3 {
                    Sse::CvtPi2P {
                        dst,
                        src_mm: m & 7,
                        mem: None,
                        to_double,
                    }
                } else {
                    let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                        Operand::Mem(x) => x,
                        _ => return Ok(None),
                    };
                    Sse::CvtPi2P {
                        dst,
                        src_mm: 0,
                        mem: Some(mem),
                        to_double,
                    }
                }
            }
        }
        // `movntps m128, xmm` (`0F 2B`); com `66` é `movntpd`.
        // Store não-temporal — semanticamente igual ao store normal
        // aqui (sem cache). Só memória (mod=3 é #UD).
        0x2B => {
            let m = d.u8()?;
            if m >> 6 == 3 {
                return Ok(None);
            }
            let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                Operand::Mem(x) => x,
                _ => return Ok(None),
            };
            Sse::Store {
                src: (m >> 3) & 7,
                mem,
                prefix: if p66 { 1 } else { 0 },
            }
        }
        0x2C | 0x2D => {
            // `cvtt*` (`0F 2C`, trunca) / `cvt*` (`0F 2D`, rounding
            // do MXCSR) — 4 formas pelo prefixo:
            // sem prefixo = packed p/ `mm` (`cvtt ps2pi`/`cvtps2pi`),
            // `66` = packed double p/ `mm` (`cvtt pd2pi`/`cvtpd2pi`),
            // `F3` = escalar f32 p/ GPR (`cvttss2si`/`cvtss2si`),
            // `F2` = escalar f64 p/ GPR (`cvttsd2si`/`cvtsd2si`).
            //
            // O código anterior decidia `single` só pelo op2 (nunca
            // pelo prefixo): `cvttps2pi` lia f64 como fonte,
            // `cvttss2si` lia f32 como f64, `cvtps2pi` lia só a lane 0.
            let m = d.u8()?;
            let dst = (m >> 3) & 7;
            let trunc = op2 == 0x2C;
            if d.rep == 0xF3 || d.rep == 0xF2 {
                // Escalar p/ GPR.
                if m >> 6 == 3 {
                    Sse::Cvt2si {
                        dst,
                        src: m & 7,
                        mem: None,
                        trunc,
                        single: d.rep == 0xF3,
                    }
                } else {
                    let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                        Operand::Mem(x) => x,
                        _ => return Ok(None),
                    };
                    Sse::Cvt2si {
                        dst,
                        src: 0,
                        mem: Some(mem),
                        trunc,
                        single: d.rep == 0xF3,
                    }
                }
            } else {
                // Packed p/ `mm`.
                let double = p66;
                if m >> 6 == 3 {
                    Sse::CvtP2Pi {
                        dst_mm: dst,
                        src: m & 7,
                        mem: None,
                        trunc,
                        double,
                    }
                } else {
                    let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                        Operand::Mem(x) => x,
                        _ => return Ok(None),
                    };
                    Sse::CvtP2Pi {
                        dst_mm: dst,
                        src: 0,
                        mem: Some(mem),
                        trunc,
                        double,
                    }
                }
            }
        }
        // `ucomiss` (`0F 2E`) / `comiss` (`0F 2F`); com `66`,
        // `ucomisd`/`comisd` (double).
        0x2E | 0x2F => {
            if d.rep == 0xF2 || d.rep == 0xF3 {
                return Ok(None);
            }
            let m = d.u8()?;
            let dst = (m >> 3) & 7;
            if m >> 6 == 3 {
                Sse::Comis {
                    dst,
                    src: m & 7,
                    mem: None,
                    double: p66,
                }
            } else {
                let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                    Operand::Mem(x) => x,
                    _ => return Ok(None),
                };
                Sse::Comis {
                    dst,
                    src: 0,
                    mem: Some(mem),
                    double: p66,
                }
            }
        }
        0xAE => {
            let m = d.u8()?;
            let reg = (m >> 3) & 7;
            if m >> 6 == 3 {
                // Formas com registrador: só as fences são válidas
                // (LFENCE /5, MFENCE /6, SFENCE /7); FXSAVE/FXRSTOR e
                // LDMXCSR/STMXCSR com mod=3 são #UD.
                match reg {
                    5 | 6 | 7 => Sse::Fence,
                    _ => return Err(DecodeError::Unknown),
                }
            } else {
                let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                    Operand::Mem(x) => x,
                    _ => {
                        d.pos = start;
                        return Ok(None);
                    }
                };
                match reg {
                    0 => Sse::Fxsave(mem),
                    1 => Sse::Fxrstor(mem),
                    2 => Sse::Ldmxcsr(mem),
                    3 => Sse::Stmxcsr(mem),
                    // clflush m8 (0F AE /7, mod != 3): no-op — não há
                    // modelo de cache no emulador.
                    7 => Sse::Clflush,
                    // /4, /5, /6 com memória são reservados (#UD).
                    _ => return Err(DecodeError::Unknown),
                }
            }
        }
        // `cmpps`/`cmpss`/`cmppd`/`cmpsd` (`0F C2` + imm8).
        0xC2 => {
            let kind = if d.rep == 0xF3 {
                1
            } else if d.rep == 0xF2 {
                3
            } else if p66 {
                2
            } else {
                0
            };
            let m = d.u8()?;
            let dst = (m >> 3) & 7;
            let (src, mem) = if m >> 6 == 3 {
                (m & 7, None)
            } else {
                let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
                    Operand::Mem(x) => x,
                    _ => return Ok(None),
                };
                (0, Some(mem))
            };
            let imm = d.u8()?;
            Sse::CmpFp {
                dst,
                src,
                mem,
                imm,
                kind,
            }
        }
        // `pinsrw mm/xmm, r32/m16, imm8` (`0F C4`, `66` = xmm).
        0xC4 => {
            let m = d.u8()?;
            let dst = (m >> 3) & 7;
            let (src_gpr, mem) = if m >> 6 == 3 {
                (m & 7, None)
            } else {
                let mem = match decode_rm(d, regs, m >> 6, m & 7, 2)? {
                    Operand::Mem(x) => x,
                    _ => return Ok(None),
                };
                (0, Some(mem))
            };
            let imm = d.u8()?;
            Sse::Pinsrw {
                dst,
                src_gpr,
                mem,
                imm,
                mmx: !p66,
            }
        }
        // `pextrw r32, mm/xmm, imm8` (`0F C5`, `66` = xmm). O destino
        // é o campo `r/m` (só registrador — memória é #UD).
        0xC5 => {
            let m = d.u8()?;
            if m >> 6 != 3 {
                return Ok(None);
            }
            let imm = d.u8()?;
            Sse::Pextrw {
                dst_gpr: m & 7,
                src: (m >> 3) & 7,
                imm,
                mmx: !p66,
            }
        }
        // SSE3 horizontal/addsub (ACHADO-001): `66 0F 7C` haddpd,
        // `F2 0F 7C` haddps, `66 0F 7D` hsubpd, `F2 0F 7D` hsubps,
        // `66 0F D0` addsubpd, `F2 0F D0` addsubps. Sem prefixo (ou
        // F3) é #UD -> None (Unknown ruidoso no chamador).
        0x7C | 0x7D | 0xD0 => {
            let op = match (op2, p66, d.rep) {
                (0x7C, false, 0xF2) => 0,
                (0x7C, true, 0) => 1,
                (0x7D, false, 0xF2) => 2,
                (0x7D, true, 0) => 3,
                (0xD0, false, 0xF2) => 4,
                (0xD0, true, 0) => 5,
                _ => return Ok(None),
            };
            sse_bin1(op2, d, regs, |dst, src, mem| Sse::HaddSub {
                dst,
                src,
                mem,
                op,
            })?
        }
        // `maskmovq mm1, mm2` (`0F F7`) / `maskmovdqu xmm1, xmm2`
        // (`66 0F F7`): store mascarado em [EDI], só reg-reg.
        0xF7 => {
            let m = d.u8()?;
            if m >> 6 != 3 {
                return Ok(None);
            }
            Sse::MaskMov {
                src: (m >> 3) & 7,
                mask: m & 7,
                mmx: !p66,
            }
        }
        _ => {
            d.pos = start;
            return Ok(None);
        }
    };
    Ok(Some(sse))
}

fn sse_bin<F>(
    _op2: u8,
    d: &mut Decoder,
    regs: &emu_api::cpu::Registers,
    f: F,
) -> Result<Option<crate::sse::Sse>, DecodeError>
where
    F: FnOnce(u8, u8, Option<MemOperand>) -> crate::sse::Sse,
{
    let m = d.u8()?;
    let dst = (m >> 3) & 7;
    if m >> 6 == 3 {
        Ok(Some(f(dst, m & 7, None)))
    } else {
        let mem = match decode_rm(d, regs, m >> 6, m & 7, 4)? {
            Operand::Mem(x) => x,
            _ => return Ok(None),
        };
        Ok(Some(f(dst, 0, Some(mem))))
    }
}

/// Envolve `sse_bin` num valor `Sse` (nunca é `None` na prática).
fn sse_bin1<F>(
    op2: u8,
    d: &mut Decoder,
    regs: &emu_api::cpu::Registers,
    f: F,
) -> Result<crate::sse::Sse, DecodeError>
where
    F: FnOnce(u8, u8, Option<MemOperand>) -> crate::sse::Sse,
{
    Ok(sse_bin(op2, d, regs, f)?.unwrap_or(crate::sse::Sse::Other))
}

fn mem_simple(disp: i32, size: u8, seg: u8) -> MemOperand {
    MemOperand {
        base: None,
        index: None,
        scale: 1,
        disp,
        size,
        seg,
    }
}

/// Soma `base + index*scale + disp` (sem a base de segmento).
pub fn effective_address(mem: &MemOperand, regs: &emu_api::cpu::Registers) -> u32 {
    let mut addr = mem.disp as u32;
    if let Some(b) = mem.base {
        addr = addr.wrapping_add(gpr(regs, b));
    }
    if let Some(i) = mem.index {
        addr = addr.wrapping_add(gpr(regs, i).wrapping_mul(mem.scale as u32));
    }
    addr
}

/// Endereço efetivo já somando a base do segmento (FS→TEB, GS).
pub fn effective_address_seg(mem: &MemOperand, regs: &emu_api::cpu::Registers) -> u32 {
    let base = effective_address(mem, regs);
    match mem.seg {
        0x64 => base.wrapping_add(regs.fs_base),
        0x65 => base.wrapping_add(regs.gs_base),
        _ => base,
    }
}

/// Decodifica uma instrução a partir dos bytes fornecidos.
///
/// `bytes` deve conter de preferência 15 bytes a partir de `eip` (o máximo de
/// uma instrução x86); se menos, retorna `Truncated` quando necessário.
pub fn decode(bytes: &[u8], regs: &emu_api::cpu::Registers) -> Result<(Insn, u8), DecodeError> {
    let mut d = Decoder {
        b: bytes,
        pos: 0,
        op16: false,
        addr16: false,
        seg: 0,
        rep: 0,
    };
    // Prefixos.
    loop {
        match bytes.get(d.pos) {
            Some(0x66) => {
                d.op16 = true;
                d.pos += 1;
            }
            Some(0x67) => {
                d.addr16 = true;
                d.pos += 1;
            }
            Some(0xF0) => {
                d.pos += 1;
            }
            Some(0xF2) | Some(0xF3) => {
                d.rep = *bytes.get(d.pos).unwrap();
                d.pos += 1;
            }
            Some(0x2E) | Some(0x36) | Some(0x3E) | Some(0x26) | Some(0x64) | Some(0x65) => {
                d.seg = *bytes.get(d.pos).unwrap();
                d.pos += 1;
            }
            _ => break,
        }
    }

    let op = d.u8()?;
    let insn = match op {
        // add/sub/and/or/xor/cmp com imediato (grupo 1: 80/81/83)
        0x80 | 0x81 | 0x83 => {
            // Prefixo 0x66: operand-size 16.
            let size = if op == 0x80 {
                1
            } else if d.op16 {
                2
            } else {
                4
            };
            let m = d.u8()?;
            let sub = (m >> 3) & 7;
            let rm = decode_rm(&mut d, regs, m >> 6, m & 7, size)?;
            let imm = if op == 0x81 {
                Operand::Imm(d.imm()?, size)
            } else {
                Operand::Imm(d.i8()? as i32, size)
            };
            match sub {
                0 => Insn::Add { dst: rm, src: imm },
                1 => Insn::Or { dst: rm, src: imm },
                2 => Insn::Adc { dst: rm, src: imm },
                3 => Insn::Sbb { dst: rm, src: imm },
                4 => Insn::And { dst: rm, src: imm },
                5 => Insn::Sub { dst: rm, src: imm },
                6 => Insn::Xor { dst: rm, src: imm },
                7 => Insn::Cmp { dst: rm, src: imm },
                _ => unreachable!(),
            }
        }
        // test r/m32, imm32 (grupo 3 já cobre F7/0). Aqui: arith r/m32, r32
        // mov r/m32, imm32 (C7) tratado acima.
        // mov eax, moffs32 (A1) / mov moffs32, eax (A3) com prefixo de segmento
        0xA0 => {
            let off = d.i32()?;
            let m = mem_simple(off, 1, d.seg);
            Insn::Mov {
                dst: Operand::Reg8(0),
                src: Operand::Mem(m),
            }
        }
        0xA1 => {
            let off = d.i32()?;
            let m = mem_simple(off, if d.op16 { 2 } else { 4 }, d.seg);
            Insn::Mov {
                dst: d.reg(0, 4),
                src: Operand::Mem(m),
            }
        }
        0xA2 => {
            let off = d.i32()?;
            let m = mem_simple(off, 1, d.seg);
            Insn::Mov {
                dst: Operand::Mem(m),
                src: Operand::Reg8(0),
            }
        }
        0xA3 => {
            let off = d.i32()?;
            let m = mem_simple(off, if d.op16 { 2 } else { 4 }, d.seg);
            Insn::Mov {
                dst: Operand::Mem(m),
                src: d.reg(0, 4),
            }
        }
        // push/pop 16-bit (com prefixo 0x66)
        // instruções de string
        0xA4 => Insn::Movs(1, d.rep),
        0xA5 => Insn::Movs(if d.op16 { 2 } else { 4 }, d.rep),
        0xAA => Insn::Stos(1, d.rep),
        0xAB => Insn::Stos(if d.op16 { 2 } else { 4 }, d.rep),
        0xAC => Insn::Lods(1, d.rep),
        0xAD => Insn::Lods(if d.op16 { 2 } else { 4 }, d.rep),
        0xAE => Insn::Scas(1, d.rep),
        0xAF => Insn::Scas(if d.op16 { 2 } else { 4 }, d.rep),
        0xA6 => Insn::Cmps(1, d.rep),
        0xA7 => Insn::Cmps(if d.op16 { 2 } else { 4 }, d.rep),
        // instruções x87
        0xD8..=0xDF => decode_x87(op, &mut d, regs)?,
        // fxam / ... / cld (FC) / std (FD)
        0xFC => Insn::Cld,
        0xFD => Insn::Std,
        // nop / xchg eax, eax
        0x90 => Insn::Nop,
        // push r32
        0x50..=0x57 => Insn::Push(Operand::Reg32(op - 0x50)),
        // pop r32
        0x58..=0x5F => Insn::Pop(op - 0x58),
        // push imm32
        0x68 => Insn::Push(Operand::Imm(d.imm()?, 4)),
        // push imm8
        0x6A => Insn::Push(Operand::Imm(d.i8()? as i32, 4)),
        // imul r32, r/m32, imm32
        0x69 => {
            let m = d.u8()?;
            let rm = decode_rm(&mut d, regs, m >> 6, m & 7, 4)?;
            let imm = d.imm()?;
            Insn::Imul {
                dst: Some(d.reg((m >> 3) & 7, 4)),
                src: rm,
                imm: Some(imm),
            }
        }
        // imul r32, r/m32, imm8
        0x6B => {
            let m = d.u8()?;
            let rm = decode_rm(&mut d, regs, m >> 6, m & 7, 4)?;
            let imm = d.i8()? as i32;
            Insn::Imul {
                dst: Some(d.reg((m >> 3) & 7, 4)),
                src: rm,
                imm: Some(imm),
            }
        }
        // jcc rel8
        0x70..=0x7F => {
            let rel = d.i8()? as i32;
            Insn::Jcc {
                cond: Cond::from_code(op - 0x70),
                rel,
            }
        }
        // loopne/loope/loop rel8 (E0/E1/E2, ACHADO-001) e jecxz (E3)
        0xE0 | 0xE1 | 0xE2 => Insn::Loop {
            rel: d.i8()? as i32,
            kind: op - 0xE0,
            addr16: d.addr16,
        },
        0xE3 => Insn::Jecxz {
            rel: d.i8()? as i32,
            addr16: d.addr16,
        },
        // mov r/m8, r8
        0x88 => {
            let m = d.u8()?;
            let src = Operand::Reg8((m >> 3) & 7);
            let dst = decode_rm(&mut d, regs, m >> 6, m & 7, 1)?;
            Insn::Mov { dst, src }
        }
        // mov r/m32, r32
        0x89 => {
            let m = d.u8()?;
            let src = d.reg((m >> 3) & 7, 4);
            let dst = decode_rm(&mut d, regs, m >> 6, m & 7, 4)?;
            Insn::Mov { dst, src }
        }
        // mov r8, r/m8
        0x8A => {
            let m = d.u8()?;
            let dst = Operand::Reg8((m >> 3) & 7);
            let src = decode_rm(&mut d, regs, m >> 6, m & 7, 1)?;
            Insn::Mov { dst, src }
        }
        // mov r32, r/m32
        0x8B => {
            let m = d.u8()?;
            let dst = d.reg((m >> 3) & 7, 4);
            let src = decode_rm(&mut d, regs, m >> 6, m & 7, 4)?;
            Insn::Mov { dst, src }
        }
        // lea r32, m
        0x8D => {
            let m = d.u8()?;
            let dst = (m >> 3) & 7;
            if m >> 6 == 3 {
                return Err(DecodeError::Unknown);
            }
            let mem = match decode_rm(&mut d, regs, m >> 6, m & 7, 4)? {
                Operand::Mem(x) => x,
                _ => return Err(DecodeError::Unknown),
            };
            Insn::Lea { dst, mem }
        }
        // mov r/m32, imm32 (group 11 /0)
        0xC7 => {
            let m = d.u8()?;
            let size = if d.op16 { 2 } else { 4 };
            let rm = decode_rm(&mut d, regs, m >> 6, m & 7, size)?;
            if (m >> 3) & 7 != 0 {
                return Err(DecodeError::Unknown);
            }
            Insn::Mov {
                dst: rm,
                src: Operand::Imm(d.imm()?, size),
            }
        }
        // mov r/m8, imm8
        0xC6 => {
            let m = d.u8()?;
            let rm = decode_rm(&mut d, regs, m >> 6, m & 7, 1)?;
            if (m >> 3) & 7 != 0 {
                return Err(DecodeError::Unknown);
            }
            Insn::Mov {
                dst: rm,
                src: Operand::Imm(d.i8()? as i32, 1),
            }
        }
        // mov r8, imm8
        0xB0..=0xB7 => Insn::Mov {
            dst: Operand::Reg8(op - 0xB0),
            src: Operand::Imm(d.i8()? as i32, 1),
        },
        // mov r32, imm32
        0xB8..=0xBF => Insn::Mov {
            dst: d.reg(op - 0xB8, 4),
            src: Operand::Imm(d.imm()?, if d.op16 { 2 } else { 4 }),
        },
        // add/sub/and/or/xor/cmp: 8-bit forms
        0x00 | 0x08 | 0x10 | 0x18 | 0x20 | 0x28 | 0x30 | 0x38 => {
            let m = d.u8()?;
            let src = Operand::Reg8((m >> 3) & 7);
            let dst = decode_rm(&mut d, regs, m >> 6, m & 7, 1)?;
            arith_rm_r(op, dst, src)?
        }
        0x02 | 0x0A | 0x12 | 0x1A | 0x22 | 0x2A | 0x32 | 0x3A => {
            let m = d.u8()?;
            let dst = Operand::Reg8((m >> 3) & 7);
            let src = decode_rm(&mut d, regs, m >> 6, m & 7, 1)?;
            arith_r_rm(op, dst, src)?
        }
        // 8-bit al, imm8
        0x04 | 0x0C | 0x14 | 0x1C | 0x24 | 0x2C | 0x34 | 0x3C => {
            arith_r_imm(op, Operand::Reg8(0), Operand::Imm(d.i8()? as i32, 1))?
        }
        // arith r/m32, r32
        0x01 | 0x09 | 0x11 | 0x19 | 0x21 | 0x29 | 0x31 | 0x39 => {
            let m = d.u8()?;
            let src = d.reg((m >> 3) & 7, 4);
            let dst = decode_rm(&mut d, regs, m >> 6, m & 7, 4)?;
            arith_rm_r(op, dst, src)?
        }
        // arith r32, r/m32
        0x03 | 0x0B | 0x13 | 0x1B | 0x23 | 0x2B | 0x33 | 0x3B => {
            let m = d.u8()?;
            let dst = d.reg((m >> 3) & 7, 4);
            let src = decode_rm(&mut d, regs, m >> 6, m & 7, 4)?;
            arith_r_rm(op, dst, src)?
        }
        // arith eax, imm32
        0x05 | 0x0D | 0x15 | 0x1D | 0x25 | 0x2D | 0x35 | 0x3D => {
            let size = if d.op16 { 2 } else { 4 };
            arith_r_imm(op, d.reg(0, 4), Operand::Imm(d.imm()?, size))?
        }
        // inc/dec r32
        0x40..=0x47 => Insn::Inc(d.reg(op - 0x40, 4)),
        0x48..=0x4F => Insn::Dec(d.reg(op - 0x48, 4)),
        // test r/m32, r32
        0x85 => {
            let m = d.u8()?;
            let src = d.reg((m >> 3) & 7, 4);
            let dst = decode_rm(&mut d, regs, m >> 6, m & 7, 4)?;
            Insn::Test { dst, src }
        }
        // xchg r/m32, r32
        0x87 => {
            let m = d.u8()?;
            let b = d.reg((m >> 3) & 7, 4);
            let a = decode_rm(&mut d, regs, m >> 6, m & 7, 4)?;
            Insn::Xchg { a, b }
        }
        // xchg r/m8, r8
        0x86 => {
            let m = d.u8()?;
            let b = Operand::Reg8((m >> 3) & 7);
            let a = decode_rm(&mut d, regs, m >> 6, m & 7, 1)?;
            Insn::Xchg { a, b }
        }
        // test r/m8, r8
        0x84 => {
            let m = d.u8()?;
            let src = Operand::Reg8((m >> 3) & 7);
            let dst = decode_rm(&mut d, regs, m >> 6, m & 7, 1)?;
            Insn::Test { dst, src }
        }
        // test eax, imm32
        0xA9 => Insn::Test {
            dst: d.reg(0, 4),
            src: Operand::Imm(d.imm()?, if d.op16 { 2 } else { 4 }),
        },
        // test al, imm8
        0xA8 => Insn::Test {
            dst: Operand::Reg8(0),
            src: Operand::Imm(d.i8()? as i32, 1),
        },
        // grupo 3 (F6/F7)
        0xF6 | 0xF7 => {
            let size = if op == 0xF6 {
                1
            } else if d.op16 {
                2
            } else {
                4
            };
            let m = d.u8()?;
            let sub = (m >> 3) & 7;
            let rm = decode_rm(&mut d, regs, m >> 6, m & 7, size)?;
            match sub {
                0 => {
                    // test r/m8, imm8 (F6) usa imediato de 1 byte; F7 usa 4.
                    let imm = if size == 1 {
                        Operand::Imm(d.i8()? as i32, 1)
                    } else {
                        Operand::Imm(d.imm()?, size)
                    };
                    Insn::Test { dst: rm, src: imm }
                }
                2 => Insn::Not(rm),
                3 => Insn::Neg(rm),
                4 => Insn::Mul(rm),
                5 => Insn::Imul {
                    dst: None,
                    src: rm,
                    imm: None,
                },
                6 => Insn::Div(rm),
                7 => Insn::Idiv(rm),
                _ => return Err(DecodeError::Unknown),
            }
        }
        // grupo 1A (8F): pop r/m (só /0 é válido)
        0x8F => {
            let m = d.u8()?;
            let sub = (m >> 3) & 7;
            let size = if d.op16 { 2 } else { 4 };
            let rm = decode_rm(&mut d, regs, m >> 6, m & 7, size)?;
            match sub {
                0 => Insn::PopRm(rm),
                _ => return Err(DecodeError::Unknown),
            }
        }
        // grupo 4 (FE): inc/dec r/m8
        0xFE => {
            let m = d.u8()?;
            let sub = (m >> 3) & 7;
            let rm = decode_rm(&mut d, regs, m >> 6, m & 7, 1)?;
            match sub {
                0 => Insn::Inc(rm),
                1 => Insn::Dec(rm),
                _ => return Err(DecodeError::Unknown),
            }
        }
        // grupo 5 (FF)
        0xFF => {
            let m = d.u8()?;
            let sub = (m >> 3) & 7;
            let rm = decode_rm(&mut d, regs, m >> 6, m & 7, 4)?;
            match sub {
                0 => Insn::Inc(rm),
                1 => Insn::Dec(rm),
                2 => Insn::CallRm(rm),
                4 => Insn::JmpRm(rm),
                6 => Insn::Push(rm),
                _ => return Err(DecodeError::Unknown),
            }
        }
        // grupo 2 (C0/C1/D0-D3): deslocamentos
        0xC0 | 0xC1 => {
            let size = if op == 0xC0 {
                1
            } else if d.op16 {
                2
            } else {
                4
            };
            let m = d.u8()?;
            let sub = (m >> 3) & 7;
            let rm = decode_rm(&mut d, regs, m >> 6, m & 7, size)?;
            let cnt = ShiftCount::Imm(d.u8()?);
            shift_insn(sub, rm, cnt)?
        }
        0xD0 | 0xD1 => {
            let size = if op == 0xD0 {
                1
            } else if d.op16 {
                2
            } else {
                4
            };
            let m = d.u8()?;
            let sub = (m >> 3) & 7;
            let rm = decode_rm(&mut d, regs, m >> 6, m & 7, size)?;
            shift_insn(sub, rm, ShiftCount::One)?
        }
        0xD2 | 0xD3 => {
            let size = if op == 0xD2 {
                1
            } else if d.op16 {
                2
            } else {
                4
            };
            let m = d.u8()?;
            let sub = (m >> 3) & 7;
            let rm = decode_rm(&mut d, regs, m >> 6, m & 7, size)?;
            shift_insn(sub, rm, ShiftCount::Cl)?
        }
        // call rel32 / jmp rel32 / jmp rel8
        0xE8 => Insn::CallRel(d.imm()?),
        0xE9 => Insn::JmpRel(d.imm()?),
        0xEB => Insn::JmpRel(d.i8()? as i32),
        // ret
        0xC3 => Insn::Ret,
        0xC2 => Insn::RetImm(d.u16()?),
        // leave
        0xC9 => Insn::Leave,
        // pushfd/popfd
        0x9C => Insn::Pushf(if d.op16 { 2 } else { 4 }),
        0x9D => Insn::Popf(if d.op16 { 2 } else { 4 }),
        // pusha/popa (pushad/popad sem prefixo 0x66)
        0x60 => Insn::Pusha,
        0x61 => Insn::Popa,
        // fwait (trata como nop; a FPU é síncrona)
        0x9B => Insn::Fwait,
        // cwde (98) / cdq (99)
        0x98 => Insn::Cwde,
        0x99 => Insn::Cdq,
        // xlat (D7): AL = [DS:(E)BX + AL]. Usado pelo Madagascar em
        // tabelas de conversão (ex.: 0x55e2ad). Sem o prefixo 0x67 usa
        // EBX; o modelo de memória aqui é flat (base de DS = 0).
        0xD7 => Insn::Xlat,
        // enter imm16, imm8
        0xC8 => Insn::Enter(d.u16()?, d.u8()?),
        // sahf/lahf
        0x9E => Insn::Sahf,
        0x9F => Insn::Lahf,
        // int3 / int imm8
        0xCC => Insn::Int(3),
        0xCD => Insn::Int(d.u8()?),
        // hlt / ud2 (0F 0B tratado abaixo)
        0xF4 => Insn::Hlt,
        // xchg eax, r32 (91..97)
        0x91..=0x97 => Insn::Xchg {
            a: d.reg(0, 4),
            b: d.reg(op - 0x90, 4),
        },
        // 0F ...
        0x0F => {
            let op2 = d.u8()?;
            // SSE/SSE2 (quando o segundo byte indica).
            let p66 = d.op16;
            if let Some(sse) = decode_sse(op2, &mut d, regs, p66)? {
                return Ok((Insn::Sse(sse), d.pos as u8));
            }
            match op2 {
                // jcc rel32
                0x80..=0x8F => Insn::Jcc {
                    cond: Cond::from_code(op2 - 0x80),
                    rel: d.imm()?,
                },
                // setcc r/m8
                0x90..=0x9F => {
                    let m = d.u8()?;
                    let rm = decode_rm(&mut d, regs, m >> 6, m & 7, 1)?;
                    Insn::Setcc {
                        cond: Cond::from_code(op2 - 0x90),
                        dst: rm,
                    }
                }
                // cmovcc r32, r/m32
                0x40..=0x4F => {
                    let m = d.u8()?;
                    let dst = d.reg((m >> 3) & 7, 4);
                    let src = decode_rm(&mut d, regs, m >> 6, m & 7, 4)?;
                    Insn::Cmov {
                        cond: Cond::from_code(op2 - 0x40),
                        dst,
                        src,
                    }
                }
                // imul r32, r/m32
                0xAF => {
                    let m = d.u8()?;
                    let dst = d.reg((m >> 3) & 7, 4);
                    let src = decode_rm(&mut d, regs, m >> 6, m & 7, 4)?;
                    Insn::Imul {
                        dst: Some(dst),
                        src,
                        imm: None,
                    }
                }
                // movzx r32, r/m8
                0xB6 => {
                    let m = d.u8()?;
                    let dst = d.reg((m >> 3) & 7, 4);
                    let src = decode_rm(&mut d, regs, m >> 6, m & 7, 1)?;
                    Insn::Movzx { dst, src }
                }
                // movzx r32, r/m16
                0xB7 => {
                    let m = d.u8()?;
                    let dst = d.reg((m >> 3) & 7, 4);
                    let src = decode_rm(&mut d, regs, m >> 6, m & 7, 2)?;
                    Insn::Movzx { dst, src }
                }
                // movsx r32, r/m8
                0xBE => {
                    let m = d.u8()?;
                    let dst = d.reg((m >> 3) & 7, 4);
                    let src = decode_rm(&mut d, regs, m >> 6, m & 7, 1)?;
                    Insn::Movsx { dst, src }
                }
                // movsx r32, r/m16
                0xBF => {
                    let m = d.u8()?;
                    let dst = d.reg((m >> 3) & 7, 4);
                    let src = decode_rm(&mut d, regs, m >> 6, m & 7, 2)?;
                    Insn::Movsx { dst, src }
                }
                // cpuid / rdtsc / ud2
                0xA2 => Insn::Cpuid,
                0x31 => Insn::Rdtsc,
                0x0B => Insn::Ud2,
                // EMMS (0F 77)
                0x77 => Insn::Emms,
                // FEMMS (0F 0E): igual a EMMS neste modelo (libera os 8
                // registradores x87); sem ModRM.
                0x0E => Insn::Emms,
                // NOP longo (0F 1F /r): o padding de alinhamento dos PE
                // compilados com toolchains modernos (clang/gcc ≥~2020
                // emite `nopw %cs:0x0(...)`, `nopl` de até 9 bytes). É um
                // no-op com ModRM — decodifica o ModRM só para consumir
                // SIB/disp e acertar o tamanho da instrução.
                0x1F => {
                    let m = d.u8()?;
                    let _ = decode_rm(&mut d, regs, m >> 6, m & 7, 1)?;
                    Insn::Nop
                }
                // prefetch (0F 0D) e prefetchnta/t0/t1/t2 (0F 18): no-ops
                // (dica de cache; nunca falham, mesmo com endereço
                // inválido). Formas reservadas do 0F 0D são tratadas como
                // prefetch, como na AMD; mod=3 também é no-op. O ModRM é
                // decodificado só para consumir SIB/disp e acertar o
                // tamanho da instrução.
                0x0D | 0x18 => {
                    let m = d.u8()?;
                    let _ = decode_rm(&mut d, regs, m >> 6, m & 7, 1)?;
                    Insn::Sse(crate::sse::Sse::Prefetch)
                }
                // NOP multi-byte (0F 1F /0) e hint-NOPs reservados
                // (0F 19-1E), ACHADO-001: padding de alinhamento de
                // laço do MSVC 7+/ICL — executado a cada iteração.
                // Consome o ModRM/SIB/disp p/ acertar o tamanho e não
                // acessa memória (hint: nunca falha, mesmo com EA
                // inválido). Sem isto qualquer binário VC7+ morria em
                // Unimplemented/exit(3) num padding.
                0x19..=0x1F => {
                    let m = d.u8()?;
                    let _ = decode_rm(&mut d, regs, m >> 6, m & 7, 4)?;
                    Insn::Nop
                }
                // 3DNow! (0F 0F /r ib): ModRM + byte de sufixo.
                0x0F => {
                    let m = d.u8()?;
                    let dst = (m >> 3) & 7;
                    let (src, mem) = if m >> 6 == 3 {
                        (m & 7, None)
                    } else {
                        let mem = match decode_rm(&mut d, regs, m >> 6, m & 7, 8)? {
                            Operand::Mem(x) => x,
                            _ => return Err(DecodeError::Unknown),
                        };
                        (0, Some(mem))
                    };
                    let suffix = d.u8()?;
                    // Sufixos válidos (AMD 21928): 0C 0D 1C 1D 8A 8E 90 94
                    // 96 97 9A 9E A0 A4 A6 A7 AA AE B0 B4 B6 B7 BB BF.
                    if !matches!(
                        suffix,
                        0x0C | 0x0D
                            | 0x1C
                            | 0x1D
                            | 0x8A
                            | 0x8E
                            | 0x90
                            | 0x94
                            | 0x96
                            | 0x97
                            | 0x9A
                            | 0x9E
                            | 0xA0
                            | 0xA4
                            | 0xA6
                            | 0xA7
                            | 0xAA
                            | 0xAE
                            | 0xB0
                            | 0xB4
                            | 0xB6
                            | 0xB7
                            | 0xBB
                            | 0xBF
                    ) {
                        return Err(DecodeError::Unknown);
                    }
                    Insn::Sse(crate::sse::Sse::ThreeDNow {
                        dst,
                        src,
                        mem,
                        op: suffix,
                    })
                }
                // shld/shrd r/m, r, imm8 (0F A4/AC) ou CL (0F A5/AD)
                0xA4 | 0xA5 | 0xAC | 0xAD => {
                    let m = d.u8()?;
                    let size = if d.op16 { 2 } else { 4 };
                    let src = d.reg((m >> 3) & 7, size);
                    let dst = decode_rm(&mut d, regs, m >> 6, m & 7, size)?;
                    let count = if op2 == 0xA4 || op2 == 0xAC {
                        ShiftCount::Imm(d.u8()?)
                    } else {
                        ShiftCount::Cl
                    };
                    if op2 == 0xA4 || op2 == 0xA5 {
                        Insn::Shld { dst, src, count }
                    } else {
                        Insn::Shrd { dst, src, count }
                    }
                }
                // bt/bts/btr/btc r/m, r (0F A3/AB/B3/BB)
                0xA3 | 0xAB | 0xB3 | 0xBB => {
                    let m = d.u8()?;
                    let size = if d.op16 { 2 } else { 4 };
                    let src = d.reg((m >> 3) & 7, size);
                    let dst = decode_rm(&mut d, regs, m >> 6, m & 7, size)?;
                    let op = match op2 {
                        0xA3 => 0,
                        0xAB => 1,
                        0xB3 => 2,
                        _ => 3,
                    };
                    Insn::BitTest { dst, src, op }
                }
                // bt/bts/btr/btc r/m, imm8 (0F BA /4–/7; /0–/3 → #UD)
                0xBA => {
                    let m = d.u8()?;
                    let reg = (m >> 3) & 7;
                    if !(4..=7).contains(&reg) {
                        return Err(DecodeError::Unknown);
                    }
                    let size = if d.op16 { 2 } else { 4 };
                    let dst = decode_rm(&mut d, regs, m >> 6, m & 7, size)?;
                    Insn::BitTest {
                        dst,
                        src: Operand::Imm(d.u8()? as i32, 1),
                        op: reg - 4,
                    }
                }
                // bsf/bsr r, r/m (0F BC/BD)
                0xBC | 0xBD => {
                    let m = d.u8()?;
                    let size = if d.op16 { 2 } else { 4 };
                    let dst = d.reg((m >> 3) & 7, size);
                    let src = decode_rm(&mut d, regs, m >> 6, m & 7, size)?;
                    Insn::BitScan {
                        dst,
                        src,
                        reverse: op2 == 0xBD,
                    }
                }
                // cmpxchg r/m, r (0F B0/B1)
                0xB0 | 0xB1 => {
                    let m = d.u8()?;
                    let size = if op2 == 0xB0 {
                        1
                    } else if d.op16 {
                        2
                    } else {
                        4
                    };
                    let src = d.reg((m >> 3) & 7, size);
                    let dst = decode_rm(&mut d, regs, m >> 6, m & 7, size)?;
                    Insn::Cmpxchg { dst, src }
                }
                // xadd r/m, r (0F C0/C1)
                0xC0 | 0xC1 => {
                    let m = d.u8()?;
                    let size = if op2 == 0xC0 {
                        1
                    } else if d.op16 {
                        2
                    } else {
                        4
                    };
                    let src = d.reg((m >> 3) & 7, size);
                    let dst = decode_rm(&mut d, regs, m >> 6, m & 7, size)?;
                    Insn::Xadd { dst, src }
                }
                // cmpxchg8b m64 (0F C7 /1; só memória — mod=3 → #UD)
                0xC7 => {
                    let m = d.u8()?;
                    if (m >> 3) & 7 != 1 || m >> 6 == 3 {
                        return Err(DecodeError::Unknown);
                    }
                    let mem = match decode_rm(&mut d, regs, m >> 6, m & 7, 8)? {
                        Operand::Mem(x) => x,
                        _ => return Err(DecodeError::Unknown),
                    };
                    Insn::Cmpxchg8b { mem }
                }
                // bswap r32 (0F C8–CF; o prefixo 66 é ignorado — sempre
                // 32 bits)
                0xC8..=0xCF => Insn::Bswap(op2 - 0xC8),
                _ => return Err(DecodeError::Unknown),
            }
        }
        _ => return Err(DecodeError::Unknown),
    };
    Ok((insn, d.pos as u8))
}

fn arith_rm_r(op: u8, dst: Operand, src: Operand) -> Result<Insn, DecodeError> {
    Ok(match (op >> 3) & 7 {
        0 => Insn::Add { dst, src },
        1 => Insn::Or { dst, src },
        2 => Insn::Adc { dst, src },
        3 => Insn::Sbb { dst, src },
        4 => Insn::And { dst, src },
        5 => Insn::Sub { dst, src },
        6 => Insn::Xor { dst, src },
        7 => Insn::Cmp { dst, src },
        _ => return Err(DecodeError::Unknown),
    })
}

fn arith_r_rm(op: u8, dst: Operand, src: Operand) -> Result<Insn, DecodeError> {
    Ok(match (op >> 3) & 7 {
        0 => Insn::Add { dst, src },
        1 => Insn::Or { dst, src },
        2 => Insn::Adc { dst, src },
        3 => Insn::Sbb { dst, src },
        4 => Insn::And { dst, src },
        5 => Insn::Sub { dst, src },
        6 => Insn::Xor { dst, src },
        7 => Insn::Cmp { dst, src },
        _ => return Err(DecodeError::Unknown),
    })
}

fn arith_r_imm(op: u8, dst: Operand, imm: Operand) -> Result<Insn, DecodeError> {
    Ok(match (op >> 3) & 7 {
        0 => Insn::Add { dst, src: imm },
        1 => Insn::Or { dst, src: imm },
        2 => Insn::Adc { dst, src: imm },
        3 => Insn::Sbb { dst, src: imm },
        4 => Insn::And { dst, src: imm },
        5 => Insn::Sub { dst, src: imm },
        6 => Insn::Xor { dst, src: imm },
        7 => Insn::Cmp { dst, src: imm },
        _ => return Err(DecodeError::Unknown),
    })
}

fn shift_insn(sub: u8, dst: Operand, count: ShiftCount) -> Result<Insn, DecodeError> {
    Ok(match sub {
        4 => Insn::Shl { dst, count },
        5 => Insn::Shr { dst, count },
        7 => Insn::Sar { dst, count },
        0 => Insn::Rol { dst, count },
        1 => Insn::Ror { dst, count },
        _ => return Err(DecodeError::Unknown),
    })
}

/// Reexport conveniente.
pub use DecodeError as Error;

/// Decodifica apenas para consulta de tamanho (usado por testes).
pub fn insn_len(bytes: &[u8]) -> Result<u8, DecodeError> {
    let regs = emu_api::cpu::Registers::default();
    decode(bytes, &regs).map(|(_, len)| len)
}
