//! Unidade de ponto flutuante x87 (aproximação por `f64`).
//!
//! O x87 real tem registradores de 80 bits; aqui usamos `f64`, suficiente para
//! o CRT e para o M4. A precisão de 24 bits do `CreateDevice` do D3D8 será
//! tratada em M6 (controle de precisão da FPU).
//!
//! A pilha tem 8 registradores `st(0)..st(7)`; `st(0)` é o topo. `top` é o
//! índice do registrador físico que é `st(0)`.

use crate::decode::MemOperand;

/// Máscaras de `C0..C3` no `status word`.
pub const C0: u16 = 1 << 8;
pub const C1: u16 = 1 << 9;
pub const C2: u16 = 1 << 10;
pub const C3: u16 = 1 << 14;

/// Operação aritmética x87.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    /// `fsubr`: `b - a` (operandos invertidos em relação a `Sub`).
    SubRev,
    /// `fdivr`: `b / a` (operandos invertidos em relação a `Div`).
    DivRev,
}

/// Tipo do operando de memória x87.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum X87MemKind {
    F32,
    F64,
    I16,
    I32,
    I64,
}

/// Instrução x87 decodificada (com o operando de memória, se houver).
#[derive(Debug, Clone, Copy)]
pub enum X87 {
    /// `fld`/`fild` (push de memória).
    Load { mem: MemOperand, kind: X87MemKind },
    /// `fst`/`fist` (sem pop).
    Store {
        mem: MemOperand,
        kind: X87MemKind,
        integer: bool,
    },
    /// `fstp`/`fistp` (com pop).
    StorePop {
        mem: MemOperand,
        kind: X87MemKind,
        integer: bool,
    },
    /// `fadd`/`fsub`/`fmul`/`fdiv` com memória.
    BinaryMem {
        op: BinOp,
        mem: MemOperand,
        kind: X87MemKind,
        pop: bool,
    },
    /// `fcom`/`fcomp` com memória.
    CompareMem {
        mem: MemOperand,
        kind: X87MemKind,
        pop: bool,
    },
    /// Operação `st(0)` op= `st(i)`.
    BinarySt { op: BinOp, i: u8, pop: bool },
    /// Operação `st(i)` op= `st(0)` (formas DC), gravando em `st(i)`.
    ///
    /// `rev` indica a ordem dos operandos: `rev=false` computa
    /// `st(i) op st(0)`; `rev=true` computa `st(0) op st(i)` (usado por
    /// `fsubr`/`fdivr`).
    BinaryStDest { op: BinOp, i: u8, rev: bool },
    /// Operação `st(i)` op= `st(0)` (formas DC), gravando em `st(0)`.
    BinaryStRev { op: BinOp, i: u8, pop: bool },
    /// `fcom st(i)`; `pops` indica 0, 1 ou 2 pops (fcompp).
    CompareSt { i: u8, pops: u8 },
    /// `fucom st(i)`; `pops` 0, 1 ou 2.
    UCompareSt { i: u8, pops: u8 },
    /// `fcomi`/`fcomip`/`fucomi`/`fucomip` (afeta EFLAGS).
    CompareInt { i: u8, pop: bool, unord: bool },
    /// `fld st(i)`.
    LoadSt(u8),
    /// `fxch st(i)`.
    Exchange(u8),
    /// `fst st(i)`/`fstp st(i)`.
    StoreSt { i: u8, pop: bool },
    /// `ffree st(i)`.
    Free(u8),
    /// `fld1`, `fldz`, `fldl2e`, `fldpi`, `fldl2t`, `fldlg2`, `fldln2`.
    LoadConst(u8),
    /// `fchs`.
    Neg,
    /// `fabs`.
    Abs,
    /// `fsqrt`.
    Sqrt,
    /// `frndint`.
    Round,
    /// `fscale`.
    Scale,
    /// `fpatan`: `st(1) = atan2(st(1), st(0))`, pop.
    Atan2,
    /// `fptan`: `st(0) = tan(st(0))`, push 1.0.
    Tan,
    /// `fsin`: `st(0) = sin(st(0))`.
    Sin,
    /// `fcos`: `st(0) = cos(st(0))`.
    Cos,
    /// `fsincos`: `st(0) = sin(st(0))`, push `cos(st(0))`.
    SinCos,
    /// `fyl2x`: `st(1) = st(1) * log2(st(0))`, pop.
    Yl2x,
    /// `f2xm1`: `st(0) = 2^st(0) - 1`.
    F2xm1,
    /// `fprem`: `st(0) = resto truncado de st(0)/st(1)`; C2=0, C0/C3/C1 = bits do quociente.
    Prem,
    /// `fprem1`: `st(0) = resto IEEE de st(0)/st(1)`; C2=0, C0/C3/C1 = bits do quociente.
    Prem1,
    /// `ftst`.
    Test,
    /// `fxam`.
    Examine,
    /// `fcompp`/`fucompp` (dois pops após comparar).
    ComparePop2,
    /// `faddp st(i), st(0)` (DE C0+i).
    BinaryPAdd(u8),
    /// `fmulp st(i), st(0)` (DE C8+i).
    BinaryPMul(u8),
    /// `fsubrp st(i), st(0)` (DE E0+i).
    BinaryPSubR(u8),
    /// `fsubp st(i), st(0)` (DE E8+i).
    BinaryPSub(u8),
    /// `fdivrp st(i), st(0)` (DE F0+i).
    BinaryPDivR(u8),
    /// `fdivp st(i), st(0)` (DE F8+i).
    BinaryPDiv(u8),
    /// `fnstsw ax`.
    StoreStatusAx,
    /// `fnstsw mem16`.
    StoreStatusMem(MemOperand),
    /// `fnstcw mem16`.
    StoreControlMem(MemOperand),
    /// `fldcw mem16`.
    LoadControlMem(MemOperand),
    /// `fincstp`.
    IncStp,
    /// `fdecstp`.
    DecStp,
    /// Operações sem efeito relevante (`fnop`, `fwait`, `finit`, ...).
    Nop,
}

