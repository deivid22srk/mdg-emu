//! Interpretador x86-32 (referência de corretude).

use crate::decode::{decode, effective_address_seg, Insn, MemOperand, Operand, ShiftCount};
use crate::flags::{set_add_sub_flags, set_logic_flags};

/// Lê o escalar f32 fonte (registrador ou m32) de uma operação
/// escalar SSE (`movss`/`addss`/`cmpss`/…).
fn f32_src(
    regs: &Registers,
    mem: &mut dyn GuestMemory,
    src: u8,
    m: &Option<crate::decode::MemOperand>,
) -> EmuResult<f32> {
    match m {
        Some(m) => {
            let addr = effective_address_seg(m, regs);
            Ok(f32::from_bits(mem.read_u32(addr)?))
        }
        None => Ok(f32::from_bits(regs.xmm[src as usize][0])),
    }
}

/// Lê o escalar f64 fonte (registrador ou m64).
fn f64_src(
    regs: &Registers,
    mem: &mut dyn GuestMemory,
    src: u8,
    m: &Option<crate::decode::MemOperand>,
) -> EmuResult<f64> {
    match m {
        Some(m) => {
            let addr = effective_address_seg(m, regs);
            let lo = mem.read_u32(addr)?;
            let hi = mem.read_u32(addr.wrapping_add(4))?;
            Ok(crate::sse::f64_of(lo, hi))
        }
        None => Ok(crate::sse::f64_of(
            regs.xmm[src as usize][0],
            regs.xmm[src as usize][1],
        )),
    }
}

/// Lê um valor x87 de memória conforme o tipo.
fn read_x87(
    mem: &mut dyn GuestMemory,
    regs: &Registers,
    m: &crate::decode::MemOperand,
    kind: crate::x87::X87MemKind,
) -> EmuResult<f64> {
    use crate::x87::X87MemKind::*;
    let addr = effective_address_seg(m, regs);
    Ok(match kind {
        F32 => f32::from_bits(mem.read_u32(addr)?) as f64,
        F64 => {
            let lo = mem.read_u32(addr)? as u64;
            let hi = mem.read_u32(addr + 4)? as u64;
            f64::from_bits(lo | (hi << 32))
        }
        I16 => mem.read_u16(addr)? as i16 as f64,
        I32 => mem.read_u32(addr)? as i32 as f64,
        I64 => {
            let lo = mem.read_u32(addr)? as u64;
            let hi = mem.read_u32(addr + 4)? as u64;
            ((lo | (hi << 32)) as i64) as f64
        }
    })
}

/// Escreve um valor x87 em memória.
fn write_x87(
    mem: &mut dyn GuestMemory,
    regs: &Registers,
    m: &crate::decode::MemOperand,
    kind: crate::x87::X87MemKind,
    v: f64,
    _integer: bool,
) -> EmuResult<()> {
    use crate::x87::X87MemKind::*;
    let addr = effective_address_seg(m, regs);
    match kind {
        F32 => mem.write_u32(addr, (v as f32).to_bits())?,
        F64 => {
            let bits = v.to_bits();
            mem.write_u32(addr, bits as u32)?;
            mem.write_u32(addr + 4, (bits >> 32) as u32)?;
        }
        I16 => {
            let i = v as i32;
            mem.write_u16(addr, i as u16)?;
        }
        I32 => {
            let i = v as i32;
            mem.write_u32(addr, i as u32)?;
        }
        I64 => {
            let i = v as i64 as u64;
            mem.write_u32(addr, i as u32)?;
            mem.write_u32(addr + 4, (i >> 32) as u32)?;
        }
    }
    Ok(())
}

/// Lê o XMM fonte (registrador ou memória) de uma operação binária SSE.
fn xmm_src(
    regs: &Registers,
    mem: &mut dyn GuestMemory,
    src: u8,
    m: &Option<crate::decode::MemOperand>,
) -> EmuResult<[u32; 4]> {
    match m {
        Some(m) => crate::sse::load128(mem, regs, m),
        None => Ok(regs.xmm[src as usize]),
    }
}

/// Fonte de operando MMX (64 bits): de `regs.mm[src]` (reg-reg) ou de
/// memória (8 bytes).
fn mm_src(
    regs: &Registers,
    mem: &mut dyn GuestMemory,
    src: u8,
    m: &Option<crate::decode::MemOperand>,
) -> EmuResult<u64> {
    match m {
        Some(m) => {
            let addr = crate::decode::effective_address_seg(m, regs);
            let lo = mem.read_u32(addr)? as u64;
            let hi = mem.read_u32(addr.wrapping_add(4))? as u64;
            Ok(lo | (hi << 32))
        }
        None => Ok(regs.mm[src as usize]),
    }
}

/// Aplica `st(0) op st(i)`, guarda `st(i) = r`, e desempilha.
fn store_pop_binary(fpu: &mut crate::x87::Fpu, op: crate::x87::BinOp, i: u8) {
    let r = crate::x87::Fpu::apply(op, fpu.st(0), fpu.st(i));
    fpu.set_st(i, r);
    fpu.pop();
}

/// Aplica `st(i) op st(0)`, guarda `st(i) = r`, e desempilha.
fn store_pop_binary_rev(fpu: &mut crate::x87::Fpu, op: crate::x87::BinOp, i: u8) {
    let r = crate::x87::Fpu::apply(op, fpu.st(i), fpu.st(0));
    fpu.set_st(i, r);
    fpu.pop();
}

/// Bits baixos do quociente para as flags do `fprem`/`fprem1` (0 quando o
/// quociente não cabe em `i64` — os bits seriam indefinidos no hardware).
fn prem_quotient_bits(q: f64) -> i64 {
    if q.is_finite() && q.abs() < 9.0e18 {
        q as i64
    } else {
        0
    }
}

fn set_flag(regs: &mut Registers, bit: EFlags, on: bool) {
    if on {
        regs.eflags |= bit.bits();
    } else {
        regs.eflags &= !bit.bits();
    }
}

/// Flags do `shld`/`shrd`: SF/ZF/PF do resultado, CF/OF calculados; o
/// AF é indefinido no manual e fica intacto.
fn set_shift_double_flags(regs: &mut Registers, r: u32, size: u8, cf: bool, of: bool) {
    let af = regs.eflags & EFlags::AF.bits();
    set_logic_flags(&mut regs.eflags, r, size);
    regs.eflags = (regs.eflags & !EFlags::AF.bits()) | af;
    set_flag(regs, EFlags::CF, cf);
    set_flag(regs, EFlags::OF, of);
}

fn mask(size: u8) -> u32 {
    match size {
        1 => 0xFF,
        2 => 0xFFFF,
        _ => 0xFFFF_FFFF,
    }
}
use emu_api::cpu::{CpuBackend, EFlags, Registers, StepResult};
use emu_api::memory::GuestMemory;
use emu_api::{Address, EmuError, EmuResult};

/// Frequência do TSC (`rdtsc`) em Hz. O TSC avança com o relógio de
/// parede (3 GHz), como o hardware real. No modo parede (Android) o
/// `timeGetTime` também é de parede, então a calibração que o jogo faz
/// (delta de rdtsc sobre um intervalo de `timeGetTime`) devolve
/// ~3 GHz; no headless determinístico o `timeGetTime` é virtual por
/// instrução e o rdtsc segue de parede (não-bit-exato por natureza).
const TSC_FREQ_HZ: u64 = 3_000_000_000;

/// Interpretador x86-32.
pub struct Interpreter {
    /// Habilita diagnóstico de instruções.
    pub trace: bool,
    /// Unidade de ponto flutuante x87.
    pub fpu: crate::x87::Fpu,
    /// Início do TSC (`rdtsc`): o contador avança a partir da criação
    /// do interpretador (início do processo).
    tsc_start: std::time::Instant,
    /// Base do TSC em ticks: `rdtsc` = base + decorrido×3 GHz. O
    /// savestate grava/restaura os ticks correntes nesta base — sem
    /// isto o load zerava o contador e qualquer delta que o guest
    /// guardou na memória (start de busy-wait/calibração) virava um
    /// salto enorme p/ trás, mudando a trajetória (Fase 5, rodada 2).
    tsc_base: u64,
}

impl Default for Interpreter {
    fn default() -> Self {
        Self {
            trace: false,
            fpu: crate::x87::Fpu::default(),
            tsc_start: std::time::Instant::now(),
            tsc_base: 0,
        }
    }
}

const STACK_SEGMENT: u16 = 0x23;

impl Interpreter {
    /// Cria o interpretador.
    pub fn new() -> Self {
        Self::default()
    }

    /// Ticks correntes do TSC (`rdtsc`).
    pub fn tsc_ticks(&self) -> u64 {
        self.tsc_base.wrapping_add(
            (self.tsc_start.elapsed().as_nanos() * TSC_FREQ_HZ as u128 / 1_000_000_000) as u64,
        )
    }

    /// Restaura o TSC p/ `ticks` (savestate): o contador continua do
    /// valor do save — o tempo de parede entre save e load não entra,
    /// e nenhum delta guardado pelo guest salta.
    pub fn set_tsc_ticks(&mut self, ticks: u64) {
        self.tsc_base = ticks;
        self.tsc_start = std::time::Instant::now();
    }

    /// Reancora o TSC no instante atual preservando os ticks
    /// (resume de pausa longa sem savestate).
    pub fn reset_tsc(&mut self) {
        let now = self.tsc_ticks();
        self.set_tsc_ticks(now);
    }

    /// Lista de registradores de 8 bits (ordem de codificação com mod/rm).
    fn reg8_get(regs: &Registers, idx: u8) -> u32 {
        match idx {
            0 => regs.eax & 0xFF,
            1 => regs.ecx & 0xFF,
            2 => regs.edx & 0xFF,
            3 => regs.ebx & 0xFF,
            4 => (regs.eax >> 8) & 0xFF,
            5 => (regs.ecx >> 8) & 0xFF,
            6 => (regs.edx >> 8) & 0xFF,
            _ => (regs.ebx >> 8) & 0xFF,
        }
    }

    fn reg8_set(regs: &mut Registers, idx: u8, v: u32) {
        let v = v & 0xFF;
        match idx {
            0 => regs.eax = (regs.eax & !0xFF) | v,
            1 => regs.ecx = (regs.ecx & !0xFF) | v,
            2 => regs.edx = (regs.edx & !0xFF) | v,
            3 => regs.ebx = (regs.ebx & !0xFF) | v,
            4 => regs.eax = (regs.eax & !0xFF00) | (v << 8),
            5 => regs.ecx = (regs.ecx & !0xFF00) | (v << 8),
            6 => regs.edx = (regs.edx & !0xFF00) | (v << 8),
            _ => regs.ebx = (regs.ebx & !0xFF00) | (v << 8),
        }
    }

