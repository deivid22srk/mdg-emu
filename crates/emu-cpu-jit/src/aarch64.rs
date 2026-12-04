//! Emissor AArch64 mínimo (o "assembler próprio" do JIT).
//!
//! Só emite as instruções que o tradutor x86→AArch64 usa. Codifica as palavras
//! de 32 bits manualmente (sem dependências), seguindo a especificação ARM.

/// Registradores X/W usados pelo JIT.
pub const X0: u32 = 0;
pub const X1: u32 = 1;
pub const X9: u32 = 9;
pub const X10: u32 = 10;
pub const X11: u32 = 11;
pub const X12: u32 = 12;
pub const X13: u32 = 13;
pub const WZR: u32 = 31;
pub const XZR: u32 = 31;

/// Códigos de condição do AArch64.
pub mod cond {
    pub const EQ: u32 = 0;
    pub const NE: u32 = 1;
    pub const CS: u32 = 2;
    pub const CC: u32 = 3;
    pub const MI: u32 = 4;
    pub const PL: u32 = 5;
    pub const VS: u32 = 6;
    pub const VC: u32 = 7;
    pub const HI: u32 = 8;
    pub const LS: u32 = 9;
    pub const GE: u32 = 10;
    pub const LT: u32 = 11;
    pub const GT: u32 = 12;
    pub const LE: u32 = 13;
    pub const AL: u32 = 14;
}

/// Buffer de instruções AArch64 (uma palavra de 32 bits cada).
#[derive(Default)]
pub struct Asm {
    pub code: Vec<u32>,
}

impl Asm {
    /// Cria um buffer vazio.
    pub fn new() -> Self {
        Self { code: Vec::new() }
    }

    /// Posição atual (em instruções).
    pub fn len(&self) -> usize {
        self.code.len()
    }

    /// Está vazio?
    pub fn is_empty(&self) -> bool {
        self.code.is_empty()
    }

    fn emit(&mut self, w: u32) {
        self.code.push(w);
    }

    /// `MOVZ Xd, #imm16, LSL #(shift*16)`.
    pub fn movz_x(&mut self, rd: u32, imm: u16, shift: u32) {
        self.emit(0xD280_0000 | ((shift / 16) << 21) | ((imm as u32) << 5) | rd);
    }

    /// `MOVK Xd, #imm16, LSL #(shift*16)`.
    pub fn movk_x(&mut self, rd: u32, imm: u16, shift: u32) {
        self.emit(0xF280_0000 | ((shift / 16) << 21) | ((imm as u32) << 5) | rd);
    }

    /// `MOVZ Wd, #imm16`.
    pub fn movz_w(&mut self, rd: u32, imm: u16) {
        self.emit(0x5280_0000 | ((imm as u32) << 5) | rd);
    }

    /// `MOVK Wd, #imm16, LSL #16`.
    pub fn movk_w(&mut self, rd: u32, imm: u16) {
        // hw = 1 (bits [22:21]) para LSL #16.
        self.emit(0x7280_0000 | (1 << 21) | ((imm as u32) << 5) | rd);
    }

    /// Carrega um `u32` imediato num X (movz + movk).
    pub fn mov_imm_x(&mut self, rd: u32, v: u32) {
        self.movz_x(rd, (v & 0xFFFF) as u16, 0);
        if v >> 16 != 0 {
            self.movk_x(rd, (v >> 16) as u16, 16);
        }
    }

    /// Carrega um `u32` imediato num W (movz + movk).
    pub fn mov_imm_w(&mut self, rd: u32, v: u32) {
        self.movz_w(rd, (v & 0xFFFF) as u16);
        if v >> 16 != 0 {
            self.movk_w(rd, (v >> 16) as u16);
        }
    }

    /// `ADD Xd, Xn, #imm12`.
    pub fn add_imm_x(&mut self, rd: u32, rn: u32, imm: u32) {
        self.emit(0x9100_0000 | ((imm & 0xFFF) << 10) | (rn << 5) | rd);
    }

    /// `SUB Wd, Wn, #imm12`.
    pub fn sub_imm_w(&mut self, rd: u32, rn: u32, imm: u32) {
        self.emit(0x5100_0000 | ((imm & 0xFFF) << 10) | (rn << 5) | rd);
    }

    /// `ADD Wd, Wn, #imm12`.
    pub fn add_imm_w(&mut self, rd: u32, rn: u32, imm: u32) {
        self.emit(0x1100_0000 | ((imm & 0xFFF) << 10) | (rn << 5) | rd);
    }

    /// `ADDS Wd, Wn, #imm12` (com flags).
    pub fn adds_imm_w(&mut self, rd: u32, rn: u32, imm: u32) {
        self.emit(0x3100_0000 | ((imm & 0xFFF) << 10) | (rn << 5) | rd);
    }