/// Estado da FPU.
#[derive(Debug, Clone)]
pub struct Fpu {
    regs: [f64; 8],
    /// Índice do registrador físico que é `st(0)`.
    pub top: u8,
    tags: [bool; 8],
    /// Control word.
    pub control: u16,
    /// Status word.
    pub status: u16,
    /// Último pointer de dados (para `fstsw` não é necessário aqui).
    pub data_ptr: u32,
    pub ip: u32,
    pub opcode: u16,
}

impl Default for Fpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Fpu {
    /// Cria a FPU no estado padrão.
    pub fn new() -> Self {
        Self {
            regs: [0.0; 8],
            top: 0,
            tags: [true; 8],
            control: 0x037F,
            status: 0,
            data_ptr: 0,
            ip: 0,
            opcode: 0,
        }
    }

    #[inline]
    fn phys(&self, st: u8) -> usize {
        ((self.top as usize) + (st as usize)) & 7
    }

    /// `st(i)`.
    #[inline]
    pub fn st(&self, i: u8) -> f64 {
        self.regs[self.phys(i)]
    }

    /// Registradores físicos (`regs[p]`, `p` = índice físico 0..=7).
    ///
    /// O `fpu_to_array` do JIT copia nesta ordem: os slots do array são
    /// indexados pelo físico `p`, e o laço antigo (lógico `i`,
    /// `p = (top+i) & 7`) visitava cada físico exatamente uma vez — a
    /// cópia física direta devolve os mesmos valores sem a aritmética de
    /// índice por elemento. `top` continua dizendo qual físico é `st(0)`.
    #[inline]
    pub fn regs_phys(&self) -> &[f64; 8] {
        &self.regs
    }

    /// Máscara de registradores vazios por índice físico (`tags[p]`:
    /// `true` = vazio). Mesma ordem física de `regs_phys`.
    #[inline]
    pub fn tags_phys(&self) -> &[bool; 8] {
        &self.tags
    }

    /// Define `st(i)`.
    #[inline]
    pub fn set_st(&mut self, i: u8, v: f64) {
        let p = self.phys(i);
        self.regs[p] = v;
        self.tags[p] = false;
    }

    /// Empilha um valor.
    pub fn push(&mut self, v: f64) {
        self.top = self.top.wrapping_sub(1) & 7;
        let p = self.phys(0);
        self.regs[p] = v;
        self.tags[p] = false;
    }