    fn gpr_get(regs: &Registers, idx: u8) -> u32 {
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

    fn gpr_set(regs: &mut Registers, idx: u8, v: u32) {
        match idx {
            0 => regs.eax = v,
            1 => regs.ecx = v,
            2 => regs.edx = v,
            3 => regs.ebx = v,
            4 => regs.esp = v,
            5 => regs.ebp = v,
            6 => regs.esi = v,
            _ => regs.edi = v,
        }
    }

    fn push32(mem: &mut dyn GuestMemory, regs: &mut Registers, v: u32) -> EmuResult<()> {
        regs.esp = regs.esp.wrapping_sub(4);
        mem.write_u32(regs.esp, v)
    }

    fn pop32(mem: &mut dyn GuestMemory, regs: &mut Registers) -> EmuResult<u32> {
        let v = mem.read_u32(regs.esp)?;
        regs.esp = regs.esp.wrapping_add(4);
        Ok(v)
    }

    fn read_op(
        op: &Operand,
        size: u8,
        mem: &mut dyn GuestMemory,
        regs: &Registers,
    ) -> EmuResult<u32> {
        match op {
            Operand::Reg32(i) => Ok(Self::gpr_get(regs, *i)),
            Operand::Reg16(i) => Ok(Self::gpr_get(regs, *i) & 0xFFFF),
            Operand::Reg8(i) => Ok(Self::reg8_get(regs, *i)),
            Operand::Imm(v, _) => Ok(*v as u32),
            Operand::Mem(m) => {
                let addr = effective_address_seg(m, regs);
                match size {
                    1 => mem.read_u8(addr).map(u32::from),
                    2 => mem.read_u16(addr).map(u32::from),
                    _ => mem.read_u32(addr),
                }
            }
        }
    }

    fn write_op(
        op: &Operand,
        size: u8,
        v: u32,
        mem: &mut dyn GuestMemory,
        regs: &mut Registers,
    ) -> EmuResult<()> {
        match op {
            Operand::Reg32(i) => {
                Self::gpr_set(regs, *i, v);
                Ok(())
            }
            Operand::Reg16(i) => {
                let cur = Self::gpr_get(regs, *i);
                Self::gpr_set(regs, *i, (cur & 0xFFFF_0000) | (v & 0xFFFF));
                Ok(())
            }
            Operand::Reg8(i) => {
                Self::reg8_set(regs, *i, v);
                Ok(())
            }
            Operand::Imm(..) => Err(EmuError::Internal("escrita em imediato".into())),
            Operand::Mem(m) => {
                let addr = effective_address_seg(m, regs);
                match size {
                    1 => mem.write_u8(addr, v as u8),
                    2 => mem.write_u16(addr, v as u16),
                    _ => mem.write_u32(addr, v),
                }
            }
        }
    }

    /// Executa uma instrução já decodificada.
    fn exec(
        &mut self,
        insn: Insn,
        regs: &mut Registers,
        mem: &mut dyn GuestMemory,
    ) -> EmuResult<StepResult> {
        let next_eip_after = regs.eip; // já foi avançado pelo chamador
        match insn {
            Insn::Nop => {}
            Insn::Emms => {
                // Esvazia o estado MMX: todos os 8 regs x87 ficam vazios.
                for i in 0..8u8 {
                    self.fpu.free(i);
                }
            }
            Insn::Shld { dst, src, count } | Insn::Shrd { dst, src, count } => {
                let size = operand_size(&dst).max(operand_size(&src));
                let bits = size as u32 * 8;
                let c = match count {
                    ShiftCount::One => 1,
                    ShiftCount::Imm(n) => n as u32,
                    ShiftCount::Cl => regs.ecx & 0xFF,
                };
                // A contagem é mascarada em 5 bits (o MSVC gera `shld`
                // com contagem em CL já mascarada; o SDM mascara em 5
                // bits para 32 bits e em 5 bits para 16 bits).
                let n = c & 31;
                if n == 0 || n > bits {
                    // Contagem 0: nada muda, nem as flags. Contagem >
                    // largura (só possível em 16 bits): o resultado é
                    // indefinido no manual — deixamos destino e flags
                    // intactos (documentado).
                } else {
                    let a = Self::read_op(&dst, size, mem, regs)?;
                    let b = Self::read_op(&src, size, mem, regs)?;
                    let mask = mask(size);
                    let is_shld = matches!(insn, Insn::Shld { .. });
                    let (r, cf) = if is_shld {
                        let r = ((a << n) | (b >> (bits - n))) & mask;
                        (r, (a >> (bits - n)) & 1 != 0)
                    } else {
                        let r = ((a >> n) | (b << (bits - n))) & mask;
                        (r, (a >> (n - 1)) & 1 != 0)
                    };
                    // OF = MSB(resultado) XOR MSB(destino original),
                    // definido só para n == 1; para n > 1 é indefinido —
                    // usamos a mesma fórmula (documentado).
                    let of = ((r ^ a) >> (bits - 1)) & 1 != 0;
                    set_shift_double_flags(regs, r, size, cf, of);
                    Self::write_op(&dst, size, r, mem, regs)?;
                }
            }
            Insn::BitTest { dst, src, op } => {
                // Índice de bit (i32, com sinal — pode ser negativo).
                let bit: i32 = match src {
                    Operand::Imm(v, _) => v,
                    _ => Self::read_op(&src, operand_size(&src), mem, regs)? as i32,
                };
                match dst {
                    Operand::Mem(m) => {
                        // O índice seleciona o byte: addr + (bit div 8,
                        // aritmético); o tamanho do operando não mascara
                        // o índice para memória.
                        let byte_off = bit.div_euclid(8);
                        let bit_in_byte = bit.rem_euclid(8) as u32;
                        let addr = effective_address_seg(&m, regs).wrapping_add(byte_off as u32);
                        let byte = mem.read_u8(addr)?;
                        set_flag(regs, EFlags::CF, (byte >> bit_in_byte) & 1 != 0);
                        match op {
                            1 => mem.write_u8(addr, byte | (1 << bit_in_byte))?,
                            2 => mem.write_u8(addr, byte & !(1 << bit_in_byte))?,
                            3 => mem.write_u8(addr, byte ^ (1 << bit_in_byte))?,
                            _ => {}
                        }
                    }
                    _ => {
                        let size = operand_size(&dst);
                        let bits = size as u32 * 8;
                        let idx = (bit as u32) & (bits - 1);
                        let v = Self::read_op(&dst, size, mem, regs)?;
                        set_flag(regs, EFlags::CF, (v >> idx) & 1 != 0);
                        match op {
                            1 => Self::write_op(&dst, size, v | (1 << idx), mem, regs)?,
                            2 => Self::write_op(&dst, size, v & !(1 << idx), mem, regs)?,
                            3 => Self::write_op(&dst, size, v ^ (1 << idx), mem, regs)?,
                            _ => {}
                        }
                    }
                }
                // Só o CF é afetado; as demais flags ficam intactas.
            }
            Insn::BitScan { dst, src, reverse } => {
                let size = operand_size(&dst).max(operand_size(&src));
                let v = Self::read_op(&src, size, mem, regs)? & mask(size);
                if v == 0 {
                    // ZF = 1; destino indefinido no manual — deixamos
                    // intacto (documentado).
                    set_flag(regs, EFlags::ZF, true);
                } else {
                    set_flag(regs, EFlags::ZF, false);
                    let idx = if reverse {
                        31 - v.leading_zeros()
                    } else {
                        v.trailing_zeros()
                    };
                    Self::write_op(&dst, size, idx, mem, regs)?;
                }
            }
            Insn::Cmpxchg { dst, src } => {
                let size = operand_size(&dst).max(operand_size(&src));
                let acc = match size {
                    1 => regs.eax & 0xFF,
                    2 => regs.eax & 0xFFFF,
                    _ => regs.eax,
                };
                let v = Self::read_op(&dst, size, mem, regs)?;
                let b = Self::read_op(&src, size, mem, regs)?;
                // Flags como CMP (dst - acumulador); ZF=1 iff igual.
                let raw = v.wrapping_sub(acc);
                set_add_sub_flags(&mut regs.eflags, v, acc, raw, size, true);
                if v == acc {
                    Self::write_op(&dst, size, b, mem, regs)?;
                } else {
                    // AL/AX/EAX = destino.
                    match size {
                        1 => regs.eax = (regs.eax & !0xFF) | v,
                        2 => regs.eax = (regs.eax & !0xFFFF) | v,
                        _ => regs.eax = v,
                    }
                }
            }
            Insn::Xadd { dst, src } => {
                let size = operand_size(&dst).max(operand_size(&src));
                let a = Self::read_op(&dst, size, mem, regs)?;
                let b = Self::read_op(&src, size, mem, regs)?;
                let raw = a.wrapping_add(b);
                let r = set_add_sub_flags(&mut regs.eflags, a, b, raw, size, false);
                // Escreve a fonte ANTES do destino: se dst == src (mesmo
                // registrador), o destino termina com a soma (o manual
                // escreve DEST por último: TEMP ← DEST+SRC; SRC ← DEST;
                // DEST ← TEMP).
                Self::write_op(&src, size, a, mem, regs)?;
                Self::write_op(&dst, size, r, mem, regs)?;
            }
            Insn::Cmpxchg8b { mem: m } => {
                let addr = effective_address_seg(&m, regs);
                let lo = mem.read_u32(addr)? as u64;
                let hi = mem.read_u32(addr.wrapping_add(4))? as u64;
                let cur = lo | (hi << 32);
                let acc = (regs.eax as u64) | ((regs.edx as u64) << 32);
                if cur == acc {
                    set_flag(regs, EFlags::ZF, true);
                    mem.write_u32(addr, regs.ebx)?;
                    mem.write_u32(addr.wrapping_add(4), regs.ecx)?;
                } else {
                    set_flag(regs, EFlags::ZF, false);
                    regs.eax = lo as u32;
                    regs.edx = hi as u32;
                }
                // Só o ZF é afetado.
            }
            Insn::Bswap(r) => {
                let v = Self::gpr_get(regs, r);
                Self::gpr_set(regs, r, v.swap_bytes());
                // Não afeta flags.
            }
            Insn::Mov { dst, src } => {
                let size = operand_size(&dst).min(operand_size(&src));
                let v = Self::read_op(&src, size, mem, regs)?;
                Self::write_op(&dst, size, v, mem, regs)?;
            }
            Insn::Lea { dst, mem } => {
                let addr = effective_address_seg(&mem, regs);
                Self::gpr_set(regs, dst, addr);
            }
            Insn::Push(op) => {
                let v = Self::read_op(&op, operand_size(&op), mem, regs)?;
                Self::push32(mem, regs, v)?;
            }
            Insn::Pop(i) => {
                let v = Self::pop32(mem, regs)?;
                Self::gpr_set(regs, i, v);
            }
            Insn::PopRm(op) => {
                // `pop r/m`: lê o topo (e avança ESP) ANTES de computar
                // o endereço de destino — é o que o teardown SEH do
                // Delphi espera (`pop fs:[0]` restaura a cadeia toda).
                let v = Self::pop32(mem, regs)?;
                let size = operand_size(&op);
                Self::write_op(&op, size, v, mem, regs)?;
            }
            Insn::Add { dst, src } | Insn::Sub { dst, src } | Insn::Cmp { dst, src } => {
                let size = operand_size(&dst).max(operand_size(&src));
                let a = Self::read_op(&dst, size, mem, regs)?;
                let b = Self::read_op(&src, size, mem, regs)?;
                let sub = matches!(insn, Insn::Sub { .. } | Insn::Cmp { .. });
                let raw = if sub {
                    a.wrapping_sub(b)
                } else {
                    a.wrapping_add(b)
                };
                let r = set_add_sub_flags(&mut regs.eflags, a, b, raw, size, sub);
                if !matches!(insn, Insn::Cmp { .. }) {
                    Self::write_op(&dst, size, r, mem, regs)?;
                }
            }
            Insn::Adc { dst, src } | Insn::Sbb { dst, src } => {
                let size = operand_size(&dst).max(operand_size(&src));
                let a = Self::read_op(&dst, size, mem, regs)?;
                let b = Self::read_op(&src, size, mem, regs)?;
                let carry = u32::from(regs.eflags & EFlags::CF.bits() != 0);
                let sub = matches!(insn, Insn::Sbb { .. });
                let (raw, b_eff) = if sub {
                    (a.wrapping_sub(b).wrapping_sub(carry), b.wrapping_add(carry))
                } else {
                    (a.wrapping_add(b).wrapping_add(carry), b.wrapping_add(carry))
                };
                let r = set_add_sub_flags(&mut regs.eflags, a, b_eff, raw, size, sub);
                Self::write_op(&dst, size, r, mem, regs)?;
            }
            Insn::And { dst, src } | Insn::Or { dst, src } | Insn::Xor { dst, src } => {
                let size = operand_size(&dst).max(operand_size(&src));
                let a = Self::read_op(&dst, size, mem, regs)?;
                let b = Self::read_op(&src, size, mem, regs)?;
                let raw = match insn {
                    Insn::And { .. } => a & b,
                    Insn::Or { .. } => a | b,
                    _ => a ^ b,
                };
                let r = set_logic_flags(&mut regs.eflags, raw, size);
                Self::write_op(&dst, size, r, mem, regs)?;
            }
            Insn::Test { dst, src } => {
                let size = operand_size(&dst).max(operand_size(&src));
                let a = Self::read_op(&dst, size, mem, regs)?;
                let b = Self::read_op(&src, size, mem, regs)?;
                set_logic_flags(&mut regs.eflags, a & b, size);
            }
            Insn::Inc(op) | Insn::Dec(op) => {
                let size = operand_size(&op);
                let a = Self::read_op(&op, size, mem, regs)?;
                let inc = matches!(insn, Insn::Inc(_));
                // inc/dec não alteram CF.
                let cf = regs.eflags & EFlags::CF.bits();
                let raw = if inc {
                    a.wrapping_add(1)
                } else {
                    a.wrapping_sub(1)
                };
                let r = set_add_sub_flags(&mut regs.eflags, a, 1, raw, size, !inc);
                regs.eflags = (regs.eflags & !EFlags::CF.bits()) | cf;
                Self::write_op(&op, size, r, mem, regs)?;
            }
            Insn::Neg(op) => {
                let size = operand_size(&op);
                let a = Self::read_op(&op, size, mem, regs)?;
                let r = set_add_sub_flags(&mut regs.eflags, 0, a, 0u32.wrapping_sub(a), size, true);
                Self::write_op(&op, size, r, mem, regs)?;
            }
            Insn::Not(op) => {
                let size = operand_size(&op);
                let a = Self::read_op(&op, size, mem, regs)?;
                Self::write_op(&op, size, !a, mem, regs)?;
            }
            Insn::Xchg { a, b } => {
                let size = operand_size(&a).max(operand_size(&b));
                let va = Self::read_op(&a, size, mem, regs)?;
                let vb = Self::read_op(&b, size, mem, regs)?;
                Self::write_op(&a, size, vb, mem, regs)?;
                Self::write_op(&b, size, va, mem, regs)?;
            }
            Insn::Xlat => {
                // `xlat`: AL = [DS:(E)BX + AL]. Modelo flat (DS base 0);
                // sem prefixo 0x67 usa EBX. Não mexe em flags.
                let addr = regs.ebx.wrapping_add(regs.eax & 0xFF);
                let v = mem.read_u8(addr)?;
                regs.eax = (regs.eax & 0xFFFF_FF00) | (v as u32);
            }
            Insn::Imul { dst, src, imm } => {
                // As formas de 2/3 operandos (0x69/0x6B/0x0F AF) são sempre
                // 32 bits; a forma de 1 operando (F6/F7 /5) depende do
                // tamanho do src.
                let size = if dst.is_some() {
                    4u8
                } else {
                    operand_size(&src)
                };
                let b = Self::read_op(&src, size, mem, regs)?;
                if let Some(imm) = imm {
                    let a = if let Some(d) = dst {
                        // forma r, r/m, imm: lê o r/m como primeiro operando
                        let _ = d;
                        b
                    } else {
                        regs.eax
                    };
                    let (prod, ovf) = mul_overflow(a as i32 as i64, imm as i64);
                    if let Some(d) = dst {
                        Self::write_op(&d, size, prod as u32, mem, regs)?;
                        Self::set_of_cf(regs, ovf);
                    }
                } else if let Some(d) = dst {
                    let a = Self::read_op(&d, size, mem, regs)?;
                    let prod = (a as i32 as i64) * (b as i32 as i64);
                    Self::write_op(&d, size, prod as u32, mem, regs)?;
                    Self::set_of_cf(regs, prod != (prod as i32 as i64));
                } else {
                    // imul r/m (1 operando): o destino depende do tamanho.
                    // size 1: AX = AL * r/m8 (com sinal); EDX intocado.
                    // size 2: DX:AX = AX * r/m16 (com sinal).
                    // size 4: EDX:EAX = EAX * r/m32 (com sinal).
                    // Antes o código sempre fazia a forma 32 bits (lia 4
                    // bytes e zerava EDX), o que quebrava `imul %dl` e
                    // fazia o Antz falhar no parse do IHDR do PNG
                    // ("Invalid bit depth in IHDR").
                    match size {
                        1 => {
                            let prod = (regs.eax as i8 as i16) * (b as i8 as i16);
                            regs.eax = (regs.eax & 0xFFFF_0000) | (prod as u16 as u32);
                            Self::set_of_cf(regs, prod != (prod as i8 as i16));
                        }
                        2 => {
                            let prod = (regs.eax as i16 as i32) * (b as i16 as i32);
                            regs.eax = (regs.eax & 0xFFFF_0000) | (prod as u16 as u32);
                            regs.edx = (regs.edx & 0xFFFF_0000) | ((prod >> 16) as u16 as u32);
                            Self::set_of_cf(regs, prod != (prod as i16 as i32));
                        }
                        _ => {
                            let prod = (regs.eax as i32 as i64) * (b as i32 as i64);
                            regs.eax = prod as u32;
                            regs.edx = (prod >> 32) as u32;
                            Self::set_of_cf(regs, prod != (prod as i32 as i64));
                        }
                    }
                }
            }
            Insn::Mul(op) => {
                let size = operand_size(&op);
                let b = Self::read_op(&op, size, mem, regs)?;
                if size == 1 {
                    // MUL r/m8: AX = AL * r/m8 (sem sinal); o produto tem
                    // 16 bits e ocupa AX inteiro (antes só AL era escrito
                    // e AH ficava com o valor antigo).
                    let prod = (regs.eax & 0xFF) * (b & 0xFF);
                    regs.eax = (regs.eax & 0xFFFF_0000) | (prod & 0xFFFF);
                    Self::set_of_cf(regs, prod > 0xFF);
                } else if size == 2 {
                    // MUL r/m16: DX:AX = AX * r/m16 (sem sinal).
                    let prod = (regs.eax & 0xFFFF) * (b & 0xFFFF);
                    regs.eax = (regs.eax & 0xFFFF_0000) | (prod & 0xFFFF);
                    regs.edx = (regs.edx & 0xFFFF_0000) | ((prod >> 16) & 0xFFFF);
                    Self::set_of_cf(regs, prod > 0xFFFF);
                } else {
                    let prod = (regs.eax as u64) * (b as u64);
                    regs.eax = prod as u32;
                    regs.edx = (prod >> 32) as u32;
                    Self::set_of_cf(regs, prod > 0xFFFF_FFFF);
                }
            }
            // ACHADO-002: DIV/IDIV nos três tamanhos com a semântica do
            // SDM — r/m8: AX -> AL/AH; r/m16: DX:AX -> AX/DX; r/m32:
            // EDX:EAX -> EAX/EDX. Divisor zero levanta #DE com
            // EXCEPTION_INT_DIVIDE_BY_ZERO (0xC0000094); quociente que
            // não cabe no destino levanta #DE com
            // EXCEPTION_INT_OVERFLOW (0xC0000095) — antes o 16-bit caía
            // no caminho 32-bit (corrompendo os bits altos), o 8-bit
            // lia EAX inteiro e escrevia o resto em DL, o overflow
            // truncava em silêncio e `i64::MIN / -1` panicava o
            // processo (com panic=abort, abort do app).
            Insn::Div(op) => {
                let size = operand_size(&op);
                let b = Self::read_op(&op, size, mem, regs)?;
                let raise = |code: u32| {
                    Ok(StepResult::Raise(emu_api::cpu::Exception {
                        code,
                        address: 0,
                        faulting_eip: regs.eip,
                    }))
                };
                if b == 0 {
                    return raise(0xC000_0094);
                }
                match size {
                    1 => {
                        let dividend = regs.eax & 0xFFFF;
                        let (q, r) = (dividend / b, dividend % b);
                        if q > 0xFF {
                            return raise(0xC000_0095);
                        }
                        regs.eax = (regs.eax & 0xFFFF_0000) | (r << 8) | q;
                    }
                    2 => {
                        let dividend = ((regs.edx & 0xFFFF) << 16) | (regs.eax & 0xFFFF);
                        let (q, r) = (dividend / b, dividend % b);
                        if q > 0xFFFF {
                            return raise(0xC000_0095);
                        }
                        regs.eax = (regs.eax & 0xFFFF_0000) | q;
                        regs.edx = (regs.edx & 0xFFFF_0000) | r;
                    }
                    _ => {
                        let dividend = ((regs.edx as u64) << 32) | regs.eax as u64;
                        let (q, r) = (dividend / b as u64, dividend % b as u64);
                        if q > 0xFFFF_FFFF {
                            return raise(0xC000_0095);
                        }
                        regs.eax = q as u32;
                        regs.edx = r as u32;
                    }
                }
            }
            Insn::Idiv(op) => {
                let size = operand_size(&op);
                let raw = Self::read_op(&op, size, mem, regs)?;
                let raise = |code: u32| {
                    Ok(StepResult::Raise(emu_api::cpu::Exception {
                        code,
                        address: 0,
                        faulting_eip: regs.eip,
                    }))
                };
                // Divisor sinal-estendido da largura do operando (antes
                // o r/m8 era zero-estendido: divisor negativo virava
                // positivo grande).
                let divisor: i64 = match size {
                    1 => raw as u8 as i8 as i64,
                    2 => raw as u16 as i16 as i64,
                    _ => raw as i32 as i64,
                };
                if divisor == 0 {
                    return raise(0xC000_0094);
                }
                match size {
                    1 => {
                        let dividend = regs.eax as u16 as i16 as i64;
                        let (q, r) = (dividend / divisor, dividend % divisor);
                        if !(-0x80..=0x7F).contains(&q) {
                            return raise(0xC000_0095);
                        }
                        regs.eax = (regs.eax & 0xFFFF_0000)
                            | (((r as u32) & 0xFF) << 8)
                            | ((q as u32) & 0xFF);
                    }
                    2 => {
                        let dividend =
                            (((regs.edx & 0xFFFF) << 16) | (regs.eax & 0xFFFF)) as i32 as i64;
                        let (q, r) = (dividend / divisor, dividend % divisor);
                        if !(-0x8000..=0x7FFF).contains(&q) {
                            return raise(0xC000_0095);
                        }
                        regs.eax = (regs.eax & 0xFFFF_0000) | ((q as u32) & 0xFFFF);
                        regs.edx = (regs.edx & 0xFFFF_0000) | ((r as u32) & 0xFFFF);
                    }
                    _ => {
                        let dividend = (((regs.edx as u64) << 32) | regs.eax as u64) as i64;
                        // checked_div: i64::MIN / -1 é overflow de
                        // divisão no Rust (panic incondicional) e #DE no
                        // hardware — nunca dividir direto.
                        let Some(q) = dividend.checked_div(divisor) else {
                            return raise(0xC000_0095);
                        };
                        if !(-0x8000_0000..=0x7FFF_FFFF).contains(&q) {
                            return raise(0xC000_0095);
                        }
                        regs.eax = q as u32;
                        regs.edx = (dividend % divisor) as u32;
                    }
                }
            }
            Insn::Shl { dst, count }
            | Insn::Shr { dst, count }
            | Insn::Sar { dst, count }
            | Insn::Rol { dst, count }
            | Insn::Ror { dst, count } => {
                let size = operand_size(&dst);
                let bits = size as u32 * 8;
                let c = match count {
                    ShiftCount::One => 1,
                    ShiftCount::Imm(n) => n as u32,
                    ShiftCount::Cl => regs.ecx & 0xFF,
                };
                let mask = if size == 4 {
                    u32::MAX
                } else {
                    (1u32 << bits) - 1
                };
                let a = Self::read_op(&dst, size, mem, regs)? & mask;
                // O hardware x86 **mascara a contagem em 5 bits** (`& 31`) para
                // qualquer largura. Com contagem efetiva 0, nada muda (nem valor
                // nem flags). Isso evita o pânico de `shift >= 32`.
                let n = c & 31;
                let change_flags = n != 0;
                let (r, cf, of) = match insn {
                    Insn::Shl { .. } => {
                        let r = if n == 0 { a } else { (a << n) & mask };
                        // `CF` = **último bit deslocado para fora** = bit
                        // `(largura - n)` do valor original. Para 8/16 bits com
                        // `n > largura` fica falso (sem estourar o shift).
                        let cf = n != 0 && n <= bits && (a >> (bits - n)) & 1 != 0;
                        (r, cf, ((r >> (bits - 1)) & 1) != (cf as u32))
                    }
                    Insn::Shr { .. } => {
                        let r = if n == 0 { a } else { (a >> n) & mask };
                        // `CF` = último bit deslocado para fora = bit `n-1`.
                        let cf = n != 0 && (a >> (n - 1)) & 1 != 0;
                        (r, cf, (a >> (bits - 1)) & 1 != 0)
                    }
                    Insn::Sar { .. } => {
                        let sv = sign_extend(a, size);
                        let r = if n == 0 { sv } else { sv >> n };
                        let cf = n != 0 && ((a >> (n - 1)) & 1) != 0;
                        (r as u32 & mask, cf, false)
                    }
                    Insn::Rol { .. } => {
                        // cnt == 0 com c != 0 (cl=32/64, imm=32):
                        // resultado = operando. Sem isto, `a >> 32`
                        // panica (shift-overflow) — rodada 2 da Fase 4.
                        let cnt = c % bits;
                        let r = if cnt == 0 {
                            a
                        } else {
                            ((a << cnt) | (a >> (bits - cnt))) & mask
                        };
                        (r, (r & 1) != 0, false)
                    }
                    _ => {
                        let cnt = c % bits;
                        let r = if cnt == 0 {
                            a
                        } else {
                            ((a >> cnt) | (a << (bits - cnt))) & mask
                        };
                        (r, (r >> (bits - 1)) & 1 != 0, false)
                    }
                };
                if change_flags {
                    set_logic_flags(&mut regs.eflags, r, size);
                    set_cf(&mut regs.eflags, cf);
                    if !matches!(insn, Insn::Rol { .. } | Insn::Ror { .. }) {
                        set_of(&mut regs.eflags, of);
                    }
                }
                Self::write_op(&dst, size, r, mem, regs)?;
            }
            Insn::CallRel(rel) => {
                Self::push32(mem, regs, next_eip_after)?;
                regs.eip = (next_eip_after as i32).wrapping_add(rel) as u32;
            }
            Insn::CallRm(op) => {
                let target = Self::read_op(&op, 4, mem, regs)?;
                Self::push32(mem, regs, next_eip_after)?;
                regs.eip = target;
            }
            Insn::JmpRel(rel) => {
                regs.eip = (next_eip_after as i32).wrapping_add(rel) as u32;
            }
            Insn::JmpRm(op) => {
                regs.eip = Self::read_op(&op, 4, mem, regs)?;
            }
            Insn::Jcc { cond, rel } => {
                if cond.eval(regs.eflags) {
                    regs.eip = (next_eip_after as i32).wrapping_add(rel) as u32;
                }
            }
            Insn::Ret => {
                regs.eip = Self::pop32(mem, regs)?;
            }
            Insn::RetImm(n) => {
                regs.eip = Self::pop32(mem, regs)?;
                regs.esp = regs.esp.wrapping_add(n as u32);
            }
            Insn::Leave => {
                regs.esp = regs.ebp;
                regs.ebp = Self::pop32(mem, regs)?;
            }
            Insn::Pushf(size) => {
                if size == 2 {
                    regs.esp = regs.esp.wrapping_sub(2);
                    mem.write_u16(regs.esp, regs.eflags as u16)?;
                } else {
                    Self::push32(mem, regs, regs.eflags)?;
                }
            }
            Insn::Popf(size) => {
                if size == 2 {
                    let v = mem.read_u16(regs.esp)?;
                    regs.esp = regs.esp.wrapping_add(2);
                    regs.eflags = (regs.eflags & 0xFFFF_0000) | (v as u32);
                } else {
                    regs.eflags = Self::pop32(mem, regs)?;
                }
            }
            Insn::Sahf => {
                let ah = (regs.eax >> 8) & 0xFF;
                // Só SF:ZF:0:AF:0:PF:1:CF (bits 0..7) são afetados.
                regs.eflags = (regs.eflags & !0xFF) | (ah & 0xD5);
            }
            Insn::Lahf => {
                let ah = ((regs.eflags & 0xD5) | 0x02) & 0xFF;
                regs.eax = (regs.eax & 0xFFFF_00FF) | (ah << 8);
            }
            Insn::Cpuid => {
                // Conservador: família 6, MMX+SSE2+SSE3 (ECX bit 0,
                // ACHADO-001: hadd/hsub/addsub/movdup/lddqu/fisttp
                // implementados), sem SSSE3/AVX (seção 6.2).
                // O bit MMX (EDX bit 23) é obrigatório: um CPU real com SSE
                // sempre tem MMX, e o Batman: Vengeance testa MMX via CPUID
                // em SNDDsoundDLL (0x10037a50) e recusa iniciar o som sem
                // ele ("This game require support for Intel MMX
                // instructions") — sem o bit, SND_fn_iInitSound retorna 2
                // antes de resolver os ponteiros _dbgSND_fn_* e o jogo
                // depois pula para um ponteiro NULL.
                match regs.eax {
                    0 => {
                        regs.eax = 1;
                        regs.ebx = u32::from_le_bytes(*b"Genu");
                        regs.ecx = u32::from_le_bytes(*b"ineI");
                        regs.edx = u32::from_le_bytes(*b"ntel");
                    }
                    1 => {
                        regs.eax = 0x0000_06F2;
                        regs.ebx = 0;
                        regs.ecx = 1; // SSE3 (PNI)
                        regs.edx = (1 << 4) | (1 << 23) | (1 << 25) | (1 << 26) | (1 << 15);
                    }
                    _ => {
                        regs.eax = 0;
                        regs.ebx = 0;
                        regs.ecx = 0;
                        regs.edx = 0;
                    }
                }
            }
            Insn::Rdtsc => {
                // Antes era uma constante (0x10000000): qualquer espera
                // baseada em `rdtsc` nunca terminava. O Batman travava
                // na logo porque a função de timing do engine
                // (0x1e3xx) mede `rdtsc_now - rdtsc_start` e o delta
                // era sempre 0 — o contador nunca alcançava o alvo e o
                // jogo girava entre o timing e o `__aulldiv` (0x595xx)
                // por 2B de instruções. Agora o TSC avança com o
                // relógio de parede a 3 GHz (3 ticks/ns; o cast para
                // u64 trunca como um TSC real de 64 bits).
                let ticks = self.tsc_ticks();
                regs.eax = ticks as u32;
                regs.edx = (ticks >> 32) as u32;
            }
            Insn::Setcc { cond, dst } => {
                let v = cond.eval(regs.eflags) as u32;
                Self::write_op(&dst, 1, v, mem, regs)?;
            }
            Insn::Cmov { cond, dst, src } => {
                if cond.eval(regs.eflags) {
                    let v = Self::read_op(&src, operand_size(&src).max(4), mem, regs)?;
                    Self::write_op(&dst, 4, v, mem, regs)?;
                }
            }
            Insn::Movzx { dst, src } => {
                let v = Self::read_op(&src, operand_size(&src), mem, regs)?;
                Self::write_op(&dst, 4, v, mem, regs)?;
            }
            Insn::Movsx { dst, src } => {
                let size = operand_size(&src);
                let v = Self::read_op(&src, size, mem, regs)?;
                let sv = sign_extend(v, size) as u32;
                Self::write_op(&dst, 4, sv, mem, regs)?;
            }
            Insn::Int(3) => {
                // Breakpoint: EXCEPTION_BREAKPOINT p/ o SEH do guest
                // (ACHADO-007; antes parava a emulação sem handler).
                return Ok(StepResult::Raise(emu_api::cpu::Exception {
                    code: 0x8000_0003,
                    address: 0,
                    faulting_eip: regs.eip.wrapping_sub(1),
                }));
            }
            Insn::Int(0x2D) => {
                // Serviço de debug: convenção HleCall histórica.
                return Ok(StepResult::HleCall);
            }
            Insn::Int(_) => {
                return Ok(StepResult::Unimplemented {
                    len: 2,
                    bytes: [0; 15],
                });
            }
            Insn::Hlt => {
                return Ok(StepResult::Exit(0));
            }
            Insn::Ud2 => {
                // #UD: EXCEPTION_ILLEGAL_INSTRUCTION p/ o SEH.
                return Ok(StepResult::Raise(emu_api::cpu::Exception {
                    code: 0xC000_001D,
                    address: 0,
                    faulting_eip: regs.eip.wrapping_sub(2),
                }));
            }
            Insn::DivZero => {
                return Ok(StepResult::Raise(emu_api::cpu::Exception {
                    code: 0xC000_0094,
                    address: 0,
                    faulting_eip: regs.eip,
                }));
            }
            Insn::Movs(size, rep)
            | Insn::Stos(size, rep)
            | Insn::Lods(size, rep)
            | Insn::Scas(size, rep)
            | Insn::Cmps(size, rep) => {
                self.exec_string(insn, size, rep, regs, mem)?;
            }
            Insn::X87(x) => {
                self.exec_x87(x, regs, mem)?;
            }
            Insn::Pusha => {
                let sp = regs.esp;
                Self::push32(mem, regs, regs.eax)?;
                Self::push32(mem, regs, regs.ecx)?;
                Self::push32(mem, regs, regs.edx)?;
                Self::push32(mem, regs, regs.ebx)?;
                Self::push32(mem, regs, sp)?;
                Self::push32(mem, regs, regs.ebp)?;
                Self::push32(mem, regs, regs.esi)?;
                Self::push32(mem, regs, regs.edi)?;
            }
            Insn::Popa => {
                regs.edi = Self::pop32(mem, regs)?;
                regs.esi = Self::pop32(mem, regs)?;
                regs.ebp = Self::pop32(mem, regs)?;
                let _esp = Self::pop32(mem, regs)?;
                regs.ebx = Self::pop32(mem, regs)?;
                regs.edx = Self::pop32(mem, regs)?;
                regs.ecx = Self::pop32(mem, regs)?;
                regs.eax = Self::pop32(mem, regs)?;
            }
            Insn::Fwait => {}
            Insn::Cwde => {
                regs.eax = (regs.eax as i16 as i32) as u32;
            }
            Insn::Cdq => {
                regs.edx = if (regs.eax as i32) < 0 {
                    0xFFFF_FFFF
                } else {
                    0
                };
            }
            Insn::Enter(size, level) => {
                Self::push32(mem, regs, regs.ebp)?;
                let frame = regs.esp;
                if level > 0 {
                    for _ in 0..level {
                        regs.ebp = regs.ebp.wrapping_sub(4);
                        let v = mem.read_u32(regs.ebp)?;
                        Self::push32(mem, regs, v)?;
                    }
                }
                Self::push32(mem, regs, frame)?;
                regs.ebp = frame;
                regs.esp = regs.esp.wrapping_sub(size as u32);
            }
            Insn::Cld => {
                regs.eflags &= !EFlags::DF.bits();
            }
            Insn::Std => {
                regs.eflags |= EFlags::DF.bits();
            }
            Insn::Sse(s) => {
                self.exec_sse(s, regs, mem)?;
            }
            Insn::Jecxz { rel, addr16 } => {
                let count = if addr16 { regs.ecx & 0xFFFF } else { regs.ecx };
                if count == 0 {
                    regs.eip = (next_eip_after as i32).wrapping_add(rel) as u32;
                }
            }
            Insn::Loop { rel, kind, addr16 } => {
                // ACHADO-001: decrementa ECX (CX com 67, preservando
                // os bits altos) e salta se != 0; loopne/loope ainda
                // consultam o ZF. Flags não são tocadas.
                let count = if addr16 {
                    let c = (regs.ecx & 0xFFFF).wrapping_sub(1) & 0xFFFF;
                    regs.ecx = (regs.ecx & 0xFFFF_0000) | c;
                    c
                } else {
                    regs.ecx = regs.ecx.wrapping_sub(1);
                    regs.ecx
                };
                let zf = regs.eflags & EFlags::ZF.bits() != 0;
                let cond_ok = match kind {
                    0 => !zf, // loopne
                    1 => zf,  // loope
                    _ => true,
                };
                if count != 0 && cond_ok {
                    regs.eip = (next_eip_after as i32).wrapping_add(rel) as u32;
                }
            }
        }
        let _ = STACK_SEGMENT;
        Ok(StepResult::Continue)
    }

    /// Executa uma instrução SSE.
    fn exec_sse(
        &mut self,
        s: crate::sse::Sse,
        regs: &mut Registers,
        mem: &mut dyn GuestMemory,
    ) -> EmuResult<()> {
        use crate::sse::Sse;
        match s {
            Sse::Load { dst, mem: m, .. } => {
                regs.xmm[dst as usize] = crate::sse::load128(mem, regs, &m)?;
            }
            Sse::Store { src, mem: m, .. } => {
                crate::sse::store128(mem, regs, &m, regs.xmm[src as usize])?;
            }
            Sse::LoadDqa { dst, mem: m } => {
                regs.xmm[dst as usize] = crate::sse::load128(mem, regs, &m)?;
            }
            Sse::StoreDqa { src, mem: m } => {
                crate::sse::store128(mem, regs, &m, regs.xmm[src as usize])?;
            }
            Sse::MovReg { dst, src } => {
                regs.xmm[dst as usize] = regs.xmm[src as usize];
            }
            Sse::Movd {
                dst,
                mem: m,
                src_xmm,
            } => {
                if let Some(m) = m {
                    let addr = effective_address_seg(&m, regs);
                    regs.xmm[dst as usize] = [mem.read_u32(addr)?, 0, 0, 0];
                } else if let Some(sx) = src_xmm {
                    regs.xmm[dst as usize] = [regs.xmm[sx as usize][0], 0, 0, 0];
                }
            }
            Sse::Movq {
                dst,
                src_xmm,
                mem: m,
            } => {
                // `movq mm,mm/m64` (64 bits). O arquivo MMX é `regs.mm`
                // (ver `Registers::mm`); o `movq` **não** toca os 128
                // bits do XMM.
                if let Some(m) = m {
                    let addr = effective_address_seg(&m, regs);
                    let lo = mem.read_u32(addr)? as u64;
                    let hi = mem.read_u32(addr.wrapping_add(4))? as u64;
                    regs.mm[dst as usize] = lo | (hi << 32);
                } else if let Some(s) = src_xmm {
                    regs.mm[dst as usize] = regs.mm[s as usize];
                }
            }
            Sse::MovqStore { src, mem: m } => {
                // `movq m64,mm` (64 bits).
                let addr = effective_address_seg(&m, regs);
                let v = regs.mm[src as usize];
                mem.write_u32(addr, v as u32)?;
                mem.write_u32(addr.wrapping_add(4), (v >> 32) as u32)?;
            }
            Sse::MovssLoad {
                dst,
                src_xmm,
                mem: m,
            } => {
                if let Some(sx) = src_xmm {
                    // reg-reg: só a lane 0 muda; lanes 1..3 preservadas.
                    regs.xmm[dst as usize][0] = regs.xmm[sx as usize][0];
                } else if let Some(m) = m {
                    // de memória: lane 0 = m32, lanes 1..3 zeradas.
                    let addr = effective_address_seg(&m, regs);
                    regs.xmm[dst as usize] = [mem.read_u32(addr)?, 0, 0, 0];
                }
            }
            Sse::MovssStore { src, mem: m } => {
                let addr = effective_address_seg(&m, regs);
                mem.write_u32(addr, regs.xmm[src as usize][0])?;
            }
            Sse::Shufps {
                dst,
                src,
                mem: m,
                imm,
            } => {
                let b = xmm_src(regs, mem, src, &m)?;
                let a = regs.xmm[dst as usize];
                let sel = |v: [u32; 4], sh: u8| v[((imm >> sh) & 3) as usize];
                regs.xmm[dst as usize] = [sel(a, 0), sel(a, 2), sel(b, 4), sel(b, 6)];
            }
            Sse::Addps { dst, src, mem: m } => {
                let b = xmm_src(regs, mem, src, &m)?;
                let a = regs.xmm[dst as usize];
                let mut out = [0u32; 4];
                for i in 0..4 {
                    out[i] = (f32::from_bits(a[i]) + f32::from_bits(b[i])).to_bits();
                }
                regs.xmm[dst as usize] = out;
            }
            Sse::Mulps { dst, src, mem: m } => {
                let b = xmm_src(regs, mem, src, &m)?;
                let a = regs.xmm[dst as usize];
                let mut out = [0u32; 4];
                for i in 0..4 {
                    out[i] = (f32::from_bits(a[i]) * f32::from_bits(b[i])).to_bits();
                }
                regs.xmm[dst as usize] = out;
            }
            Sse::Subps { dst, src, mem: m } => {
                let b = xmm_src(regs, mem, src, &m)?;
                let a = regs.xmm[dst as usize];
                let mut out = [0u32; 4];
                for i in 0..4 {
                    out[i] = (f32::from_bits(a[i]) - f32::from_bits(b[i])).to_bits();
                }
                regs.xmm[dst as usize] = out;
            }
            Sse::Divps { dst, src, mem: m } => {
                let b = xmm_src(regs, mem, src, &m)?;
                let a = regs.xmm[dst as usize];
                let mut out = [0u32; 4];
                for i in 0..4 {
                    out[i] = (f32::from_bits(a[i]) / f32::from_bits(b[i])).to_bits();
                }
                regs.xmm[dst as usize] = out;
            }
            Sse::Movhlps { dst, src } => {
                let s = regs.xmm[src as usize];
                regs.xmm[dst as usize][0] = s[2];
                regs.xmm[dst as usize][1] = s[3];
            }
            Sse::Pxor {
                dst,
                src,
                mem: m,
                mmx,
            } => {
                if mmx {
                    let b = mm_src(regs, mem, src, &m)?;
                    regs.mm[dst as usize] ^= b;
                } else {
                    let b = xmm_src(regs, mem, src, &m)?;
                    for i in 0..4 {
                        regs.xmm[dst as usize][i] ^= b[i];
                    }
                }
            }
            Sse::Pand {
                dst,
                src,
                mem: m,
                mmx,
            } => {
                if mmx {
                    let b = mm_src(regs, mem, src, &m)?;
                    regs.mm[dst as usize] &= b;
                } else {
                    let b = xmm_src(regs, mem, src, &m)?;
                    for i in 0..4 {
                        regs.xmm[dst as usize][i] &= b[i];
                    }
                }
            }
            Sse::Por {
                dst,
                src,
                mem: m,
                mmx,
            } => {
                if mmx {
                    let b = mm_src(regs, mem, src, &m)?;
                    regs.mm[dst as usize] |= b;
                } else {
                    let b = xmm_src(regs, mem, src, &m)?;
                    for i in 0..4 {
                        regs.xmm[dst as usize][i] |= b[i];
                    }
                }
            }
            Sse::Pandn {
                dst,
                src,
                mem: m,
                mmx,
            } => {
                if mmx {
                    let b = mm_src(regs, mem, src, &m)?;
                    regs.mm[dst as usize] = !regs.mm[dst as usize] & b;
                } else {
                    let b = xmm_src(regs, mem, src, &m)?;
                    for i in 0..4 {
                        regs.xmm[dst as usize][i] = !regs.xmm[dst as usize][i] & b[i];
                    }
                }
            }
            Sse::Pcmpeq {
                dst,
                src,
                mem: m,
                size,
                mmx,
            } => {
                if mmx {
                    let b = mm_src(regs, mem, src, &m)?;
                    let a = regs.mm[dst as usize];
                    let mut out = [0u8; 8];
                    crate::sse::pcmpeq_bytes(
                        &mut out,
                        &a.to_le_bytes(),
                        &b.to_le_bytes(),
                        size as usize,
                    );
                    regs.mm[dst as usize] = u64::from_le_bytes(out);
                } else {
                    let b = xmm_src(regs, mem, src, &m)?;
                    let a = regs.xmm[dst as usize];
                    let mut ab = [0u8; 16];
                    let mut bb = [0u8; 16];
                    for i in 0..4 {
                        ab[i * 4..i * 4 + 4].copy_from_slice(&a[i].to_le_bytes());
                        bb[i * 4..i * 4 + 4].copy_from_slice(&b[i].to_le_bytes());
                    }
                    let mut out = [0u8; 16];
                    crate::sse::pcmpeq_bytes(&mut out, &ab, &bb, size as usize);
                    for i in 0..4 {
                        regs.xmm[dst as usize][i] =
                            u32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap());
                    }
                }
            }
            Sse::Pcmpgt {
                dst,
                src,
                mem: m,
                size,
                mmx,
            } => {
                if mmx {
                    let b = mm_src(regs, mem, src, &m)?;
                    let a = regs.mm[dst as usize];
                    let mut out = [0u8; 8];
                    crate::sse::pcmpgt_bytes(
                        &mut out,
                        &a.to_le_bytes(),
                        &b.to_le_bytes(),
                        size as usize,
                    );
                    regs.mm[dst as usize] = u64::from_le_bytes(out);
                } else {
                    let b = xmm_src(regs, mem, src, &m)?;
                    let a = regs.xmm[dst as usize];
                    let mut ab = [0u8; 16];
                    let mut bb = [0u8; 16];
                    for i in 0..4 {
                        ab[i * 4..i * 4 + 4].copy_from_slice(&a[i].to_le_bytes());
                        bb[i * 4..i * 4 + 4].copy_from_slice(&b[i].to_le_bytes());
                    }
                    let mut out = [0u8; 16];
                    crate::sse::pcmpgt_bytes(&mut out, &ab, &bb, size as usize);
                    for i in 0..4 {
                        regs.xmm[dst as usize][i] =
                            u32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap());
                    }
                }
            }
            Sse::Padd {
                dst,
                src,
                mem: m,
                size,
                mmx,
            } => {
                if mmx {
                    let b = mm_src(regs, mem, src, &m)?;
                    let a = regs.mm[dst as usize];
                    let mut out = [0u8; 8];
                    crate::sse::padd_bytes(
                        &mut out,
                        &a.to_le_bytes(),
                        &b.to_le_bytes(),
                        size as usize,
                    );
                    regs.mm[dst as usize] = u64::from_le_bytes(out);
                } else {
                    let b = xmm_src(regs, mem, src, &m)?;
                    let a = regs.xmm[dst as usize];
                    let mut ab = [0u8; 16];
                    let mut bb = [0u8; 16];
                    for i in 0..4 {
                        ab[i * 4..i * 4 + 4].copy_from_slice(&a[i].to_le_bytes());
                        bb[i * 4..i * 4 + 4].copy_from_slice(&b[i].to_le_bytes());
                    }
                    let mut out = [0u8; 16];
                    crate::sse::padd_bytes(&mut out, &ab, &bb, size as usize);
                    for i in 0..4 {
                        regs.xmm[dst as usize][i] =
                            u32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap());
                    }
                }
            }
            Sse::Psub {
                dst,
                src,
                mem: m,
                size,
                mmx,
            } => {
                if mmx {
                    let b = mm_src(regs, mem, src, &m)?;
                    let a = regs.mm[dst as usize];
                    let mut out = [0u8; 8];
                    crate::sse::psub_bytes(
                        &mut out,
                        &a.to_le_bytes(),
                        &b.to_le_bytes(),
                        size as usize,
                    );
                    regs.mm[dst as usize] = u64::from_le_bytes(out);
                } else {
                    let b = xmm_src(regs, mem, src, &m)?;
                    let a = regs.xmm[dst as usize];
                    let mut ab = [0u8; 16];
                    let mut bb = [0u8; 16];
                    for i in 0..4 {
                        ab[i * 4..i * 4 + 4].copy_from_slice(&a[i].to_le_bytes());
                        bb[i * 4..i * 4 + 4].copy_from_slice(&b[i].to_le_bytes());
                    }
                    let mut out = [0u8; 16];
                    crate::sse::psub_bytes(&mut out, &ab, &bb, size as usize);
                    for i in 0..4 {
                        regs.xmm[dst as usize][i] =
                            u32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap());
                    }
                }
            }
            Sse::Punpck {
                dst,
                src,
                mem: m,
                high,
                size,
                mmx,
            } => {
                if mmx {
                    let b = mm_src(regs, mem, src, &m)?;
                    let a = regs.mm[dst as usize];
                    let mut out = [0u8; 8];
                    crate::sse::punpck_bytes(
                        &mut out,
                        &a.to_le_bytes(),
                        &b.to_le_bytes(),
                        high,
                        size as usize,
                    );
                    regs.mm[dst as usize] = u64::from_le_bytes(out);
                } else {
                    let b = xmm_src(regs, mem, src, &m)?;
                    let a = regs.xmm[dst as usize];
                    let mut ab = [0u8; 16];
                    let mut bb = [0u8; 16];
                    for i in 0..4 {
                        ab[i * 4..i * 4 + 4].copy_from_slice(&a[i].to_le_bytes());
                        bb[i * 4..i * 4 + 4].copy_from_slice(&b[i].to_le_bytes());
                    }
                    let mut out = [0u8; 16];
                    crate::sse::punpck_bytes(&mut out, &ab, &bb, high, size as usize);
                    for i in 0..4 {
                        regs.xmm[dst as usize][i] =
                            u32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap());
                    }
                }
            }
            Sse::Pack {
                dst,
                src,
                mem: m,
                op,
                mmx,
            } => {
                if mmx {
                    let b = mm_src(regs, mem, src, &m)?;
                    let a = regs.mm[dst as usize];
                    let mut out = [0u8; 8];
                    crate::sse::pack_bytes(&mut out, &a.to_le_bytes(), &b.to_le_bytes(), op);
                    regs.mm[dst as usize] = u64::from_le_bytes(out);
                } else {
                    let b = xmm_src(regs, mem, src, &m)?;
                    let a = regs.xmm[dst as usize];
                    let mut ab = [0u8; 16];
                    let mut bb = [0u8; 16];
                    for i in 0..4 {
                        ab[i * 4..i * 4 + 4].copy_from_slice(&a[i].to_le_bytes());
                        bb[i * 4..i * 4 + 4].copy_from_slice(&b[i].to_le_bytes());
                    }
                    let mut out = [0u8; 16];
                    crate::sse::pack_bytes(&mut out, &ab, &bb, op);
                    for i in 0..4 {
                        regs.xmm[dst as usize][i] =
                            u32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap());
                    }
                }
            }
            Sse::Psat {
                dst,
                src,
                mem: m,
                size,
                is_sub,
                signed,
                mmx,
            } => {
                if mmx {
                    let b = mm_src(regs, mem, src, &m)?;
                    let a = regs.mm[dst as usize];
                    let mut out = [0u8; 8];
                    crate::sse::psat_bytes(
                        &mut out,
                        &a.to_le_bytes(),
                        &b.to_le_bytes(),
                        size as usize,
                        is_sub,
                        signed,
                    );
                    regs.mm[dst as usize] = u64::from_le_bytes(out);
                } else {
                    let b = xmm_src(regs, mem, src, &m)?;
                    let a = regs.xmm[dst as usize];
                    let mut ab = [0u8; 16];
                    let mut bb = [0u8; 16];
                    for i in 0..4 {
                        ab[i * 4..i * 4 + 4].copy_from_slice(&a[i].to_le_bytes());
                        bb[i * 4..i * 4 + 4].copy_from_slice(&b[i].to_le_bytes());
                    }
                    let mut out = [0u8; 16];
                    crate::sse::psat_bytes(&mut out, &ab, &bb, size as usize, is_sub, signed);
                    for i in 0..4 {
                        regs.xmm[dst as usize][i] =
                            u32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap());
                    }
                }
            }
            Sse::Pmul {
                dst,
                src,
                mem: m,
                kind,
                mmx,
            } => {
                if mmx {
                    let b = mm_src(regs, mem, src, &m)?;
                    let a = regs.mm[dst as usize];
                    let mut out = [0u8; 8];
                    crate::sse::pmul_bytes(&mut out, &a.to_le_bytes(), &b.to_le_bytes(), kind);
                    regs.mm[dst as usize] = u64::from_le_bytes(out);
                } else {
                    let b = xmm_src(regs, mem, src, &m)?;
                    let a = regs.xmm[dst as usize];
                    let mut ab = [0u8; 16];
                    let mut bb = [0u8; 16];
                    for i in 0..4 {
                        ab[i * 4..i * 4 + 4].copy_from_slice(&a[i].to_le_bytes());
                        bb[i * 4..i * 4 + 4].copy_from_slice(&b[i].to_le_bytes());
                    }
                    let mut out = [0u8; 16];
                    crate::sse::pmul_bytes(&mut out, &ab, &bb, kind);
                    for i in 0..4 {
                        regs.xmm[dst as usize][i] =
                            u32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap());
                    }
                }
            }
            Sse::PminMax {
                dst,
                src,
                mem: m,
                is_max,
                size,
                mmx,
            } => {
                if mmx {
                    let b = mm_src(regs, mem, src, &m)?;
                    let a = regs.mm[dst as usize];
                    let mut out = [0u8; 8];
                    if size == 2 {
                        crate::sse::pminmax_words(
                            &mut out,
                            &a.to_le_bytes(),
                            &b.to_le_bytes(),
                            is_max,
                        );
                    } else {
                        crate::sse::pminmax_bytes(
                            &mut out,
                            &a.to_le_bytes(),
                            &b.to_le_bytes(),
                            is_max,
                        );
                    }
                    regs.mm[dst as usize] = u64::from_le_bytes(out);
                } else {
                    let b = xmm_src(regs, mem, src, &m)?;
                    let a = regs.xmm[dst as usize];
                    let mut ab = [0u8; 16];
                    let mut bb = [0u8; 16];
                    for i in 0..4 {
                        ab[i * 4..i * 4 + 4].copy_from_slice(&a[i].to_le_bytes());
                        bb[i * 4..i * 4 + 4].copy_from_slice(&b[i].to_le_bytes());
                    }
                    let mut out = [0u8; 16];
                    if size == 2 {
                        crate::sse::pminmax_words(&mut out, &ab, &bb, is_max);
                    } else {
                        crate::sse::pminmax_bytes(&mut out, &ab, &bb, is_max);
                    }
                    for i in 0..4 {
                        regs.xmm[dst as usize][i] =
                            u32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap());
                    }
                }
            }
            Sse::Psadbw {
                dst,
                src,
                mem: m,
                mmx,
            } => {
                if mmx {
                    let b = mm_src(regs, mem, src, &m)?;
                    let a = regs.mm[dst as usize];
                    let mut out = [0u8; 8];
                    crate::sse::psadbw_bytes(&mut out, &a.to_le_bytes(), &b.to_le_bytes());
                    regs.mm[dst as usize] = u64::from_le_bytes(out);
                } else {
                    let b = xmm_src(regs, mem, src, &m)?;
                    let a = regs.xmm[dst as usize];
                    let mut ab = [0u8; 16];
                    let mut bb = [0u8; 16];
                    for i in 0..4 {
                        ab[i * 4..i * 4 + 4].copy_from_slice(&a[i].to_le_bytes());
                        bb[i * 4..i * 4 + 4].copy_from_slice(&b[i].to_le_bytes());
                    }
                    let mut out = [0u8; 16];
                    crate::sse::psadbw_bytes(&mut out, &ab, &bb);
                    for i in 0..4 {
                        regs.xmm[dst as usize][i] =
                            u32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap());
                    }
                }
            }
            Sse::Pshift {
                dst,
                imm,
                op,
                size,
                mmx,
            } => {
                if mmx {
                    let a = regs.mm[dst as usize];
                    let mut out = [0u8; 8];
                    crate::sse::pshift_bytes(&mut out, &a.to_le_bytes(), imm, op, size as usize);
                    regs.mm[dst as usize] = u64::from_le_bytes(out);
                } else {
                    let a = regs.xmm[dst as usize];
                    let mut ab = [0u8; 16];
                    for i in 0..4 {
                        ab[i * 4..i * 4 + 4].copy_from_slice(&a[i].to_le_bytes());
                    }
                    let mut out = [0u8; 16];
                    crate::sse::pshift_bytes(&mut out, &ab, imm, op, size as usize);
                    for i in 0..4 {
                        regs.xmm[dst as usize][i] =
                            u32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap());
                    }
                }
            }
            Sse::MmxMovd {
                dst,
                src_gpr,
                mem: m,
            } => {
                if let Some(m) = m {
                    let addr = effective_address_seg(&m, regs);
                    regs.mm[dst as usize] = mem.read_u32(addr)? as u64;
                } else if let Some(g) = src_gpr {
                    regs.mm[dst as usize] = Self::gpr_get(regs, g) as u64;
                }
            }
            Sse::MmxMovdStore { src, mem: m } => {
                let addr = effective_address_seg(&m, regs);
                mem.write_u32(addr, regs.mm[src as usize] as u32)?;
            }
            Sse::MmxMovdToGpr { dst_gpr, src } => {
                Self::gpr_set(regs, dst_gpr, regs.mm[src as usize] as u32);
            }
            Sse::Movmsk { dst, src, kind } => {
                let mask = match kind {
                    // `movmskps`: bit de sinal dos 4 floats.
                    0 => {
                        let v = regs.xmm[src as usize];
                        ((v[0] >> 31) & 1)
                            | (((v[1] >> 31) & 1) << 1)
                            | (((v[2] >> 31) & 1) << 2)
                            | (((v[3] >> 31) & 1) << 3)
                    }
                    // `movmskpd`: bit de sinal dos 2 doubles — bit 63
                    // de cada double, i.e. bit 31 das lanes 1 e 3
                    // (as palavras ALTAS dos doubles).
                    1 => {
                        let v = regs.xmm[src as usize];
                        ((v[1] >> 31) & 1) | (((v[3] >> 31) & 1) << 1)
                    }
                    // `pmovmskb` MMX: MSB de cada byte do `mm`.
                    2 => {
                        let v = regs.mm[src as usize];
                        let mut m = 0u32;
                        for i in 0..8 {
                            m |= (((v >> (8 * i + 7)) & 1) as u32) << i;
                        }
                        m
                    }
                    // `pmovmskb` SSE2: MSB de cada byte do `xmm`.
                    _ => {
                        let v = regs.xmm[src as usize];
                        let mut m = 0u32;
                        for i in 0..4 {
                            for j in 0..4 {
                                let byte = (v[i] >> (8 * j)) & 0xFF;
                                m |= ((byte >> 7) & 1) << (i * 4 + j);
                            }
                        }
                        m
                    }
                };
                Self::gpr_set(regs, dst, mask);
            }
            Sse::Cvtsi2s {
                dst,
                src,
                mem: m,
                single,
                ..
            } => {
                let v = if let Some(m) = m {
                    let addr = effective_address_seg(&m, regs);
                    mem.read_u32(addr)? as i32 as f64
                } else {
                    Self::gpr_get(regs, src) as i32 as f64
                };
                if single {
                    // `cvtsi2ss`: só a lane 0 muda; lanes 1..3
                    // preservadas. (O código anterior zerava a lane 1.)
                    regs.xmm[dst as usize][0] = (v as f32).to_bits();
                } else {
                    // `cvtsi2sd`: o double baixo muda; o double alto
                    // é preservado.
                    let (lo, hi) = crate::sse::split_f64(v);
                    regs.xmm[dst as usize][0] = lo;
                    regs.xmm[dst as usize][1] = hi;
                }
            }
            Sse::Cvt2si {
                dst,
                src,
                mem: m,
                single,
                trunc,
            } => {
                // Lê só os bytes da forma escalar (m32 p/ f32, m64 p/
                // f64): ler 8 bytes sempre podia falhar no fim de uma
                // região mapeada.
                let v = if single {
                    let lo = if let Some(m) = m {
                        let addr = effective_address_seg(&m, regs);
                        mem.read_u32(addr)?
                    } else {
                        regs.xmm[src as usize][0]
                    };
                    crate::sse::f32_of(lo) as f64
                } else {
                    let (lo, hi) = if let Some(m) = m {
                        let addr = effective_address_seg(&m, regs);
                        (mem.read_u32(addr)?, mem.read_u32(addr.wrapping_add(4))?)
                    } else {
                        (regs.xmm[src as usize][0], regs.xmm[src as usize][1])
                    };
                    crate::sse::f64_of(lo, hi)
                };
                // Inválido (NaN, ±inf, fora de [-2^31, 2^31)) vira o
                // inteiro indefinido `0x80000000`; `cvtt*` trunca,
                // `cvt*` usa o rounding do MXCSR. (O código anterior
                // usava `v as i32`, que satura no Rust — NaN virava 0,
                // +inf virava i32::MAX — e ignorava o campo `trunc`.)
                let r = crate::sse::cvt_f64_to_i32(v, regs.mxcsr, trunc);
                Self::gpr_set(regs, dst, r as u32);
            }
            Sse::CvtFp {
                dst,
                src,
                mem: m,
                op,
            } => {
                match op {
                    // `cvtps2pd`: 2×f32 (baixos) → 2×f64.
                    0 => {
                        let b = xmm_src(regs, mem, src, &m)?;
                        let (l0, h0) = crate::sse::split_f64(f32::from_bits(b[0]) as f64);
                        let (l1, h1) = crate::sse::split_f64(f32::from_bits(b[1]) as f64);
                        regs.xmm[dst as usize] = [l0, h0, l1, h1];
                    }
                    // `cvtpd2ps`: 2×f64 → 2×f32 (baixos), altos zerados.
                    1 => {
                        let b = xmm_src(regs, mem, src, &m)?;
                        regs.xmm[dst as usize] = [
                            (crate::sse::f64_of(b[0], b[1]) as f32).to_bits(),
                            (crate::sse::f64_of(b[2], b[3]) as f32).to_bits(),
                            0,
                            0,
                        ];
                    }
                    // `cvtss2sd`: f32 → f64 no double baixo, alto preservado.
                    2 => {
                        let lo = if let Some(m) = m {
                            let addr = effective_address_seg(&m, regs);
                            mem.read_u32(addr)?
                        } else {
                            regs.xmm[src as usize][0]
                        };
                        let (l, h) = crate::sse::split_f64(f32::from_bits(lo) as f64);
                        regs.xmm[dst as usize][0] = l;
                        regs.xmm[dst as usize][1] = h;
                    }
                    // `cvtsd2ss`: f64 → f32 na lane 0, lanes 1..3 preservadas.
                    3 => {
                        let (lo, hi) = if let Some(m) = m {
                            let addr = effective_address_seg(&m, regs);
                            (mem.read_u32(addr)?, mem.read_u32(addr.wrapping_add(4))?)
                        } else {
                            (regs.xmm[src as usize][0], regs.xmm[src as usize][1])
                        };
                        regs.xmm[dst as usize][0] = (crate::sse::f64_of(lo, hi) as f32).to_bits();
                    }
                    // `cvtdq2ps`: 4×i32 → 4×f32.
                    4 => {
                        let b = xmm_src(regs, mem, src, &m)?;
                        let mut out = [0u32; 4];
                        for i in 0..4 {
                            out[i] = (b[i] as i32 as f32).to_bits();
                        }
                        regs.xmm[dst as usize] = out;
                    }
                    // `cvtps2dq` (rounding MXCSR) / `cvttps2dq` (trunca).
                    5 | 6 => {
                        let b = xmm_src(regs, mem, src, &m)?;
                        let trunc = op == 6;
                        let mut out = [0u32; 4];
                        for i in 0..4 {
                            out[i] =
                                crate::sse::cvt_f32_to_i32(f32::from_bits(b[i]), regs.mxcsr, trunc)
                                    as u32;
                        }
                        regs.xmm[dst as usize] = out;
                    }
                    // `cvtpd2dq` (rounding MXCSR) / `cvttpd2dq` (trunca):
                    // 2×f64 → 2×i32 (baixos), altos zerados.
                    7 | 8 => {
                        let b = xmm_src(regs, mem, src, &m)?;
                        let trunc = op == 8;
                        regs.xmm[dst as usize] = [
                            crate::sse::cvt_f64_to_i32(
                                crate::sse::f64_of(b[0], b[1]),
                                regs.mxcsr,
                                trunc,
                            ) as u32,
                            crate::sse::cvt_f64_to_i32(
                                crate::sse::f64_of(b[2], b[3]),
                                regs.mxcsr,
                                trunc,
                            ) as u32,
                            0,
                            0,
                        ];
                    }
                    // `cvtdq2pd`: 2×i32 (baixos) → 2×f64.
                    _ => {
                        let b = xmm_src(regs, mem, src, &m)?;
                        let (l0, h0) = crate::sse::split_f64(b[0] as i32 as f64);
                        let (l1, h1) = crate::sse::split_f64(b[1] as i32 as f64);
                        regs.xmm[dst as usize] = [l0, h0, l1, h1];
                    }
                }
            }
            Sse::Ldmxcsr(m) => {
                let addr = effective_address_seg(&m, regs);
                regs.mxcsr = mem.read_u32(addr)?;
            }
            Sse::Stmxcsr(m) => {
                let addr = effective_address_seg(&m, regs);
                mem.write_u32(addr, regs.mxcsr)?;
            }
            Sse::ArithFp {
                dst,
                src,
                mem: m,
                op,
                kind,
            } => {
                // Aritmética escalar/packed-double. A forma packed-single
                // (kind 0) não é produzida pelo decoder (usa Addps/…),
                // mas fica aqui por completude.
                let apply_f32 = |x: f32, y: f32| match op {
                    0 => x + y,
                    1 => x * y,
                    2 => x - y,
                    _ => x / y,
                };
                let apply_f64 = |x: f64, y: f64| match op {
                    0 => x + y,
                    1 => x * y,
                    2 => x - y,
                    _ => x / y,
                };
                let a = regs.xmm[dst as usize];
                match kind {
                    0 => {
                        let b = xmm_src(regs, mem, src, &m)?;
                        let mut out = [0u32; 4];
                        for i in 0..4 {
                            out[i] =
                                apply_f32(f32::from_bits(a[i]), f32::from_bits(b[i])).to_bits();
                        }
                        regs.xmm[dst as usize] = out;
                    }
                    1 => {
                        let y = f32_src(regs, mem, src, &m)?;
                        regs.xmm[dst as usize][0] = apply_f32(f32::from_bits(a[0]), y).to_bits();
                    }
                    2 => {
                        let b = xmm_src(regs, mem, src, &m)?;
                        let (l0, h0) = crate::sse::split_f64(apply_f64(
                            crate::sse::f64_of(a[0], a[1]),
                            crate::sse::f64_of(b[0], b[1]),
                        ));
                        let (l1, h1) = crate::sse::split_f64(apply_f64(
                            crate::sse::f64_of(a[2], a[3]),
                            crate::sse::f64_of(b[2], b[3]),
                        ));
                        regs.xmm[dst as usize] = [l0, h0, l1, h1];
                    }
                    _ => {
                        let y = f64_src(regs, mem, src, &m)?;
                        let (l, h) =
                            crate::sse::split_f64(apply_f64(crate::sse::f64_of(a[0], a[1]), y));
                        regs.xmm[dst as usize][0] = l;
                        regs.xmm[dst as usize][1] = h;
                    }
                }
            }
            Sse::MovsdLoad {
                dst,
                src_xmm,
                mem: m,
            } => {
                if let Some(sx) = src_xmm {
                    // reg-reg: só o double baixo muda; o alto é preservado.
                    regs.xmm[dst as usize][0] = regs.xmm[sx as usize][0];
                    regs.xmm[dst as usize][1] = regs.xmm[sx as usize][1];
                } else if let Some(m) = m {
                    // de memória: double baixo = m64, double alto = 0.
                    let addr = effective_address_seg(&m, regs);
                    regs.xmm[dst as usize] = [
                        mem.read_u32(addr)?,
                        mem.read_u32(addr.wrapping_add(4))?,
                        0,
                        0,
                    ];
                }
            }
            Sse::MovsdStore { src, mem: m } => {
                let addr = effective_address_seg(&m, regs);
                mem.write_u32(addr, regs.xmm[src as usize][0])?;
                mem.write_u32(addr.wrapping_add(4), regs.xmm[src as usize][1])?;
            }
            Sse::Shufpd {
                dst,
                src,
                mem: m,
                imm,
            } => {
                let b = xmm_src(regs, mem, src, &m)?;
                let a = regs.xmm[dst as usize];
                // SDM (SHUFPD): DEST[63:0] = imm[0] ? SRC[127:64] : DEST[63:0];
                // o double baixo do resultado é o double ALTO da fonte
                // quando imm&1 (não o baixo — bug M2 da revisão JIT SSE).
                let lo = if imm & 1 != 0 {
                    [b[2], b[3]]
                } else {
                    [a[0], a[1]]
                };
                let hi = if imm & 2 != 0 {
                    [b[2], b[3]]
                } else {
                    [a[2], a[3]]
                };
                regs.xmm[dst as usize] = [lo[0], lo[1], hi[0], hi[1]];
            }
            Sse::CvtPi2P {
                dst,
                src_mm,
                mem: m,
                to_double,
            } => {
                let v = mm_src(regs, mem, src_mm, &m)?;
                let i0 = v as u32 as i32;
                let i1 = (v >> 32) as u32 as i32;
                if to_double {
                    let (l0, h0) = crate::sse::split_f64(i0 as f64);
                    let (l1, h1) = crate::sse::split_f64(i1 as f64);
                    regs.xmm[dst as usize] = [l0, h0, l1, h1];
                } else {
                    regs.xmm[dst as usize] = [(i0 as f32).to_bits(), (i1 as f32).to_bits(), 0, 0];
                }
            }
            Sse::CvtP2Pi {
                dst_mm,
                src,
                mem: m,
                trunc,
                double,
            } => {
                let b = xmm_src(regs, mem, src, &m)?;
                let (i0, i1) = if double {
                    (
                        crate::sse::cvt_f64_to_i32(
                            crate::sse::f64_of(b[0], b[1]),
                            regs.mxcsr,
                            trunc,
                        ),
                        crate::sse::cvt_f64_to_i32(
                            crate::sse::f64_of(b[2], b[3]),
                            regs.mxcsr,
                            trunc,
                        ),
                    )
                } else {
                    (
                        crate::sse::cvt_f32_to_i32(f32::from_bits(b[0]), regs.mxcsr, trunc),
                        crate::sse::cvt_f32_to_i32(f32::from_bits(b[1]), regs.mxcsr, trunc),
                    )
                };
                regs.mm[dst_mm as usize] = (i0 as u32 as u64) | ((i1 as u32 as u64) << 32);
            }
            Sse::CmpFp {
                dst,
                src,
                mem: m,
                imm,
                kind,
            } => {
                let a = regs.xmm[dst as usize];
                match kind {
                    // ps: 4 lanes f32.
                    0 => {
                        let b = xmm_src(regs, mem, src, &m)?;
                        let mut out = [0u32; 4];
                        for i in 0..4 {
                            out[i] = if crate::sse::cmp_pred_f32(
                                f32::from_bits(a[i]),
                                f32::from_bits(b[i]),
                                imm,
                            ) {
                                0xFFFF_FFFF
                            } else {
                                0
                            };
                        }
                        regs.xmm[dst as usize] = out;
                    }
                    // ss: só a lane 0.
                    1 => {
                        let y = f32_src(regs, mem, src, &m)?;
                        regs.xmm[dst as usize][0] =
                            if crate::sse::cmp_pred_f32(f32::from_bits(a[0]), y, imm) {
                                0xFFFF_FFFF
                            } else {
                                0
                            };
                    }
                    // pd: 2 doubles.
                    2 => {
                        let b = xmm_src(regs, mem, src, &m)?;
                        let m0 = crate::sse::cmp_pred_f64(
                            crate::sse::f64_of(a[0], a[1]),
                            crate::sse::f64_of(b[0], b[1]),
                            imm,
                        );
                        let m1 = crate::sse::cmp_pred_f64(
                            crate::sse::f64_of(a[2], a[3]),
                            crate::sse::f64_of(b[2], b[3]),
                            imm,
                        );
                        let w0 = if m0 { 0xFFFF_FFFF } else { 0 };
                        let w1 = if m1 { 0xFFFF_FFFF } else { 0 };
                        regs.xmm[dst as usize] = [w0, w0, w1, w1];
                    }
                    // sd: só o double baixo.
                    _ => {
                        let y = f64_src(regs, mem, src, &m)?;
                        let m0 = crate::sse::cmp_pred_f64(crate::sse::f64_of(a[0], a[1]), y, imm);
                        let w = if m0 { 0xFFFF_FFFF } else { 0 };
                        regs.xmm[dst as usize][0] = w;
                        regs.xmm[dst as usize][1] = w;
                    }
                }
            }
            Sse::Comis {
                dst,
                src,
                mem: m,
                double,
            } => {
                // Compara dst (SRC1) com a fonte (SRC2): flags =
                // cmp(dst, src). ZF/PF/CF: maior → 0,0,0; menor →
                // 0,0,1; igual → 1,0,0; não-ordenado → 1,1,1.
                // OF/SF/AF = 0.
                let (less, equal, unord) = if double {
                    let a =
                        crate::sse::f64_of(regs.xmm[dst as usize][0], regs.xmm[dst as usize][1]);
                    let b = f64_src(regs, mem, src, &m)?;
                    (a < b, a == b, a.is_nan() || b.is_nan())
                } else {
                    let a = f32::from_bits(regs.xmm[dst as usize][0]);
                    let b = f32_src(regs, mem, src, &m)?;
                    (a < b, a == b, a.is_nan() || b.is_nan())
                };
                let (cf, zf, pf) = if unord {
                    (true, true, true)
                } else if equal {
                    (false, true, false)
                } else if less {
                    (true, false, false)
                } else {
                    (false, false, false)
                };
                set_cf(&mut regs.eflags, cf);
                set_of(&mut regs.eflags, false);
                set_flag(regs, EFlags::ZF, zf);
                set_flag(regs, EFlags::PF, pf);
                set_flag(regs, EFlags::SF, false);
                set_flag(regs, EFlags::AF, false);
            }
            Sse::MinMaxFp {
                dst,
                src,
                mem: m,
                is_max,
                kind,
            } => {
                let a = regs.xmm[dst as usize];
                match kind {
                    0 => {
                        let b = xmm_src(regs, mem, src, &m)?;
                        let mut out = [0u32; 4];
                        for i in 0..4 {
                            let x = f32::from_bits(a[i]);
                            let y = f32::from_bits(b[i]);
                            out[i] = if is_max {
                                crate::sse::max_f32(x, y)
                            } else {
                                crate::sse::min_f32(x, y)
                            }
                            .to_bits();
                        }
                        regs.xmm[dst as usize] = out;
                    }
                    1 => {
                        let y = f32_src(regs, mem, src, &m)?;
                        let x = f32::from_bits(a[0]);
                        regs.xmm[dst as usize][0] = if is_max {
                            crate::sse::max_f32(x, y)
                        } else {
                            crate::sse::min_f32(x, y)
                        }
                        .to_bits();
                    }
                    2 => {
                        let b = xmm_src(regs, mem, src, &m)?;
                        let (l0, h0) = crate::sse::split_f64(if is_max {
                            crate::sse::max_f64(
                                crate::sse::f64_of(a[0], a[1]),
                                crate::sse::f64_of(b[0], b[1]),
                            )
                        } else {
                            crate::sse::min_f64(
                                crate::sse::f64_of(a[0], a[1]),
                                crate::sse::f64_of(b[0], b[1]),
                            )
                        });
                        let (l1, h1) = crate::sse::split_f64(if is_max {
                            crate::sse::max_f64(
                                crate::sse::f64_of(a[2], a[3]),
                                crate::sse::f64_of(b[2], b[3]),
                            )
                        } else {
                            crate::sse::min_f64(
                                crate::sse::f64_of(a[2], a[3]),
                                crate::sse::f64_of(b[2], b[3]),
                            )
                        });
                        regs.xmm[dst as usize] = [l0, h0, l1, h1];
                    }
                    _ => {
                        let y = f64_src(regs, mem, src, &m)?;
                        let x = crate::sse::f64_of(a[0], a[1]);
                        let (l, h) = crate::sse::split_f64(if is_max {
                            crate::sse::max_f64(x, y)
                        } else {
                            crate::sse::min_f64(x, y)
                        });
                        regs.xmm[dst as usize][0] = l;
                        regs.xmm[dst as usize][1] = h;
                    }
                }
            }
            Sse::SqrtFp {
                dst,
                src,
                mem: m,
                kind,
            } => match kind {
                0 => {
                    let b = xmm_src(regs, mem, src, &m)?;
                    let mut out = [0u32; 4];
                    for i in 0..4 {
                        out[i] = crate::sse::sqrt_f32(f32::from_bits(b[i])).to_bits();
                    }
                    regs.xmm[dst as usize] = out;
                }
                1 => {
                    let y = f32_src(regs, mem, src, &m)?;
                    regs.xmm[dst as usize][0] = crate::sse::sqrt_f32(y).to_bits();
                }
                2 => {
                    let b = xmm_src(regs, mem, src, &m)?;
                    let (l0, h0) =
                        crate::sse::split_f64(crate::sse::sqrt_f64(crate::sse::f64_of(b[0], b[1])));
                    let (l1, h1) =
                        crate::sse::split_f64(crate::sse::sqrt_f64(crate::sse::f64_of(b[2], b[3])));
                    regs.xmm[dst as usize] = [l0, h0, l1, h1];
                }
                _ => {
                    let y = f64_src(regs, mem, src, &m)?;
                    let (l, h) = crate::sse::split_f64(crate::sse::sqrt_f64(y));
                    regs.xmm[dst as usize][0] = l;
                    regs.xmm[dst as usize][1] = h;
                }
            },
            Sse::RsqrtRcp {
                dst,
                src,
                mem: m,
                is_rcp,
                scalar,
            } => {
                let f = |x: f32| {
                    if is_rcp {
                        crate::sse::rcp_f32(x)
                    } else {
                        crate::sse::rsqrt_f32(x)
                    }
                };
                if scalar {
                    let y = f32_src(regs, mem, src, &m)?;
                    regs.xmm[dst as usize][0] = f(y).to_bits();
                } else {
                    let b = xmm_src(regs, mem, src, &m)?;
                    let mut out = [0u32; 4];
                    for i in 0..4 {
                        out[i] = f(f32::from_bits(b[i])).to_bits();
                    }
                    regs.xmm[dst as usize] = out;
                }
            }
            Sse::MovLps {
                dst,
                src,
                mem: m,
                high,
                store,
            } => {
                if store {
                    // Store de 64 bits (metade baixa ou alta da fonte).
                    // O decoder sempre fornece `mem` aqui.
                    if let Some(m) = m {
                        let addr = effective_address_seg(&m, regs);
                        let v = regs.xmm[src as usize];
                        let (lo, hi) = if high { (v[2], v[3]) } else { (v[0], v[1]) };
                        mem.write_u32(addr, lo)?;
                        mem.write_u32(addr.wrapping_add(4), hi)?;
                    }
                } else if let Some(m) = m {
                    // Load de 64 bits; a outra metade é preservada.
                    let addr = effective_address_seg(&m, regs);
                    let lo = mem.read_u32(addr)?;
                    let hi = mem.read_u32(addr.wrapping_add(4))?;
                    if high {
                        regs.xmm[dst as usize][2] = lo;
                        regs.xmm[dst as usize][3] = hi;
                    } else {
                        regs.xmm[dst as usize][0] = lo;
                        regs.xmm[dst as usize][1] = hi;
                    }
                } else {
                    // reg-reg `movlhps`: dst[2..3] = src[0..1].
                    regs.xmm[dst as usize][2] = regs.xmm[src as usize][0];
                    regs.xmm[dst as usize][3] = regs.xmm[src as usize][1];
                }
            }
            Sse::Pextrw {
                dst_gpr,
                src,
                imm,
                mmx,
            } => {
                let word = if mmx {
                    let v = regs.mm[src as usize];
                    ((v >> (16 * ((imm & 3) as u64))) & 0xFFFF) as u32
                } else {
                    let x = regs.xmm[src as usize];
                    let idx = (imm & 7) as usize;
                    let w = x[idx / 2];
                    (w >> (16 * (idx % 2))) & 0xFFFF
                };
                Self::gpr_set(regs, dst_gpr, word);
            }
            Sse::Pinsrw {
                dst,
                src_gpr,
                mem: m,
                imm,
                mmx,
            } => {
                let v = if let Some(m) = m {
                    let addr = effective_address_seg(&m, regs);
                    mem.read_u16(addr)? as u32
                } else {
                    Self::gpr_get(regs, src_gpr) & 0xFFFF
                };
                if mmx {
                    let idx = (imm & 3) as u64;
                    let cur = regs.mm[dst as usize];
                    let mask = !(0xFFFFu64 << (16 * idx));
                    regs.mm[dst as usize] = (cur & mask) | ((v as u64) << (16 * idx));
                } else {
                    let idx = (imm & 7) as usize;
                    let d = idx / 2;
                    let shift = 16 * (idx % 2);
                    let cur = regs.xmm[dst as usize][d];
                    regs.xmm[dst as usize][d] =
                        (cur & !(0xFFFF << shift)) | ((v & 0xFFFF) << shift);
                }
            }
            Sse::Pshuf {
                dst,
                src,
                mem: m,
                imm,
                kind,
            } => {
                match kind {
                    // `pshufw`: 4 words do `mm` fonte.
                    0 => {
                        let v = mm_src(regs, mem, src, &m)?;
                        let mut out = [0u8; 8];
                        crate::sse::pshuf_bytes(&mut out, &v.to_le_bytes(), imm, 2);
                        regs.mm[dst as usize] = u64::from_le_bytes(out);
                    }
                    // `pshufd`: 4 dwords do `xmm` fonte.
                    1 => {
                        let b = xmm_src(regs, mem, src, &m)?;
                        let mut out = [0u32; 4];
                        for i in 0..4 {
                            out[i] = b[((imm >> (2 * i)) & 3) as usize];
                        }
                        regs.xmm[dst as usize] = out;
                    }
                    // `pshuflw`: words baixas embaralhadas; altas
                    // preservadas do destino.
                    2 => {
                        let b = xmm_src(regs, mem, src, &m)?;
                        let mut sb = [0u8; 8];
                        for i in 0..2 {
                            sb[i * 4..i * 4 + 4].copy_from_slice(&b[i].to_le_bytes());
                        }
                        let mut out = [0u8; 8];
                        crate::sse::pshuf_bytes(&mut out, &sb, imm, 2);
                        regs.xmm[dst as usize][0] =
                            u32::from_le_bytes(out[0..4].try_into().unwrap());
                        regs.xmm[dst as usize][1] =
                            u32::from_le_bytes(out[4..8].try_into().unwrap());
                    }
                    // `pshufhw`: words altas embaralhadas; baixas
                    // preservadas do destino.
                    _ => {
                        let b = xmm_src(regs, mem, src, &m)?;
                        let mut sb = [0u8; 8];
                        for i in 0..2 {
                            sb[i * 4..i * 4 + 4].copy_from_slice(&b[i + 2].to_le_bytes());
                        }
                        let mut out = [0u8; 8];
                        crate::sse::pshuf_bytes(&mut out, &sb, imm, 2);
                        regs.xmm[dst as usize][2] =
                            u32::from_le_bytes(out[0..4].try_into().unwrap());
                        regs.xmm[dst as usize][3] =
                            u32::from_le_bytes(out[4..8].try_into().unwrap());
                    }
                }
            }
            Sse::PshiftDQ { dst, imm, left } => {
                let v = regs.xmm[dst as usize];
                let mut bytes = [0u8; 16];
                for i in 0..4 {
                    bytes[i * 4..i * 4 + 4].copy_from_slice(&v[i].to_le_bytes());
                }
                let n = imm as usize;
                let mut out = [0u8; 16];
                if n < 16 {
                    if left {
                        out[n..16].copy_from_slice(&bytes[0..16 - n]);
                    } else {
                        out[0..16 - n].copy_from_slice(&bytes[n..16]);
                    }
                }
                for i in 0..4 {
                    regs.xmm[dst as usize][i] =
                        u32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap());
                }
            }
            Sse::PshiftReg {
                dst,
                src,
                mem: m,
                op,
                size,
                mmx,
            } => {
                // Count = valor de 64 bits da fonte (limitado a 255 —
                // acima do tamanho do elemento o resultado já é
                // 0/preenchido, igual para qualquer count maior).
                let cnt = if mmx {
                    let v = mm_src(regs, mem, src, &m)?;
                    v.min(255) as u8
                } else {
                    let b = xmm_src(regs, mem, src, &m)?;
                    ((b[0] as u64) | ((b[1] as u64) << 32)).min(255) as u8
                };
                if mmx {
                    let a = regs.mm[dst as usize];
                    let mut out = [0u8; 8];
                    crate::sse::pshift_bytes(&mut out, &a.to_le_bytes(), cnt, op, size as usize);
                    regs.mm[dst as usize] = u64::from_le_bytes(out);
                } else {
                    let a = regs.xmm[dst as usize];
                    let mut ab = [0u8; 16];
                    for i in 0..4 {
                        ab[i * 4..i * 4 + 4].copy_from_slice(&a[i].to_le_bytes());
                    }
                    let mut out = [0u8; 16];
                    crate::sse::pshift_bytes(&mut out, &ab, cnt, op, size as usize);
                    for i in 0..4 {
                        regs.xmm[dst as usize][i] =
                            u32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap());
                    }
                }
            }
            Sse::Pavg {
                dst,
                src,
                mem: m,
                size,
                mmx,
            } => {
                if mmx {
                    let b = mm_src(regs, mem, src, &m)?;
                    let a = regs.mm[dst as usize];
                    let mut out = [0u8; 8];
                    crate::sse::pavg_bytes(
                        &mut out,
                        &a.to_le_bytes(),
                        &b.to_le_bytes(),
                        size as usize,
                    );
                    regs.mm[dst as usize] = u64::from_le_bytes(out);
                } else {
                    let b = xmm_src(regs, mem, src, &m)?;
                    let a = regs.xmm[dst as usize];
                    let mut ab = [0u8; 16];
                    let mut bb = [0u8; 16];
                    for i in 0..4 {
                        ab[i * 4..i * 4 + 4].copy_from_slice(&a[i].to_le_bytes());
                        bb[i * 4..i * 4 + 4].copy_from_slice(&b[i].to_le_bytes());
                    }
                    let mut out = [0u8; 16];
                    crate::sse::pavg_bytes(&mut out, &ab, &bb, size as usize);
                    for i in 0..4 {
                        regs.xmm[dst as usize][i] =
                            u32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap());
                    }
                }
            }
            Sse::MovdGpr { dst, src_gpr } => {
                regs.xmm[dst as usize] = [Self::gpr_get(regs, src_gpr), 0, 0, 0];
            }
            Sse::MovdToGpr { dst_gpr, src } => {
                Self::gpr_set(regs, dst_gpr, regs.xmm[src as usize][0]);
            }
            Sse::MovdStore { src, mem: m } => {
                let addr = effective_address_seg(&m, regs);
                mem.write_u32(addr, regs.xmm[src as usize][0])?;
            }
            Sse::MovQ2 { dst, src, to_xmm } => {
                if to_xmm {
                    // `movq2dq`: xmm = zero-ext(mm).
                    let v = regs.mm[src as usize];
                    regs.xmm[dst as usize] = [v as u32, (v >> 32) as u32, 0, 0];
                } else {
                    // `movdq2q`: mm = low64(xmm).
                    let x = regs.xmm[src as usize];
                    regs.mm[dst as usize] = (x[0] as u64) | ((x[1] as u64) << 32);
                }
            }
            Sse::MovqXmm {
                dst,
                src_xmm,
                mem: m,
            } => {
                if let Some(m) = m {
                    let addr = effective_address_seg(&m, regs);
                    regs.xmm[dst as usize] = [
                        mem.read_u32(addr)?,
                        mem.read_u32(addr.wrapping_add(4))?,
                        0,
                        0,
                    ];
                } else if let Some(s) = src_xmm {
                    regs.xmm[dst as usize] =
                        [regs.xmm[s as usize][0], regs.xmm[s as usize][1], 0, 0];
                }
            }
            Sse::ThreeDNow {
                dst,
                src,
                mem: m,
                op,
            } => {
                let b = mm_src(regs, mem, src, &m)?;
                let a = regs.mm[dst as usize];
                regs.mm[dst as usize] = crate::sse::dnow_op(op, a, b);
            }
            Sse::Fxsave(m) => {
                self.fxsave(mem, regs, &m)?;
            }
            Sse::Fxrstor(m) => {
                self.fxrstor(mem, regs, &m)?;
            }
            // Fences, prefetch e clflush são no-ops no modelo de memória
            // do emulador (sem modelo de cache, sem reordenação).
            Sse::HaddSub {
                dst,
                src,
                mem: m,
                op,
            } => {
                // ACHADO-001 (SSE3): hadd/hsub somam/subtraem pares
                // adjacentes de cada operando; addsub alterna -/+.
                let a = regs.xmm[dst as usize];
                let b = xmm_src(regs, mem, src, &m)?;
                let f = |x: u32| f32::from_bits(x);
                let d = |x: [u32; 4], i: usize| crate::sse::f64_of(x[i], x[i + 1]);
                regs.xmm[dst as usize] = match op {
                    0 => [
                        (f(a[0]) + f(a[1])).to_bits(),
                        (f(a[2]) + f(a[3])).to_bits(),
                        (f(b[0]) + f(b[1])).to_bits(),
                        (f(b[2]) + f(b[3])).to_bits(),
                    ],
                    2 => [
                        (f(a[0]) - f(a[1])).to_bits(),
                        (f(a[2]) - f(a[3])).to_bits(),
                        (f(b[0]) - f(b[1])).to_bits(),
                        (f(b[2]) - f(b[3])).to_bits(),
                    ],
                    4 => [
                        (f(a[0]) - f(b[0])).to_bits(),
                        (f(a[1]) + f(b[1])).to_bits(),
                        (f(a[2]) - f(b[2])).to_bits(),
                        (f(a[3]) + f(b[3])).to_bits(),
                    ],
                    1 | 3 => {
                        let (x, y) = if op == 1 {
                            (d(a, 0) + d(a, 2), d(b, 0) + d(b, 2))
                        } else {
                            (d(a, 0) - d(a, 2), d(b, 0) - d(b, 2))
                        };
                        let (l0, h0) = crate::sse::split_f64(x);
                        let (l1, h1) = crate::sse::split_f64(y);
                        [l0, h0, l1, h1]
                    }
                    _ => {
                        // addsubpd
                        let (l0, h0) = crate::sse::split_f64(d(a, 0) - d(b, 0));
                        let (l1, h1) = crate::sse::split_f64(d(a, 2) + d(b, 2));
                        [l0, h0, l1, h1]
                    }
                };
            }
            Sse::MovDup {
                dst,
                src,
                mem: m,
                kind,
            } => {
                // ACHADO-001 (SSE3). Da memória, movddup lê só m64
                // (não faulta nos 8 bytes seguintes como um load128).
                let s = if kind == 2 {
                    if let Some(m) = &m {
                        let addr = effective_address_seg(m, regs);
                        [
                            mem.read_u32(addr)?,
                            mem.read_u32(addr.wrapping_add(4))?,
                            0,
                            0,
                        ]
                    } else {
                        regs.xmm[src as usize]
                    }
                } else {
                    xmm_src(regs, mem, src, &m)?
                };
                regs.xmm[dst as usize] = match kind {
                    0 => [s[0], s[0], s[2], s[2]], // movsldup
                    1 => [s[1], s[1], s[3], s[3]], // movshdup
                    _ => [s[0], s[1], s[0], s[1]], // movddup
                };
            }
            Sse::MaskMov { src, mask, mmx } => {
                // Store mascarado em [EDI]: só os bytes cuja máscara
                // tem o MSB setado são escritos.
                let (data, msk, n): ([u8; 16], [u8; 16], usize) = if mmx {
                    let mut d = [0u8; 16];
                    let mut k = [0u8; 16];
                    d[..8].copy_from_slice(&regs.mm[src as usize].to_le_bytes());
                    k[..8].copy_from_slice(&regs.mm[mask as usize].to_le_bytes());
                    (d, k, 8)
                } else {
                    let mut d = [0u8; 16];
                    let mut k = [0u8; 16];
                    for i in 0..4 {
                        d[i * 4..i * 4 + 4]
                            .copy_from_slice(&regs.xmm[src as usize][i].to_le_bytes());
                        k[i * 4..i * 4 + 4]
                            .copy_from_slice(&regs.xmm[mask as usize][i].to_le_bytes());
                    }
                    (d, k, 16)
                };
                for i in 0..n {
                    if msk[i] & 0x80 != 0 {
                        mem.write_u8(regs.edi.wrapping_add(i as u32), data[i])?;
                    }
                }
            }
            Sse::Fence | Sse::Prefetch | Sse::Clflush | Sse::Other => {}
        }
        Ok(())
    }

    /// FXSAVE (0F AE /0): grava o estado x87/SSE em 512 bytes (layout
    /// Intel SDM Tab. 10-1). Não modifica o estado da FPU. Não há
    /// enforcement de alinhamento de 16 bytes (não há mecanismo #GP no
    /// emulador — desvio documentado). Os bytes reservados 288–511 não
    /// são tocados. O ponteiro do guest é validado pelos acessos
    /// `read/write_u*` (falha se não mapeado).
    fn fxsave(
        &mut self,
        mem: &mut dyn GuestMemory,
        regs: &Registers,
        m: &MemOperand,
    ) -> EmuResult<()> {
        let addr = effective_address_seg(m, regs);
        // FSW com os bits TOP (11–13) compostos do `top` vivo — o campo
        // `status` não os mantém em sincronia.
        let fsw = (self.fpu.status & !0x3800) | (((self.fpu.top as u16) & 7) << 11);
        let mut ftw: u8 = 0;
        for i in 0..8u8 {
            if self.fpu.is_empty(i) {
                ftw |= 1 << i;
            }
        }
        mem.write_u16(addr, self.fpu.control)?;
        mem.write_u16(addr + 2, fsw)?;
        mem.write_u8(addr + 4, ftw)?;
        mem.write_u8(addr + 5, 0)?;
        mem.write_u16(addr + 6, self.fpu.opcode)?;
        mem.write_u32(addr + 8, self.fpu.ip)?;
        mem.write_u16(addr + 12, 0)?; // FCS — seletor (modelo flat: 0)
        mem.write_u16(addr + 14, 0)?;
        mem.write_u32(addr + 16, self.fpu.data_ptr)?;
        mem.write_u16(addr + 20, 0)?; // FDS
        mem.write_u16(addr + 22, 0)?;
        mem.write_u32(addr + 24, regs.mxcsr)?;
        mem.write_u32(addr + 28, 0x0000_FFFF)?; // MXCSR_MASK
                                                // ST0..ST7 (16 bytes cada; 10 bytes de f80 + 6 reservados = 0),
                                                // em ordem lógica da pilha (st(0) primeiro).
        for i in 0..8u8 {
            let (mant, exp) = crate::x87::f64_to_f80(self.fpu.st(i));
            let base = addr + 32 + 16 * i as u32;
            mem.write_u32(base, mant as u32)?;
            mem.write_u32(base + 4, (mant >> 32) as u32)?;
            mem.write_u16(base + 8, exp)?;
            mem.write_u32(base + 10, 0)?;
            mem.write_u16(base + 14, 0)?;
        }
        // XMM0..XMM7.
        for i in 0..8usize {
            let base = addr + 160 + 16 * i as u32;
            for j in 0..4 {
                mem.write_u32(base + 4 * j as u32, regs.xmm[i][j])?;
            }
        }
        Ok(())
    }

    /// FXRSTOR (0F AE /1): restaura o estado x87/SSE de 512 bytes. O
    /// MXCSR é mascarado para 0xFFFF (o hardware daria #GP em bits
    /// reservados; aqui somos lenientes — desvio documentado). O FTW
    /// abreviado (1 bit por registrador: 1 = vazio) restaura as tags.
    fn fxrstor(
        &mut self,
        mem: &mut dyn GuestMemory,
        regs: &mut Registers,
        m: &MemOperand,
    ) -> EmuResult<()> {
        let addr = effective_address_seg(m, regs);
        let fcw = mem.read_u16(addr)?;
        let fsw = mem.read_u16(addr + 2)?;
        let ftw = mem.read_u8(addr + 4)?;
        let fop = mem.read_u16(addr + 6)?;
        let fip = mem.read_u32(addr + 8)?;
        let fdp = mem.read_u32(addr + 16)?;
        let mxcsr = mem.read_u32(addr + 24)?;
        regs.mxcsr = mxcsr & 0xFFFF;
        self.fpu.control = fcw;
        self.fpu.status = fsw;
        self.fpu.top = ((fsw >> 11) & 7) as u8;
        self.fpu.opcode = fop;
        self.fpu.ip = fip;
        self.fpu.data_ptr = fdp;
        for i in 0..8u8 {
            let base = addr + 32 + 16 * i as u32;
            let mant = (mem.read_u32(base)? as u64) | ((mem.read_u32(base + 4)? as u64) << 32);
            let exp = mem.read_u16(base + 8)?;
            if ftw & (1 << i) != 0 {
                self.fpu.free(i);
            } else {
                self.fpu.set_st(i, crate::x87::f80_to_f64(mant, exp));
            }
        }
        for i in 0..8usize {
            let base = addr + 160 + 16 * i as u32;
            for j in 0..4 {
                regs.xmm[i][j] = mem.read_u32(base + 4 * j as u32)?;
            }
        }
        Ok(())
    }

    /// Executa uma instrução x87.
    fn exec_x87(
        &mut self,
        x: crate::x87::X87,
        regs: &mut Registers,
        mem: &mut dyn GuestMemory,
    ) -> EmuResult<()> {
        use crate::x87::X87;
        let fpu = &mut self.fpu;
        match x {
            X87::Load { mem: m, kind } => {
                let v = read_x87(mem, regs, &m, kind)?;
                fpu.push(v);
            }
            X87::Store {
                mem: m,
                kind,
                integer,
            } => {
                let v = fpu.st(0);
                write_x87(mem, regs, &m, kind, v, integer)?;
            }
            X87::StorePop {
                mem: m,
                kind,
                integer,
            } => {
                let v = fpu.st(0);
                write_x87(mem, regs, &m, kind, v, integer)?;
                fpu.pop();
            }
            X87::BinaryMem {
                op,
                mem: m,
                kind,
                pop,
            } => {
                let b = read_x87(mem, regs, &m, kind)?;
                let a = fpu.st(0);
                let r = crate::x87::Fpu::apply(op, a, b);
                fpu.set_st(0, r);
                if pop {
                    fpu.pop();
                }
            }
            X87::CompareMem { mem: m, kind, pop } => {
                let src = read_x87(mem, regs, &m, kind)?;
                // x86: `fcom`/`fcomp m` compara **`ST(0)` com o operando de
                // memória** (`flags = cmp(st0, mem)`). O código anterior
                // empilhava o operando e comparava `st(0)` com `st(1)`, o que
                // computava `cmp(mem, st0)` — **invertia** C0/C3 e fazia o laço
                // temporal do Madagascar (`0x57402d`) girar para sempre.
                let st0 = fpu.st(0);
                fpu.compare_with(st0, src);
                if pop {
                    fpu.pop();
                }
            }
            X87::BinarySt { op, i, pop } => {
                let b = fpu.st(i);
                let a = fpu.st(0);
                let r = crate::x87::Fpu::apply(op, a, b);
                fpu.set_st(0, r);
                if pop {
                    fpu.pop();
                }
            }
            X87::BinaryStDest { op, i, rev } => {
                let a = if rev { fpu.st(0) } else { fpu.st(i) };
                let b = if rev { fpu.st(i) } else { fpu.st(0) };
                let r = crate::x87::Fpu::apply(op, a, b);
                fpu.set_st(i, r);
            }
            X87::BinaryStRev { op, i, pop } => {
                let b = fpu.st(i);
                let a = fpu.st(0);
                let r = crate::x87::Fpu::apply(op, b, a);
                if pop {
                    // Forma `fsubp/fdivp`: resultado vai para st(1), depois pop.
                    fpu.set_st(1, r);
                    fpu.pop();
                } else {
                    fpu.set_st(0, r);
                }
            }
            X87::CompareSt { i, pops } => {
                fpu.compare(i);
                for _ in 0..pops {
                    fpu.pop();
                }
            }
            X87::UCompareSt { i, pops } => {
                fpu.compare(i);
                for _ in 0..pops {
                    fpu.pop();
                }
            }
            X87::CompareInt { i, pop, .. } => {
                let ord = fpu.compare(i);
                // fcomi/fucomi afetam ZF/PF/CF como as instruções inteiras.
                let (cf, zf, pf) = match ord {
                    std::cmp::Ordering::Greater => (false, false, false),
                    std::cmp::Ordering::Less => (true, false, false),
                    std::cmp::Ordering::Equal => (false, true, false),
                };
                set_cf(&mut regs.eflags, cf);
                set_of(&mut regs.eflags, false);
                set_flag(regs, EFlags::ZF, zf);
                set_flag(regs, EFlags::PF, pf);
                if pop {
                    fpu.pop();
                }
            }
            X87::LoadSt(i) => {
                let v = fpu.st(i);
                fpu.push(v);
            }
            X87::Exchange(i) => fpu.exchange(i),
            X87::StoreSt { i, pop } => {
                let v = fpu.st(0);
                if i != 0 {
                    fpu.set_st(i, v);
                }
                if pop {
                    fpu.pop();
                }
            }
            X87::Free(i) => fpu.free(i),
            X87::LoadConst(k) => {
                let v = match k {
                    1 => 1.0,
                    2 => std::f64::consts::LOG2_10,
                    3 => std::f64::consts::LOG2_E,
                    4 => std::f64::consts::PI,
                    5 => std::f64::consts::LOG10_2,
                    6 => std::f64::consts::LN_2,
                    _ => 0.0,
                };
                fpu.push(v);
            }
            X87::Neg => {
                let v = -fpu.st(0);
                fpu.set_st(0, v);
            }
            X87::Abs => {
                let v = fpu.st(0).abs();
                fpu.set_st(0, v);
            }
            X87::Sqrt => {
                let v = fpu.st(0).sqrt();
                fpu.set_st(0, v);
            }
            X87::Round => {
                let v = fpu.st(0).round();
                fpu.set_st(0, v);
            }
            X87::Scale => {
                // `fscale`: st(0) = st(0) * 2^trunc(st(1)), sem pop. O código
                // anterior computava st(1) * 2^st(0) com pop — operandos
                // trocados (a rotina de `exp` do CRT em 0x55e410 usa `f2xm1`
                // + `fscale` juntas, então o erro contaminava o resultado).
                let e = fpu.st(1).trunc();
                let v = fpu.st(0) * e.exp2();
                fpu.set_st(0, v);
            }
            X87::Atan2 => {
                // `fpatan`: st(1) = atan2(st(1), st(0)); pop. `atan2(y, x)`
                // do Rust é exatamente `atan2(st1, st0)` — o ângulo que o
                // jogo usa em 0x420e50 (`atan2(dX, dx)`, com dX em st1).
                let r = fpu.st(1).atan2(fpu.st(0));
                fpu.set_st(1, r);
                fpu.pop();
            }
            X87::Tan => {
                // `fptan`: st(0) = tan(st(0)); push 1.0.
                let v = fpu.st(0).tan();
                fpu.set_st(0, v);
                fpu.push(1.0);
            }
            X87::Sin => {
                let v = fpu.st(0).sin();
                fpu.set_st(0, v);
            }
            X87::Cos => {
                let v = fpu.st(0).cos();
                fpu.set_st(0, v);
            }
            X87::SinCos => {
                // `fsincos`: st(0) = sin(st(0)); push cos(st(0)).
                let (s, c) = (fpu.st(0).sin(), fpu.st(0).cos());
                fpu.set_st(0, s);
                fpu.push(c);
            }
            X87::Yl2x => {
                // `fyl2x`: st(1) = st(1) * log2(st(0)); pop.
                let r = fpu.st(1) * fpu.st(0).log2();
                fpu.set_st(1, r);
                fpu.pop();
            }
            X87::F2xm1 => {
                // `f2xm1`: st(0) = 2^st(0) - 1.
                let v = fpu.st(0).exp2() - 1.0;
                fpu.set_st(0, v);
            }
            X87::Prem => {
                // `fprem`: resto truncado (como o `%` do Rust / `fmod` do C);
                // o laço `fstsw; sahf; jp` do CRT testa o C2, que é 0 porque
                // a redução é completa de uma só vez.
                let (x, y) = (fpu.st(0), fpu.st(1));
                let q = (x / y).trunc();
                let r = x % y;
                fpu.set_st(0, r);
                fpu.set_prem_flags(prem_quotient_bits(q));
            }
            X87::Prem1 => {
                // `fprem1`: resto IEEE — quociente arredondado para o inteiro
                // mais próximo (meio para par), `r = x - n*y`.
                let (x, y) = (fpu.st(0), fpu.st(1));
                let q = (x / y).round_ties_even();
                let r = x - q * y;
                fpu.set_st(0, r);
                fpu.set_prem_flags(prem_quotient_bits(q));
            }
            X87::Test => fpu.test(),
            X87::Examine => fpu.examine(),
            X87::ComparePop2 => {
                fpu.compare(1);
                fpu.pop();
                fpu.pop();
            }
            X87::BinaryPAdd(i) => store_pop_binary(fpu, crate::x87::BinOp::Add, i),
            X87::BinaryPMul(i) => store_pop_binary(fpu, crate::x87::BinOp::Mul, i),
            // `fsubrp`/`fdivrp`: `st(i) = st(0) - st(i)` / `st(0) / st(i)`.
            X87::BinaryPSubR(i) => store_pop_binary(fpu, crate::x87::BinOp::Sub, i),
            // `fsubp`/`fdivp`: `st(i) = st(i) - st(0)` / `st(i) / st(0)`.
            X87::BinaryPSub(i) => store_pop_binary_rev(fpu, crate::x87::BinOp::Sub, i),
            X87::BinaryPDivR(i) => store_pop_binary(fpu, crate::x87::BinOp::Div, i),
            X87::BinaryPDiv(i) => store_pop_binary_rev(fpu, crate::x87::BinOp::Div, i),
            X87::StoreStatusAx => {
                // `fnstsw ax`: AX recebe o **status word** inteiro —
                // `AL=status[7:0]`, `AH=status[15:8]`. Como C0..C3 são os bits
                // 8,9,10,14, eles caem no **AH**. O código anterior gravava
                // `status & 0xFF` (byte baixo, só flags de exceção) em AH, então
                // `testb $0x5,%ah`/`testb $0x41,%ah` liam sempre 0 e os laços
                // temporais do jogo (`0x574039`, `0x57426e`) nunca saíam.
                let st = fpu.status;
                regs.eax = (regs.eax & 0xFFFF_0000) | (st as u32);
            }
            X87::StoreStatusMem(m) => {
                let st = fpu.status;
                let addr = effective_address_seg(&m, regs);
                mem.write_u16(addr, st)?;
            }
            X87::StoreControlMem(m) => {
                let cw = fpu.control;
                let addr = effective_address_seg(&m, regs);
                mem.write_u16(addr, cw)?;
            }
            X87::LoadControlMem(m) => {
                let addr = effective_address_seg(&m, regs);
                fpu.control = mem.read_u16(addr)?;
            }
            X87::IncStp => fpu.top = fpu.top.wrapping_add(1) & 7,
            X87::DecStp => fpu.top = fpu.top.wrapping_sub(1) & 7,
            X87::Nop => {}
        }
        Ok(())
    }

    /// Executa uma instrução de string, aplicando REP se presente.
    fn exec_string(
        &mut self,
        insn: Insn,
        size: u8,
        rep: u8,
        regs: &mut Registers,
        mem: &mut dyn GuestMemory,
    ) -> EmuResult<()> {
        let df = regs.eflags & EFlags::DF.bits() != 0;
        let step = size as u32;
        let delta = |i: &mut u32| {
            if df {
                *i = i.wrapping_sub(step);
            } else {
                *i = i.wrapping_add(step);
            }
        };
        let loop_count = if rep != 0 {
            regs.ecx
        } else if regs.ecx == 0 && matches!(insn, Insn::Movs(..) | Insn::Stos(..) | Insn::Lods(..))
        {
            // Sem REP: executa uma vez mesmo se ecx=0.
            1
        } else {
            1
        };
        let mut remaining = loop_count;
        while remaining > 0 {
            match insn {
                Insn::Movs(..) => {
                    let v = Self::read_mem_size(mem, regs.esi, size)?;
                    Self::write_mem_size(mem, regs.edi, size, v)?;
                    delta(&mut regs.esi);
                    delta(&mut regs.edi);
                }
                Insn::Stos(..) => {
                    let v = if size == 4 {
                        regs.eax
                    } else {
                        regs.eax & mask(size)
                    };
                    Self::write_mem_size(mem, regs.edi, size, v)?;
                    delta(&mut regs.edi);
                }
                Insn::Lods(..) => {
                    let v = Self::read_mem_size(mem, regs.esi, size)?;
                    regs.eax = if size == 4 {
                        v
                    } else {
                        (regs.eax & !mask(size)) | (v & mask(size))
                    };
                    delta(&mut regs.esi);
                }
                Insn::Scas(..) => {
                    let a = regs.eax & mask(size);
                    let b = Self::read_mem_size(mem, regs.edi, size)?;
                    set_add_sub_flags(&mut regs.eflags, a, b, a.wrapping_sub(b), size, true);
                    delta(&mut regs.edi);
                }
                Insn::Cmps(..) => {
                    let a = Self::read_mem_size(mem, regs.esi, size)?;
                    let b = Self::read_mem_size(mem, regs.edi, size)?;
                    set_add_sub_flags(&mut regs.eflags, a, b, a.wrapping_sub(b), size, true);
                    delta(&mut regs.esi);
                    delta(&mut regs.edi);
                }
                _ => {}
            }
            remaining -= 1;
            if rep != 0 {
                regs.ecx = regs.ecx.wrapping_sub(1);
                // REPE/REPNE param quando ZF não bate (scas/cmps).
                if rep == 0xF3
                    && matches!(insn, Insn::Scas(..) | Insn::Cmps(..))
                    && regs.eflags & EFlags::ZF.bits() == 0
                {
                    break;
                }
                if rep == 0xF2
                    && matches!(insn, Insn::Scas(..) | Insn::Cmps(..))
                    && regs.eflags & EFlags::ZF.bits() != 0
                {
                    break;
                }
                if regs.ecx == 0 {
                    break;
                }
            }
        }
        Ok(())
    }

    fn read_mem_size(mem: &mut dyn GuestMemory, addr: u32, size: u8) -> EmuResult<u32> {
        match size {
            1 => mem.read_u8(addr).map(u32::from),
            2 => mem.read_u16(addr).map(u32::from),
            _ => mem.read_u32(addr),
        }
    }

    fn write_mem_size(mem: &mut dyn GuestMemory, addr: u32, size: u8, v: u32) -> EmuResult<()> {
        match size {
            1 => mem.write_u8(addr, v as u8),
            2 => mem.write_u16(addr, v as u16),
            _ => mem.write_u32(addr, v),
        }
    }

    fn set_of_cf(regs: &mut Registers, ovf: bool) {
        set_cf(&mut regs.eflags, ovf);
        set_of(&mut regs.eflags, ovf);
    }
}

