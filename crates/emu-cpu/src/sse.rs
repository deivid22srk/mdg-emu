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
    /// `movq mm, mm/m64` (`0F 6F` **sem** prefixo `66`): move de 64 bits.
    ///
    /// `mem: Some(m)` = load de `[m]`; `src_xmm: Some(s)` = reg-reg
    /// (`mm[dst] = mm[s]`). Com prefixo `66` a mesma opcode é `movdqa`
    /// (128 bits) e decodifica para `Load`/`Store`/`MovReg`, não para cá.
    Movq {
        dst: u8,
        src_xmm: Option<u8>,
        mem: Option<MemOperand>,
    },
    /// `movq m64, mm` (`0F 7F` **sem** prefixo `66`): store de 64 bits.
    MovqStore { src: u8, mem: MemOperand },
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
    ///
    /// `mmx=true` = `0F EF` sem prefixo `66` (MMX, 64 bits, `regs.mm`);
    /// `mmx=false` = SSE/SSE2 (128 bits, `regs.xmm`). Sem o `66`, o
    /// `pxor` é MMX — decodificar como 128 bits usava o registrador
    /// errado (o jogo calculava lixo, sem crashar).
    Pxor {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        mmx: bool,
    },
    /// `pand`/`andps`/`andpd`.
    Pand {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        mmx: bool,
    },
    /// `por`/`orps`.
    Por {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        mmx: bool,
    },
    /// `pcmpeqb`/`pcmpeqd`/`comisd`/`ucomisd` (comparação).
    Pcmpeq {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        size: u8,
        mmx: bool,
    },
    /// `paddb`/`paddw`/`paddd`/`paddq` (soma inteira).
    Padd {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        size: u8,
        mmx: bool,
    },
    /// `psubb`/`psubd`/...
    Psub {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        size: u8,
        mmx: bool,
    },
    /// `punpckl*`/`punpckh*` (intercala os elementos).
    ///
    /// `high=false` = `punpckl*` (metade baixa), `high=true` =
    /// `punpckh*` (metade alta); `size` = 1 (bw), 2 (wd) ou 4 (dq).
    /// `mmx=true` = 64 bits (`regs.mm`), `false` = 128 bits.
    Punpck {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        high: bool,
        size: u8,
        mmx: bool,
    },
    /// `movd mm, r/m32` (`0F 6E` sem `66`): carrega 32 bits no `mm`
    /// (low) e zera os 32 bits altos. `src_gpr` = registrador GPR
    /// (reg-reg); `mem` = load de memória. (O `Movd` existente é o
    /// caminho SSE, que lê de `xmm` no reg-reg — errado para MMX,
    /// onde a fonte é um GPR.)
    MmxMovd {
        dst: u8,
        src_gpr: Option<u8>,
        mem: Option<MemOperand>,
    },
    /// `movd r/m32, mm` (`0F 7E` sem `66`): grava os 32 bits baixos
    /// do `mm` na memória.
    MmxMovdStore { src: u8, mem: MemOperand },
    /// `movd r32, mm` (`0F 7E` sem `66`, mod=3): grava os 32 bits
    /// baixos do `mm` num registrador GPR.
    MmxMovdToGpr { dst_gpr: u8, src: u8 },
    /// `packsswb`/`packssdw`/`packuswb` (empacota com saturação).
    ///
    /// `op`: 0 = `packsswb` (16→8 com sinal), 1 = `packssdw`
    /// (32→16 com sinal), 2 = `packuswb` (16→8 sem sinal).
    /// `mmx=true` = 64 bits, `false` = 128 bits.
    Pack {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        op: u8,
        mmx: bool,
    },
    /// `pcmpgtb`/`pcmpgtw`/`pcmpgtd` (comparação maior-que, com sinal).
    Pcmpgt {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        size: u8,
        mmx: bool,
    },
    /// Soma/subtração com saturação (`paddsb`/`paddsw`/`paddusb`/
    /// `paddusw`/`psubsb`/`psubsw`/`psubusb`/`psubusw`).
    Psat {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        size: u8,
        is_sub: bool,
        signed: bool,
        mmx: bool,
    },
    /// Multiplicação inteira (`pmullw`/`pmulhw`/`pmaddwd`).
    ///
    /// `kind`: 0 = `pmullw` (low 16 bits), 1 = `pmulhw` (high 16
    /// bits, com sinal), 2 = `pmaddwd` (multiplica pares e soma).
    Pmul {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        kind: u8,
        mmx: bool,
    },
    /// `pminub`/`pmaxub` (mínimo/máximo de bytes sem sinal).
    PminMax {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        is_max: bool,
        mmx: bool,
    },
    /// `pandn`: `dst = ~dst & src`.
    Pandn {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        mmx: bool,
    },
    /// `psadbw`: soma das diferenças absolutas dos bytes.
    Psadbw {
        dst: u8,
        src: u8,
        mem: Option<MemOperand>,
        mmx: bool,
    },
    /// Deslocamentos imediatos (`psrlw`/`psllw`/`psraw`/`psrld`/
    /// `pslld`/`psrad`/`psrlq`/`psllq`/`psraq`, grupos `0F 71/72/73`).
    ///
    /// `op`: 0 = `psrl` (lógico p/ direita), 1 = `psra` (aritmético),
    /// 2 = `psll` (lógico p/ esquerda); `size`: 2 (word), 4 (dword),
    /// 8 (qword). `mmx=true` = 64 bits, `false` = 128 bits.
    Pshift {
        dst: u8,
        imm: u8,
        op: u8,
        size: u8,
        mmx: bool,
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

// ---------------------------------------------------------------------
// Operações inteiras MMX/SSE (element-wise, little-endian).
//
// Os helpers abaixo operam sobre slices de bytes (`out.len()` = 8 para
// MMX, 16 para SSE2) e são usados tanto pelo caminho MMX (64 bits,
// `regs.mm`) quanto pelo SSE2 (128 bits, `regs.xmm`). O elemento 0 é o
// byte menos significativo. `size` é o tamanho do elemento em bytes
// (1, 2, 4 ou 8).
// ---------------------------------------------------------------------

fn rd_u(bytes: &[u8], i: usize, size: usize) -> u64 {
    let mut v = 0u64;
    for k in 0..size {
        v |= (bytes[i * size + k] as u64) << (8 * k);
    }
    v
}

fn wr_u(out: &mut [u8], i: usize, size: usize, v: u64) {
    for k in 0..size {
        out[i * size + k] = (v >> (8 * k)) as u8;
    }
}

/// `paddb/w/d/q` (com wrap).
pub fn padd_bytes(out: &mut [u8], a: &[u8], b: &[u8], size: usize) {
    let n = out.len() / size;
    let mask = if size >= 8 { u64::MAX } else { (1u64 << (8 * size)) - 1 };
    for i in 0..n {
        wr_u(out, i, size, (rd_u(a, i, size).wrapping_add(rd_u(b, i, size))) & mask);
    }
}

/// `psubb/w/d/q` (com wrap).
pub fn psub_bytes(out: &mut [u8], a: &[u8], b: &[u8], size: usize) {
    let n = out.len() / size;
    let mask = if size >= 8 { u64::MAX } else { (1u64 << (8 * size)) - 1 };
    for i in 0..n {
        wr_u(out, i, size, (rd_u(a, i, size).wrapping_sub(rd_u(b, i, size))) & mask);
    }
}

/// `pcmpeqb/w/d` (todo 1s se igual, 0 se diferente).
pub fn pcmpeq_bytes(out: &mut [u8], a: &[u8], b: &[u8], size: usize) {
    let n = out.len() / size;
    let ones = if size >= 8 { u64::MAX } else { (1u64 << (8 * size)) - 1 };
    for i in 0..n {
        wr_u(out, i, size, if rd_u(a, i, size) == rd_u(b, i, size) { ones } else { 0 });
    }
}

/// `pcmpgtb/w/d` (maior-que, com sinal).
pub fn pcmpgt_bytes(out: &mut [u8], a: &[u8], b: &[u8], size: usize) {
    let n = out.len() / size;
    let ones = if size >= 8 { u64::MAX } else { (1u64 << (8 * size)) - 1 };
    let sign = 1u64 << (8 * size - 1);
    for i in 0..n {
        let av = rd_u(a, i, size);
        let bv = rd_u(b, i, size);
        // Compara com sinal: vira o bit de sinal e compara sem sinal.
        let gt = (av ^ sign) > (bv ^ sign);
        wr_u(out, i, size, if gt { ones } else { 0 });
    }
}

/// `punpckl*`/`punpckh*` (intercala). `high=false` usa a metade baixa
/// de `a`/`b`, `high=true` a metade alta.
pub fn punpck_bytes(out: &mut [u8], a: &[u8], b: &[u8], high: bool, size: usize) {
    let total = out.len() / size; // nº de elementos no resultado
    let half = total / 2; // elementos vindos de cada metade
    let base = if high { half } else { 0 };
    for i in 0..half {
        wr_u(out, 2 * i, size, rd_u(a, base + i, size));
        wr_u(out, 2 * i + 1, size, rd_u(b, base + i, size));
    }
}

fn sat_i(v: i64, bits: u32) -> i64 {
    let lo = -(1i64 << (bits - 1));
    let hi = (1i64 << (bits - 1)) - 1;
    v.clamp(lo, hi)
}

fn sat_u(v: i64, bits: u32) -> i64 {
    let hi = (1i64 << bits) - 1;
    v.clamp(0, hi)
}

/// `packsswb` (op 0: 16→8 com sinal), `packssdw` (op 1: 32→16 com
/// sinal), `packuswb` (op 2: 16→8 sem sinal).
pub fn pack_bytes(out: &mut [u8], a: &[u8], b: &[u8], op: u8) {
    let (from, to, signed) = match op {
        1 => (4usize, 2usize, true),
        2 => (2usize, 1usize, false),
        _ => (2usize, 1usize, true),
    };
    let n = out.len() / to; // nº de elementos no resultado
    let half = n / 2;
    let to_bits = (8 * to) as u32;
    for i in 0..n {
        let src = if i < half { a } else { b };
        let idx = if i < half { i } else { i - half };
        let raw = rd_u(src, idx, from);
        // Estende com sinal a partir de `from` bytes.
        let sign = 1u64 << (8 * from - 1);
        let v = if raw & sign != 0 {
            (raw | (u64::MAX << (8 * from))) as i64
        } else {
            raw as i64
        };
        let sat = if signed { sat_i(v, to_bits) } else { sat_u(v, to_bits) };
        wr_u(out, i, to, sat as u64);
    }
}

/// Soma/subtração com saturação. `size` 1 ou 2; `signed` = com sinal
/// (`paddsb/sw`, `psubsb/sw`) vs sem sinal (`paddusb/usw`,
/// `psubusb/usw`).
pub fn psat_bytes(out: &mut [u8], a: &[u8], b: &[u8], size: usize, is_sub: bool, signed: bool) {
    let n = out.len() / size;
    let bits = (8 * size) as u32;
    for i in 0..n {
        let av = rd_u(a, i, size);
        let bv = rd_u(b, i, size);
        let v = if signed {
            let sign = 1u64 << (bits - 1);
            let ai = if av & sign != 0 { (av | (u64::MAX << bits)) as i64 } else { av as i64 };
            let bi = if bv & sign != 0 { (bv | (u64::MAX << bits)) as i64 } else { bv as i64 };
            let r = if is_sub { ai - bi } else { ai + bi };
            sat_i(r, bits) as u64
        } else {
            let r = if is_sub { av as i64 - bv as i64 } else { av as i64 + bv as i64 };
            sat_u(r, bits) as u64
        };
        wr_u(out, i, size, v);
    }
}

/// `pmullw` (kind 0: low 16 bits), `pmulhw` (kind 1: high 16 bits, com
/// sinal), `pmaddwd` (kind 2: multiplica pares de words e soma).
pub fn pmul_bytes(out: &mut [u8], a: &[u8], b: &[u8], kind: u8) {
    if kind == 2 {
        // pmaddwd: 4 words -> 2 dwords (MMX) / 8 words -> 4 dwords (SSE2).
        let n = out.len() / 4;
        for i in 0..n {
            let p0 = (rd_u(a, 2 * i, 2) as u16 as i16 as i32)
                * (rd_u(b, 2 * i, 2) as u16 as i16 as i32);
            let p1 = (rd_u(a, 2 * i + 1, 2) as u16 as i16 as i32)
                * (rd_u(b, 2 * i + 1, 2) as u16 as i16 as i32);
            wr_u(out, i, 4, (p0.wrapping_add(p1)) as u32 as u64);
        }
        return;
    }
    let n = out.len() / 2;
    for i in 0..n {
        let av = rd_u(a, i, 2) as u16 as i16 as i32;
        let bv = rd_u(b, i, 2) as u16 as i16 as i32;
        let p = av * bv;
        let v = if kind == 1 {
            ((p >> 16) & 0xFFFF) as u64
        } else {
            (p & 0xFFFF) as u64
        };
        wr_u(out, i, 2, v);
    }
}

/// `pminub`/`pmaxub` (bytes sem sinal).
pub fn pminmax_bytes(out: &mut [u8], a: &[u8], b: &[u8], is_max: bool) {
    for i in 0..out.len() {
        out[i] = if is_max { a[i].max(b[i]) } else { a[i].min(b[i]) };
    }
}

/// `psadbw`: soma das diferenças absolutas dos bytes. MMX: resultado
/// de 16 bits no low, resto 0. SSE2: dois resultados de 16 bits (um
/// por metade de 64 bits).
pub fn psadbw_bytes(out: &mut [u8], a: &[u8], b: &[u8]) {
    for o in out.iter_mut() {
        *o = 0;
    }
    let halves = out.len() / 8;
    for h in 0..halves {
        let mut sum: u32 = 0;
        for i in 0..8 {
            sum += a[h * 8 + i].abs_diff(b[h * 8 + i]) as u32;
        }
        out[h * 8] = sum as u8;
        out[h * 8 + 1] = (sum >> 8) as u8;
    }
}

/// Deslocamentos imediatos. `op`: 0 = `psrl`, 1 = `psra`, 2 = `psll`.
/// `size`: 2 (word), 4 (dword), 8 (qword — desloca o valor inteiro).
pub fn pshift_bytes(out: &mut [u8], a: &[u8], imm: u8, op: u8, size: usize) {
    let n = out.len() / size;
    let bits = (8 * size) as u32;
    let cnt = imm as u32;
    for i in 0..n {
        let v = rd_u(a, i, size);
        let r = match op {
            0 => {
                // psrl: lógico p/ direita; count >= bits -> 0.
                if cnt >= bits { 0 } else { v >> cnt }
            }
            1 => {
                // psra: aritmético; count >= bits -> tudo 0 ou tudo 1.
                if cnt >= bits {
                    if v & (1u64 << (bits - 1)) != 0 {
                        if bits >= 64 { u64::MAX } else { (1u64 << bits) - 1 }
                    } else {
                        0
                    }
                } else {
                    let sign = 1u64 << (bits - 1);
                    let extended = if v & sign != 0 { v | (u64::MAX << bits) } else { v };
                    ((extended as i64) >> cnt) as u64
                }
            }
            _ => {
                // psll: lógico p/ esquerda; count >= bits -> 0.
                if cnt >= bits {
                    0
                } else {
                    v << cnt
                }
            }
        };
        let mask = if bits >= 64 { u64::MAX } else { (1u64 << bits) - 1 };
        wr_u(out, i, size, r & mask);
    }
}