    /// Desempilha `st(0)`.
    pub fn pop(&mut self) -> f64 {
        let p = self.phys(0);
        let v = self.regs[p];
        self.tags[p] = true;
        self.regs[p] = 0.0;
        self.top = self.top.wrapping_add(1) & 7;
        v
    }

    /// Libera `st(i)`.
    pub fn free(&mut self, i: u8) {
        let p = self.phys(i);
        self.tags[p] = true;
        self.regs[p] = 0.0;
    }

    /// `true` se `st(i)` está vazio.
    pub fn is_empty(&self, i: u8) -> bool {
        self.tags[self.phys(i)]
    }

    /// Troca `st(0)` e `st(i)`.
    pub fn exchange(&mut self, i: u8) {
        let p0 = self.phys(0);
        let pi = self.phys(i);
        self.regs.swap(p0, pi);
        let (a, b) = (self.tags[p0], self.tags[pi]);
        self.tags[p0] = b;
        self.tags[pi] = a;
    }

    /// Operação aritmética `a op b`.
    pub fn apply(op: BinOp, a: f64, b: f64) -> f64 {
        match op {
            BinOp::Add => a + b,
            BinOp::Sub => a - b,
            BinOp::Mul => a * b,
            BinOp::Div => a / b,
            BinOp::SubRev => b - a,
            BinOp::DivRev => b / a,
        }
    }

    fn set_cc(&mut self, c3: bool, c2: bool, c0: bool) {
        self.status &= !(C0 | C2 | C3);
        if c0 {
            self.status |= C0;
        }
        if c2 {
            self.status |= C2;
        }
        if c3 {
            self.status |= C3;
        }
    }

    /// Compara `st(0)` com `st(i)`; devolve `Less`/`Equal`/`Greater`.
    pub fn compare(&mut self, i: u8) -> std::cmp::Ordering {
        let a = self.st(0);
        let b = self.st(i);
        self.compare_values(a, b)
    }

    /// Compara `a` com `b` (para `a` = operando de memória), ajustando C0/C2/C3.
    ///
    /// Usado pelo `fcom`/`fcomp m32/m64`, onde o operando de memória é o
    /// **primeiro** termo da comparação: `flags = cmp(mem, st0)`. Empilhar o
    /// operando e chamar `compare(1)` inverteria a ordem e trocaria C0/C3.
    pub fn compare_with(&mut self, a: f64, b: f64) -> std::cmp::Ordering {
        self.compare_values(a, b)
    }

    fn compare_values(&mut self, a: f64, b: f64) -> std::cmp::Ordering {
        if a.is_nan() || b.is_nan() {
            self.set_cc(false, true, true);
            return std::cmp::Ordering::Less;
        }
        match a.partial_cmp(&b).unwrap() {
            std::cmp::Ordering::Greater => {
                self.set_cc(false, false, false);
                std::cmp::Ordering::Greater
            }
            std::cmp::Ordering::Less => {
                self.set_cc(false, false, true);
                std::cmp::Ordering::Less
            }
            std::cmp::Ordering::Equal => {
                self.set_cc(true, false, false);
                std::cmp::Ordering::Equal
            }
        }
    }

    /// `ftst`: compara `st(0)` com 0.
    pub fn test(&mut self) {
        let a = self.st(0);
        if a == 0.0 {
            self.set_cc(true, false, false);
        } else if a < 0.0 {
            self.set_cc(false, false, true);
        } else {
            self.set_cc(false, false, false);
        }
    }

    /// Flags do `fprem`/`fprem1`: C0=Q0, C3=Q1, C1=Q2 (3 bits baixos do
    /// quociente) e C2=0 — a redução é completa (o resto é calculado de uma
    /// só vez em `f64`), então o laço `fstsw; sahf; jp` do CRT sai na 1ª
    /// iteração. Sem zerar o C2, o lixo de um `fcom` anterior deixaria o
    /// laço girando para sempre.
    pub fn set_prem_flags(&mut self, q: i64) {
        self.status &= !(C0 | C1 | C2 | C3);
        if q & 1 != 0 {
            self.status |= C0;
        }
        if (q >> 1) & 1 != 0 {
            self.status |= C3;
        }
        if (q >> 2) & 1 != 0 {
            self.status |= C1;
        }
    }