fn mul_overflow(a: i64, b: i64) -> (i64, bool) {
    let p = a.wrapping_mul(b);
    (p, p != (p as i32 as i64))
}

fn sign_extend(v: u32, size: u8) -> i32 {
    match size {
        1 => v as u8 as i8 as i32,
        2 => v as u16 as i16 as i32,
        _ => v as i32,
    }
}

fn operand_size(op: &Operand) -> u8 {
    match op {
        Operand::Reg32(_) => 4,
        Operand::Reg16(_) => 2,
        Operand::Reg8(_) => 1,
        Operand::Mem(m) => m.size,
        Operand::Imm(_, sz) => *sz,
    }
}

fn set_cf(flags: &mut u32, on: bool) {
    if on {
        *flags |= EFlags::CF.bits();
    } else {
        *flags &= !EFlags::CF.bits();
    }
}

fn set_of(flags: &mut u32, on: bool) {
    if on {
        *flags |= EFlags::OF.bits();
    } else {
        *flags &= !EFlags::OF.bits();
    }
}

impl CpuBackend for Interpreter {
    fn step(&mut self, regs: &mut Registers, mem: &mut dyn GuestMemory) -> EmuResult<StepResult> {
        let mut bytes = [0u8; 15];
        mem.read(regs.eip, &mut bytes)?;
        let (insn, len) = match decode(&bytes, regs) {
            Ok(v) => v,
            Err(_) => return Ok(StepResult::Unimplemented { len: 1, bytes }),
        };
        regs.eip = regs.eip.wrapping_add(len as u32);
        self.exec(insn, regs, &mut *mem)
    }

    fn run(
        &mut self,
        regs: &mut Registers,
        mem: &mut dyn GuestMemory,
        budget: u64,
    ) -> EmuResult<(u64, StepResult)> {
        let mut n = 0u64;
        while n < budget {
            match self.step(regs, mem)? {
                StepResult::Continue => n += 1,
                other => return Ok((n + 1, other)),
            }
        }
        Ok((n, StepResult::Continue))
    }

    fn name(&self) -> &'static str {
        "interp"
    }
}

/// Endereço de `eip` após a instrução atual (auxiliar para o `Machine`).
pub fn current_eip(regs: &Registers) -> Address {
    regs.eip
}
