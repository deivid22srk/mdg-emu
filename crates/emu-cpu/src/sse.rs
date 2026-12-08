//! Registradores e operações SSE/SSE2 (subconjunto).
//!
//! Implementa os `mov*` de 128 bits, `movd`/`movq`, cópia de memória,
//! `pxor`, `xorps`, `cmpxchg8b` e as conversões/saturações mais comuns.

use crate::decode::MemOperand;
use emu_api::cpu::Registers;

/// Uma instrução SSE decodificada.
#[derive(Debug, Clone, Copy)]
pub enum Sse {
    /// `movaps`/`movups`/`movapd`/`movupd`: carrega 128 bits de memória.
    Load {
        dst: u8,
        mem: MemOperand,
        prefix: u8,
    },
    /// `movaps`/... store.
    Store {
        src: u8,
        mem: MemOperand,
        prefix: u8,
    },
    /// `movaps xmm,xmm` (reg-reg).
    MovReg {
        dst: u8,
        src: u8,
    },
    /// `movd`/`movq`.
    Movd {
        dst: u8,
        mem: Option<MemOperand>,
        src_xmm: Option<u8>,
    },
    /// `movq xmm, xmm/m64`.
    Movq {
        dst: u8,
        src_xmm: Option<u8>,
        mem: Option<MemOperand>,
    },
    /// `movss` load escalar (`F3 0F 10`): de memória zera as lanes altas;
    /// reg-reg preserva as lanes altas do destino.
    MovssLoad {
        dst: u8,
        src_xmm: Option<u8>,
        mem: Option<MemOperand>,
    },
    /// `movss` store escalar (`F3 0F 11`).
    MovssStore {
        src: u8,
        mem: MemOperand,
    },
    /// `shufps` imm8 (`0F C6`).
    Shufps {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        imm: u8,
    },
    /// `addps` (`0F 58`).
    Addps {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
    },
    /// `mulps` (`0F 59`).
    Mulps {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
    },
    /// `subps` (`0F 5C`).
    Subps {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
    },
    /// `divps` (`0F 5E`).
    Divps {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
    },
    /// `movhlps` (`0F 12`): dst[0..1] = src[2..3], dst[2..3] preservado.
    Movhlps {
        dst: u8,
        src: u8,
    },
    /// `pxor`/`xorps`/`xorpd`.
    Pxor {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
    },
    /// `pand`/`andps`/`andpd`.
    Pand {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
    },
    /// `por`/`orps`.
    Por {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
    },
    /// `pcmpeqb`/`pcmpeqd`/`comisd`/`ucomisd` (comparação).
    Pcmpeq {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        size: u8,
    },
    /// `paddb`/`paddw`/`paddd`/`paddq` (soma inteira).
    Padd {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        size: u8,
    },
    /// `psubb`/`psubd`/...
    Psub {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        size: u8,
    },
    /// `punpckl*`/`punpckh*` (simplificado: copia).
    Punpck {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        high: bool,
        size: u8,
    },
    /// `movdqa`/`movdqu` load.
    LoadDqa {
        dst: u8,
        mem: MemOperand,
    },
    /// `movdqa`/`movdqu` store.
    StoreDqa {
        src: u8,
        mem: MemOperand,
    },
    /// `movmskps`/`pmovmskb`.
    Movmsk {
        dst: u8,
        src: u8,
        kind: u8,
    },
    /// `cvtsi2sd`/`cvtsi2ss`.
    Cvtsi2s {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        width: u8,
        single: bool,
    },
    /// `cvttsd2si`/`cvttss2si`/`cvtsd2si`.
    Cvt2si {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        trunc: bool,
        single: bool,
    },
    /// `cvtsd2ss`/`cvtss2sd`.
    CvtFp {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        to_single: bool,
    },
    /// `ldmxcsr`/`stmxcsr`.
    Ldmxcsr(MemOperand),
    Stmxcsr(MemOperand),
    /// `sfence`/`lfence`/`mfence`.
    Fence,
    /// Instrução SSE não tratada.
    Other,
}

/// Extrai os 4 `u32` de memória (128 bits).
pub fn load128(
    mem: &mut dyn emu_api::memory::GuestMemory,
    regs: &Registers,
    m: &MemOperand,
) -> emu_api::EmuResult<[u32; 4]> {
    let addr = crate::decode::effective_address_seg(m, regs);
    Ok([
        mem.read_u32(addr)?,
        mem.read_u32(addr.wrapping_add(4))?,
        mem.read_u32(addr.wrapping_add(8))?,
        mem.read_u32(addr.wrapping_add(12))?,
    ])
}

/// Escreve 128 bits em memória.
pub fn store128(
    mem: &mut dyn emu_api::memory::GuestMemory,
    regs: &Registers,
    m: &MemOperand,
    v: [u32; 4],
) -> emu_api::EmuResult<()> {
    let addr = crate::decode::effective_address_seg(m, regs);
    mem.write_u32(addr, v[0])?;
    mem.write_u32(addr.wrapping_add(4), v[1])?;
    mem.write_u32(addr.wrapping_add(8), v[2])?;
    mem.write_u32(addr.wrapping_add(12), v[3])?;
    Ok(())
}

/// `(low, high)` de `f64`.
pub fn f64_of(low: u32, high: u32) -> f64 {
    f64::from_bits((low as u64) | ((high as u64) << 32))
}

/// `f64` → `(low, high)`.
pub fn split_f64(v: f64) -> (u32, u32) {
    let b = v.to_bits();
    (b as u32, (b >> 32) as u32)
}

/// `f32` no `low`.
pub fn f32_of(low: u32) -> f32 {
    f32::from_bits(low)
}