    /// `fxam`: classifica `st(0)`.
    pub fn examine(&mut self) {
        let a = self.st(0);
        let (c3, c2, c0) = if a.is_nan() {
            (false, true, true)
        } else if a == 0.0 {
            (true, false, false)
        } else if a < 0.0 {
            (false, false, true)
        } else {
            (false, false, false)
        };
        self.set_cc(c3, c2, c0);
    }
}

// ---------------------------------------------------------------------
// Conversão f64 <-> x87 de 80 bits (formato do FXSAVE/FXRSTOR).
//
// O f80 tem 1 bit de sinal, 15 de expoente (bias 16383) e 64 bits de
// mantissa COM o bit inteiro explícito (bit 63). Todo f64 cabe em f80,
// então f64 → f80 é exata; f80 → f64 arredonda round-to-nearest-even
// (via `as f64` + escala por potência de 2, que é exata).
// ---------------------------------------------------------------------

/// f64 → (mantissa u64, expoente+sinal u16) no formato x87 de 80 bits.
/// A conversão é exata. NaN vira NaN quieto (bit 62 setado, como o x87
/// faz ao carregar um sNaN).
pub fn f64_to_f80(v: f64) -> (u64, u16) {
    let b = v.to_bits();
    let sign = ((b >> 63) & 1) as u16;
    let exp = ((b >> 52) & 0x7FF) as u16;
    let frac = b & 0x000F_FFFF_FFFF_FFFF;
    if exp == 0x7FF {
        // inf/NaN: expoente todo 1; mantissa com bit inteiro explícito.
        let mant = if frac == 0 {
            0x8000_0000_0000_0000
        } else {
            0xC000_0000_0000_0000 | (frac << 11)
        };
        return (mant, (sign << 15) | 0x7FFF);
    }
    if exp == 0 {
        if frac == 0 {
            return (0, sign << 15); // ±0
        }
        // Subnormal f64: valor = frac * 2^-1074. Normaliza a mantissa
        // até o bit 63 ficar 1: valor = (mant/2^63) * 2^(E-16383) com
        // mant = frac * 2^lz, logo E = 16446 - 1074 - lz = 15372 - lz
        // (o +63 vem da escala do significando f80).
        let lz = frac.leading_zeros();
        let mant = frac << lz;
        let e = 15372u32 - lz;
        return (mant, (sign << 15) | (e as u16));
    }
    // Normal: expoente com bias 16383, bit inteiro explícito.
    let mant = (1u64 << 63) | (frac << 11);
    let e = exp as i32 - 1023 + 16383;
    (mant, (sign << 15) | (e as u16))
}

