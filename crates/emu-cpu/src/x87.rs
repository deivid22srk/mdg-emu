//! Unidade de ponto flutuante x87 (aproximação por `f64`).
//!
//! O x87 real tem registradores de 80 bits; aqui usamos `f64`, suficiente para
//! o CRT e para o M4. A precisão de 24 bits do `CreateDevice` do D3D8 será
//! tratada em M6 (controle de precisão da FPU).
//!
//! A pilha tem 8 registradores `st(0)..st(7)`; `st(0)` é o topo. `top` é o
//! índice do registrador físico que é `st(0)`.

/// Máscaras de `C0..C3` no `status word` (resultado de comparações).
pub const C0: u16 = 1 << 8;
pub const C1: u16 = 1 << 9;
pub const C2: u16 = 1 << 10;
pub const C3: u16 = 1 << 14;

/// Estado da FPU.
#[derive(Debug, Clone)]
pub struct Fpu {
    regs: [f64; 8],
    /// Índice do registrador físico que é `st(0)`.
    pub top: u8,
    /// Tag word (simplificado: 1 = vazio, 0 = válido).
    tags: [bool; 8],
    /// Control word (default 0x037F).
    pub control: u16,
    /// Status word.
    pub status: u16,
    /// Último pointer de instrução/dados (fstore/fstenv).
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

    /// Define `st(i)`.
    #[inline]
    pub fn set_st(&mut self, i: u8, v: f64) {
        let p = self.phys(i);
        self.regs[p] = v;
        self.tags[p] = false;
    }

    /// Empilha um valor (push).
    pub fn push(&mut self, v: f64) {
        self.top = (self.top.wrapping_sub(1)) & 7;
        let p = self.phys(0);
        self.regs[p] = v;
        self.tags[p] = false;
    }

    /// Desempilha e devolve `st(0)`.
    pub fn pop(&mut self) -> f64 {
        let p = self.phys(0);
        let v = self.regs[p];
        self.tags[p] = true;
        self.regs[p] = 0.0;
        self.top = (self.top.wrapping_add(1)) & 7;
        v
    }

    /// Marca `st(0)` como vazio (ffree/fstp já faz).
    pub fn free(&mut self, i: u8) {
        let p = self.phys(i);
        self.tags[p] = true;
        self.regs[p] = 0.0;
    }

    /// `true` se `st(i)` está vazio.
    pub fn is_empty(&self, i: u8) -> bool {
        self.tags[self.phys(i)]
    }

    /// Troca `st(0)` com `st(i)`.
    pub fn exchange(&mut self, i: u8) {
        let p0 = self.phys(0);
        let pi = self.phys(i);
        self.regs.swap(p0, pi);
        let (t0, ti) = (self.tags[p0], self.tags[pi]);
        self.tags[p0] = ti;
        self.tags[pi] = t0;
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

    /// Compara `st(0)` com `st(i)` (para `fcom`/`fucom`).
    pub fn compare(&mut self, i: u8) -> std::cmp::Ordering {
        let a = self.st(0);
        let b = self.st(i);
        if a.is_nan() || b.is_nan() {
            self.set_cc(false, true, true); // unordered
            return std::cmp::Ordering::Less;
        }
        if a > b {
            self.set_cc(false, false, false);
            std::cmp::Ordering::Greater
        } else if a < b {
            self.set_cc(false, false, true);
            std::cmp::Ordering::Less
        } else {
            self.set_cc(true, false, false);
            std::cmp::Ordering::Equal
        }
    }

    /// Compara `st(0)` com zero (`ftst`).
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
}