    /// `ADD Xd, Xn, Xm`.
    pub fn add_reg_x(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x8B00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    /// `ADDS Wd, Wn, Wm`.
    pub fn adds_reg_w(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x2B00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    /// `SUBS Wd, Wn, Wm`.
    pub fn subs_reg_w(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x6B00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    /// `SUBS Wd, Wn, #imm12`.
    pub fn subs_imm_w(&mut self, rd: u32, rn: u32, imm: u32) {
        self.emit(0x7100_0000 | ((imm & 0xFFF) << 10) | (rn << 5) | rd);
    }

    /// `CMP Wn, Wm` (alias `SUBS WZR, Wn, Wm`).
    pub fn cmp_reg_w(&mut self, rn: u32, rm: u32) {
        self.subs_reg_w(WZR, rn, rm);
    }

    /// `CMP Wn, #imm`.
    pub fn cmp_imm_w(&mut self, rn: u32, imm: u32) {
        self.subs_imm_w(WZR, rn, imm);
    }

    /// `ANDS Wd, Wn, Wm`.
    pub fn ands_reg_w(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x6A00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    /// `ORR Wd, Wn, Wm`.
    pub fn orr_reg_w(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x2A00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    /// `ORRS Wd, Wn, Wm` (com flags).
    pub fn orrs_reg_w(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x2A00_0000 | (1 << 29) | (rm << 16) | (rn << 5) | rd);
    }

    /// `EOR Wd, Wn, Wm`.
    pub fn eor_reg_w(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x4A00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    /// `LDR Wt, [Xn, #imm]` (imm múltiplo de 4).
    pub fn ldr_w(&mut self, rt: u32, rn: u32, imm: u32) {
        self.emit(0xB940_0000 | (((imm / 4) & 0xFFF) << 10) | (rn << 5) | rt);
    }

    /// `STR Wt, [Xn, #imm]` (imm múltiplo de 4).
    pub fn str_w(&mut self, rt: u32, rn: u32, imm: u32) {
        self.emit(0xB900_0000 | (((imm / 4) & 0xFFF) << 10) | (rn << 5) | rt);
    }

    /// `LDR Wt, [Xn, Xm]`.
    pub fn ldr_w_reg(&mut self, rt: u32, rn: u32, rm: u32) {
        self.emit(0xB860_6800 | (rm << 16) | (rn << 5) | rt);
    }

    /// `STR Wt, [Xn, Xm]`.
    pub fn str_w_reg(&mut self, rt: u32, rn: u32, rm: u32) {
        self.emit(0xB820_6800 | (rm << 16) | (rn << 5) | rt);
    }

    /// `CSEL Xd, Xn, Xm, cond`.
    pub fn csel_x(&mut self, rd: u32, rn: u32, rm: u32, cond: u32) {
        self.emit(0x9A80_0000 | (rm << 16) | (cond << 12) | (rn << 5) | rd);
    }

    /// `CBZ Wt, #off` (off em instruções, relativo a esta instrução).
    pub fn cbz_w(&mut self, rt: u32, off_words: i32) {
        let imm19 = (off_words as u32) & 0x7FFFF;
        self.emit(0x3400_0000 | (imm19 << 5) | rt);
    }

    /// `B #off` (off em instruções, relativo a esta instrução).
    pub fn b(&mut self, off_words: i32) {
        let imm26 = (off_words as u32) & 0x03FF_FFFF;
        self.emit(0x1400_0000 | imm26);
    }

    /// `B.cond #off` (off em instruções).
    pub fn b_cond(&mut self, cond: u32, off_words: i32) {
        let imm19 = (off_words as u32) & 0x7FFFF;
        self.emit(0x5400_0000 | (imm19 << 5) | cond);
    }

    /// `RET` (retorna para `X30`, o link register).
    pub fn ret(&mut self) {
        // `RET X30`: 1101011_0010_11111_000000_11110_00000.
        self.emit(0xD65F_03C0);
    }

    /// `MRS Xt, NZCV` — lê as flags para o registrador `Xt`.
    pub fn mrs_nzcv(&mut self, rt: u32) {
        self.emit(0xD53B_4200 | rt);
    }

    /// Lê as flags para `X12` (atalho usado pelo tradutor).
    pub fn mrs_nzcv_to_x12(&mut self) {
        self.mrs_nzcv(X12);
    }

    /// Preenche um `B`/`B.cond` emitido em `pos` para pular até `here`.
    pub fn patch_branch(&mut self, pos: usize, here: usize) {
        let off = here as i32 - pos as i32;
        self.code[pos] = (self.code[pos] & 0xFF00_0000) | ((off as u32) & 0x03FF_FFFF);
    }

    /// Preenche um `B.cond`/`CBZ` emitido em `pos` (imm19).
    pub fn patch_bcond(&mut self, pos: usize, here: usize) {
        let off = (here as i32 - pos as i32) as u32 & 0x7FFFF;
        self.code[pos] = (self.code[pos] & !(0x7FFFF << 5)) | (off << 5);
    }
}