/// (mantissa u64, expoente+sinal u16) no formato x87 de 80 bits → f64.
/// inf/NaN/zero exatos; valores finitos fora da faixa f64 saturam em
/// ±f64::MAX (o x87 guardaria o valor exato, mas o modelo só tem f64);
/// subnormais f80 (expoente 0) usam o expoente efetivo 1.
pub fn f80_to_f64(mant: u64, exp_sign: u16) -> f64 {
    let sign = ((exp_sign >> 15) & 1) != 0;
    let exp = exp_sign & 0x7FFF;
    if exp == 0x7FFF {
        if mant & 0x7FFF_FFFF_FFFF_FFFF == 0 {
            return if sign {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            };
        }
        // NaN: preserva o bit quieto; usa os bits altos da mantissa.
        let mut bits = 0x7FF8_0000_0000_0000u64;
        bits |= (mant >> 11) & 0x0007_FFFF_FFFF_FFFF;
        if sign {
            bits |= 1 << 63;
        }
        return f64::from_bits(bits);
    }
    if exp == 0 && mant == 0 {
        return if sign { -0.0 } else { 0.0 };
    }
    // Valor = mant * 2^(E - 16383 - 63); E=0 (subnormal) usa E=1.
    // Conversão exata (round-to-nearest-even) por construção de bits:
    // a versão anterior fazia `(mant as f64) * 2f64.powi(e)`, mas
    // `2f64.powi(e)` underflowa para 0 quando e < -1074, então todo
    // valor f80 com E < 0x3C0C (|v| < 2^-1011 — subnormais f64 e
    // normais pequenos) voltava 0.0. Validado por simulação contra
    // aritmética exata (Fraction) em 20019 casos, 0 divergências.
    let e = (if exp == 0 { 1 } else { exp as i32 }) - 16383 - 63;
    if mant == 0 {
        return if sign { -0.0 } else { 0.0 };
    }
    let sign_bits = if sign { 1u64 << 63 } else { 0 };
    let msb = 63 - mant.leading_zeros() as i32;
    let mut e2 = e + msb; // expoente não-enviesado de V = mant * 2^e
    if e2 >= 1024 {
        return f64::from_bits(sign_bits | f64::MAX.to_bits());
    }
    if e2 >= -1022 {
        // Normal: arredonda a mantissa para 53 bits (ties-to-even).
        let sig = if msb >= 52 {
            let shift = (msb - 52) as u32;
            let dropped = if shift == 0 {
                0
            } else {
                mant & ((1u64 << shift) - 1)
            };
            let half = if shift == 0 { 0 } else { 1u64 << (shift - 1) };
            let mut sig = mant >> shift;
            if shift != 0 && (dropped > half || (dropped == half && sig & 1 == 1)) {
                sig += 1;
            }
            if sig == (1u64 << 53) {
                sig = 1u64 << 52;
                e2 += 1;
                if e2 >= 1024 {
                    return f64::from_bits(sign_bits | f64::MAX.to_bits());
                }
            }
            sig
        } else {
            mant << (52 - msb) as u32
        };
        return f64::from_bits(sign_bits | (((e2 + 1023) as u64) << 52) | (sig - (1u64 << 52)));
    }
    // Subnormal f64: n = round(mant * 2^(e+1074)) unidades de 2^-1074.
    let s = -(e + 1074);
    let n = if s <= 0 {
        mant << (-s) as u32
    } else if s <= 63 {
        let s = s as u32;
        let dropped = mant & ((1u64 << s) - 1);
        let half = 1u64 << (s - 1);
        let mut n = mant >> s;
        if dropped > half || (dropped == half && n & 1 == 1) {
            n += 1;
        }
        n
    } else if s == 64 {
        u64::from(mant > (1u64 << 63))
    } else {
        0
    };
    f64::from_bits(sign_bits | n)
}

/// Savestate (ACHADO-045): pilha x87 física + tags + control/status.
/// Os valores são `f64` (representação interna) gravados por bits —
/// round-trip exato, sem passar pelo formato de 80 bits do guest.
impl emu_api::snapshot::Snapshot for Fpu {
    fn snapshot_version(&self) -> u32 {
        1
    }

    fn save(
        &self,
        w: &mut dyn emu_api::snapshot::SnapshotWriter,
    ) -> emu_api::EmuResult<()> {
        w.write_u8(self.top)?;
        w.write_u16(self.control)?;
        w.write_u16(self.status)?;
        w.write_u32(self.data_ptr)?;
        w.write_u32(self.ip)?;
        w.write_u16(self.opcode)?;
        for v in &self.regs {
            w.write_u64(v.to_bits())?;
        }
        let mut tags = 0u8;
        for (i, empty) in self.tags.iter().enumerate() {
            if *empty {
                tags |= 1 << i;
            }
        }
        w.write_u8(tags)
    }

    fn load(
        &mut self,
        r: &mut dyn emu_api::snapshot::SnapshotReader,
    ) -> emu_api::EmuResult<()> {
        let top = r.read_u8()?;
        if top > 7 {
            return Err(emu_api::EmuError::Io(format!(
                "savestate: x87 top inválido: {top}"
            )));
        }
        let control = r.read_u16()?;
        let status = r.read_u16()?;
        let data_ptr = r.read_u32()?;
        let ip = r.read_u32()?;
        let opcode = r.read_u16()?;
        let mut regs = [0f64; 8];
        for v in &mut regs {
            *v = f64::from_bits(r.read_u64()?);
        }
        let tags_byte = r.read_u8()?;
        let mut tags = [false; 8];
        for (i, t) in tags.iter_mut().enumerate() {
            *t = tags_byte & (1 << i) != 0;
        }
        *self = Fpu {
            regs,
            top,
            tags,
            control,
            status,
            data_ptr,
            ip,
            opcode,
        };
        Ok(())
    }
}
