//! Cálculo de flags (EFLAGS) e avaliação de condições `jcc`/`setcc`.

use emu_api::cpu::EFlags;

/// Condição de salto (TTTN encoding dos 16 `jcc`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cond {
    O,
    No,
    B,
    Ae,
    E,
    Ne,
    Be,
    A,
    S,
    Ns,
    P,
    Np,
    L,
    Ge,
    Le,
    G,
}

impl Cond {
    /// Converte o campo `tttn` (0..15) de um `jcc`/`setcc`.
    pub fn from_code(code: u8) -> Cond {
        match code & 0xF {
            0x0 => Cond::O,
            0x1 => Cond::No,
            0x2 => Cond::B,
            0x3 => Cond::Ae,
            0x4 => Cond::E,
            0x5 => Cond::Ne,
            0x6 => Cond::Be,
            0x7 => Cond::A,
            0x8 => Cond::S,
            0x9 => Cond::Ns,
            0xA => Cond::P,
            0xB => Cond::Np,
            0xC => Cond::L,
            0xD => Cond::Ge,
            0xE => Cond::Le,
            _ => Cond::G,
        }
    }

    /// Avalia a condição dada a `EFLAGS` atual.
    pub fn eval(self, f: u32) -> bool {
        let cf = f & EFlags::CF.bits() != 0;
        let zf = f & EFlags::ZF.bits() != 0;
        let sf = f & EFlags::SF.bits() != 0;
        let of = f & EFlags::OF.bits() != 0;
        let pf = f & EFlags::PF.bits() != 0;
        match self {
            Cond::O => of,
            Cond::No => !of,
            Cond::B => cf,
            Cond::Ae => !cf,
            Cond::E => zf,
            Cond::Ne => !zf,
            Cond::Be => cf || zf,
            Cond::A => !cf && !zf,
            Cond::S => sf,
            Cond::Ns => !sf,
            Cond::P => pf,
            Cond::Np => !pf,
            Cond::L => sf != of,
            Cond::Ge => sf == of,
            Cond::Le => zf || (sf != of),
            Cond::G => !zf && (sf == of),
        }
    }
}

const PF_MASK: u32 = 0xFF;

/// Paridade (número par de bits 1 no byte baixo).
fn parity(v: u32) -> bool {
    (v & PF_MASK).count_ones().is_multiple_of(2)
}

fn width_mask(size: u8) -> u32 {
    match size {
        1 => 0xFF,
        2 => 0xFFFF,
        _ => 0xFFFF_FFFF,
    }
}

fn sign_bit(size: u8) -> u32 {
    1u32 << (size as u32 * 8 - 1)
}

/// Aplica o resultado de uma soma/subtração às flags.
///
/// `sub` indica subtração. Retorna o resultado truncado.
pub fn set_add_sub_flags(flags: &mut u32, a: u32, b: u32, result: u32, size: u8, sub: bool) -> u32 {
    let mask = width_mask(size);
    let r = result & mask;
    let a = a & mask;
    let b = b & mask;
    let sb = sign_bit(size);
    let af = (a ^ b ^ r) & 0x10 != 0;
    let zf = r == 0;
    let sf = r & sb != 0;
    let pf = parity(r);
    let cf = if sub {
        a < b
    } else {
        // carry: resultado estourou a largura
        (a as u64 + b as u64) > mask as u64
    };
    let of = if sub {
        ((a ^ b) & (a ^ r) & sb) != 0
    } else {
        ((a ^ r) & (b ^ r) & sb) != 0
    };
    apply(flags, cf, pf, af, zf, sf, of);
    r
}

/// Aplica o resultado de uma operação lógica (CF=OF=0).
pub fn set_logic_flags(flags: &mut u32, result: u32, size: u8) -> u32 {
    let mask = width_mask(size);
    let r = result & mask;
    apply(
        flags,
        false,
        parity(r),
        false,
        r == 0,
        r & sign_bit(size) != 0,
        false,
    );
    r
}

fn apply(flags: &mut u32, cf: bool, pf: bool, af: bool, zf: bool, sf: bool, of: bool) {
    set(flags, EFlags::CF, cf);
    set(flags, EFlags::PF, pf);
    set(flags, EFlags::AF, af);
    set(flags, EFlags::ZF, zf);
    set(flags, EFlags::SF, sf);
    set(flags, EFlags::OF, of);
}

fn set(flags: &mut u32, bit: EFlags, on: bool) {
    if on {
        *flags |= bit.bits();
    } else {
        *flags &= !bit.bits();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soma_e_carry() {
        let mut f = 0u32;
        let a = 0xFFFF_FFFFu32;
        let b = 1u32;
        let r = set_add_sub_flags(&mut f, a, b, a.wrapping_add(b), 4, false);
        assert_eq!(r, 0);
        assert!(f & EFlags::CF.bits() != 0);
        assert!(f & EFlags::ZF.bits() != 0);
    }

    #[test]
    fn subl_e_sign() {
        let mut f = 0u32;
        let r = set_add_sub_flags(&mut f, 0, 1, 0u32.wrapping_sub(1), 4, true);
        assert_eq!(r, 0xFFFF_FFFF);
        assert!(f & EFlags::SF.bits() != 0);
        assert!(f & EFlags::CF.bits() != 0);
    }

    #[test]
    fn condicoes() {
        assert!(Cond::E.eval(EFlags::ZF.bits()));
        assert!(Cond::B.eval(EFlags::CF.bits()));
        assert!(!Cond::A.eval(EFlags::CF.bits()));
    }
}

#[cfg(test)]
mod x87_tests {
    use crate::x87::{BinOp, Fpu};

    #[test]
    fn pilha_push_pop() {
        let mut f = Fpu::new();
        f.push(1.0);
        f.push(2.0);
        assert_eq!(f.st(0), 2.0);
        assert_eq!(f.st(1), 1.0);
        assert_eq!(f.pop(), 2.0);
        assert_eq!(f.st(0), 1.0);
    }

    #[test]
    fn aritmetica_e_comparacao() {
        let mut f = Fpu::new();
        f.push(3.0);
        f.push(4.0);
        f.set_st(0, Fpu::apply(BinOp::Mul, f.st(0), f.st(1)));
        assert_eq!(f.st(0), 12.0);
        f.push(12.0);
        assert_eq!(f.compare(1), std::cmp::Ordering::Equal);
        f.push(1.0);
        assert_eq!(f.compare(1), std::cmp::Ordering::Less);
    }
}
