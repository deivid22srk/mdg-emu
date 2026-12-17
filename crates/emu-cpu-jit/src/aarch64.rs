//! Emissor AArch64 mínimo (o "assembler próprio" do JIT).
//!
//! Só emite as instruções que o tradutor x86→AArch64 usa. Codifica as palavras
//! de 32 bits manualmente (sem dependências), seguindo a especificação ARM.

/// Registradores X/W usados pelo JIT.
///
/// Papéis fixos no código gerado:
///   * `X0` = array de registradores x86;  `X1` = base da memória do guest;
///     `X2` = base do segmento FS (TEB).
///   * `X3`/`X4`/`X5` = rascunho do cálculo de endereço efetivo.
///   * `X6`/`X7` = transportam os valores dos operandos.
///   * `X10` = constante/eip;  `X11`.. = rascunho.
pub const X0: u32 = 0;
pub const X1: u32 = 1;
pub const X2: u32 = 2;
pub const X3: u32 = 3;
pub const X4: u32 = 4;
pub const X5: u32 = 5;
pub const X6: u32 = 6;
pub const X7: u32 = 7;
pub const X9: u32 = 9;
pub const X10: u32 = 10;
pub const X11: u32 = 11;
pub const X12: u32 = 12;
pub const X13: u32 = 13;
pub const X14: u32 = 14;
pub const X15: u32 = 15;
pub const X16: u32 = 16;
pub const X17: u32 = 17;
pub const X18: u32 = 18;
/// Registradores callee-saved usados pelo regalloc de GPRs do bloco
/// (EAX/ECX/EDX/EBX do guest): preservados entre elos da cadeia e através
/// das chamadas ao resolvedor (convenção AAPCS).
pub const X19: u32 = 19;
pub const X20: u32 = 20;
pub const X21: u32 = 21;
pub const X22: u32 = 22;
/// Base da tabela de épocas de escrita por página (SMC, Fase 4):
/// callee-saved, salvo/restaurado no prólogo/RET do bloco.
pub const X24: u32 = 24;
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
///
/// `Default` manual (não derivado): `mem_mix` é `[u64; 40]` e o `Default`
/// derivado de arrays só existe até 32 — `Self::new()` já cobre todos os
/// campos.
pub struct Asm {
    pub code: Vec<u32>,
    /// Cache somente-leitura de base/índice de EA (ver `block.rs`):
    /// guest GPR (0..7) cujo valor está em X15 (base) / X16 (índice)
    /// neste ponto da emissão. X15/X16 não são usados como rascunho
    /// em nenhum emissor do bloco, então sobrevivem à execução do
    /// bloco inteiro; a invalidação é por instrução escrita.
    pub ea_base: Option<u8>,
    pub ea_index: Option<u8>,
    /// Mix estático de acessos à memória emitidos neste bloco (só
    /// `load_op`/`store_op` — a família ALU/`mov`, que é o que a forma
    /// LDUR cobre): [L4ok L4no L12ok L12no S4ok S4no S12ok S12no Lidx Sidx
    /// LDR4 LDR2 LDR1 LPOS_NO LNEG LABS
    /// ABS4_NEG ABS4_R1 ABS4_R2 ABS4_R3 ABS4_R4
    /// ABS12_NEG ABS12_R1 ABS12_R2 ABS12_R3 ABS12_R4 SABS4 SABS12
    /// LNEG_FOLD LNEG_FAR LPOS_FOLD LPOS_FAR
    /// SLNEG_FOLD SLNEG_FAR SLPOS_FOLD SLPOS_FAR
    /// ZX_LNEG_FOLD ZX_LNEG_FAR ZX_LPOS_FOLD ZX_LPOS_FAR]
    /// — `ok` = elegível à forma LDUR/STUR estendida (sem índice, disp em
    /// [-256, 255]); `4`/`12` = tamanho 4 / 1-2 bytes; `idx` = com índice.
    /// Os 6 últimos são só de LOADS (diagnóstico da forma `LDR` com offset
    /// imediato, perf3): `LDR4`/`LDR2`/`LDR1` = disp positivo > 255 dentro
    /// do alcance do imediato sem sinal e alinhado ao tamanho (4: ≤16380
    /// %4==0; 2: ≤8190 %2==0; 1: ≤4095); `LPOS_NO` = disp positivo > 255
    /// sem índice mas NÃO elegível (desalinhado ou acima do alcance);
    /// `LNEG` = disp < -256 sem índice; `LABS` = sem base (endereço
    /// absoluto). Os 12 seguintes (diagnóstico perf3 LABS) detalham o
    /// absoluto por faixa de `disp` — as faixas são as coberturas das
    /// formas candidatas ao fix: R1 (0..=0xFFF) = `ADD` imediato (1 insn)
    /// e `LDR` direto p/ parte dela; R2 (≤0xFFFF) = `MOVZ` (1 insn);
    /// R3 (≤0xFFFFFF) = 2× `ADD` imediato; R4 (>0xFFFFFF) = fora do
    /// imediato (só o `MOVZ`+`MOVK`); NEG = endereço ≥ 0x80000000.
    /// `SABS4`/`SABS12` = stores absolutos por tamanho. Os 12 últimos
    /// (diagnóstico perf4 LNEG, ver `MIX_*_FOLD`/`MIX_*_FAR` em
    /// `block.rs`) detalham LNEG/LPOS_NO por COBERTURA do fold
    /// `ADD`/`SUB` imediato: `FOLD` = disp em [-0xFFFFFF, -257] (negativo)
    /// ou (255, 0xFFFFFF] (positivo, fora da forma `LDR` p/ loads — p/
    /// stores e movzx/movsx não há forma `LDR`, então todo disp > 255
    /// conta); `FAR` = além de ±0xFFFFFF (o fold de 2 insns não alcança).
    /// `S*` = stores (`store_op`); `ZX_*` = fontes `Mem` de
    /// movzx/movsx. Diagnóstico de tradução (custo zero no caminho
    /// quente): agregado pelo `Jit` e despejado como `[memmix]`/
    /// `[ldrmix]`/`[labshist]`/`[ldrmix2]` sob `EMU_PROF`.
    pub mem_mix: [u64; 40],
    /// Endereços guest (`disp` como `u32`) de cada load absoluto deste
    /// bloco, na ordem de tradução (diagnóstico perf3 LABS: concentração
    /// — poucos endereços quentes repetidos ou muitos?). Agregado pelo
    /// `Jit` num histograma e despejado como `[labsaddrs]` (top 20) sob
    /// `EMU_PROF`. Custo zero no caminho quente (só tradução).
    pub labs_addrs: Vec<u32>,
    /// Sítios de fault deste bloco: `(posição em palavras, packed)`
    /// onde `packed = (delta << 8) | count_before` (ver
    /// `emit_fault_guard` em `block.rs`). Registrados na tradução
    /// (Fase 4, ACHADO-017): antes o guarda emitia um marcador
    /// `movz w17, #packed` por acesso à memória e o `compile`
    /// varria o código procurando o padrão — 1 insn de host por
    /// acesso, eliminada. O mapa host-PC→eip é este registro.
    pub fault_sites: Vec<(usize, u32)>,
}

impl Default for Asm {
    fn default() -> Self {
        Self::new()
    }
}

impl Asm {
    /// Cria um buffer vazio.
    pub fn new() -> Self {
        Self {
            code: Vec::new(),
            ea_base: None,
            ea_index: None,
            mem_mix: [0; 40],
            labs_addrs: Vec::new(),
            fault_sites: Vec::new(),
        }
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

    /// `ADD Xd, Xn, #imm12, LSL #12` (imediato deslocado: soma
    /// `imm12 << 12`). Base `0x9140_0000` (bit 22 = shift) — encoding
    /// conferida com o binutils (ver `labs_mix.rs` / REPORT.md).
    /// Usado pelo fix perf3 LABS p/ materializar `disp` absoluto em
    /// 2 `ADD`s (`hi` + `lo`) em vez de `MOVZ`+`MOVK`+`ADD`.
    pub fn add_imm_x_lsl12(&mut self, rd: u32, rn: u32, imm: u32) {
        debug_assert!(imm <= 0xFFF);
        self.emit(0x9140_0000 | ((imm & 0xFFF) << 10) | (rn << 5) | rd);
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

    /// `SUB Xd, Xn, Xm` (64 bits, sem flags).
    pub fn sub_reg_x(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0xCB00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    /// `SUB Wd, Wn, Wm` (32 bits, sem flags).
    pub fn sub_reg_w(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x4B00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    /// `SDIV Wd, Wn, Wm` (divisao com sinal, trunca p/ zero; overflow
    /// de -2^31/-1 e divisor zero nao geram excecao no ARM).
    pub fn sdiv_w(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x1AC0_0C00 | (rm << 16) | (rn << 5) | rd);
    }

    /// `SDIV Xd, Xn, Xm` (idem, 64 bits).
    pub fn sdiv_x(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x9AC0_0C00 | (rm << 16) | (rn << 5) | rd);
    }

    /// `UDIV Wd, Wn, Wm` (divisao sem sinal; divisor zero -> 0 no ARM,
    /// quem traduz `div` checa zero antes).
    pub fn udiv_w(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x1AC0_0800 | (rm << 16) | (rn << 5) | rd);
    }

    /// `UDIV Xd, Xn, Xm` (idem, 64 bits).
    pub fn udiv_x(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x9AC0_0800 | (rm << 16) | (rn << 5) | rd);
    }

    /// `UMULL Xd, Wn, Wm` (produto 64 bits sem sinal; metade alta via
    /// `lsr_imm_x` pelo chamador). Nota: UMULH medido retornando 0 em
    /// dispositivo (encoding conferida via capstone) — usar UMULL.
    pub fn umull_x(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x9BA0_7C00 | (rm << 16) | (rn << 5) | rd);
    }

    /// `SMULL Xd, Wn, Wm` (produto 64 bits com sinal; metade alta via
    /// `sbfm_x` ASR pelo chamador. Idem UMULH acima.)
    pub fn smull_x(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x9B20_7C00 | (rm << 16) | (rn << 5) | rd);
    }

    /// `MUL Wd, Wn, Wm` (alias de `MADD Wd, Wn, Wm, WZR`): 32 bits baixos do
    /// produto. Para `imul` x86 os 32 bits baixos são os mesmos com ou sem
    /// sinal; o overflow (CF/OF) é recalculado no host a partir dos
    /// operandos (ver `flags_to_x86`, kind `KIND_IMUL`).
    pub fn mul_w(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x1B00_7C00 | (rm << 16) | (rn << 5) | rd);
    }

    /// `UBFM Wd, Wn, #immr, #imms` (bitfield move sem sinal).
    /// `ubfm_w(d, s, 0, 7)` = `UXTB` (zero-extend byte);
    /// `ubfm_w(d, s, 0, 15)` = `UXTH` (zero-extend half).
    pub fn ubfm_w(&mut self, rd: u32, rn: u32, immr: u32, imms: u32) {
        self.emit(0x5300_0000 | ((immr & 0x3F) << 16) | ((imms & 0x3F) << 10) | (rn << 5) | rd);
    }

    /// `SBFM Wd, Wn, #immr, #imms` (bitfield move com sinal).
    /// `sbfm_w(d, s, 0, 7)` = `SXTB` (sign-extend byte);
    /// `sbfm_w(d, s, 0, 15)` = `SXTH` (sign-extend half).
    pub fn sbfm_w(&mut self, rd: u32, rn: u32, immr: u32, imms: u32) {
        self.emit(0x1300_0000 | ((immr & 0x3F) << 16) | ((imms & 0x3F) << 10) | (rn << 5) | rd);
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

    /// `LDUR Wt, [Xn, #imm]` — offset com sinal de 9 bits (-256..=255).
    /// Ao contrário de `LDR`, aceita deslocamento negativo sem precisar
    /// somá-lo ao registrador base: `[reg+disp]` com disp pequeno vira
    /// `ldr base` + `add base` + `ldur` (3 instruções) em vez do cálculo
    /// de EA completo (`ldr` + `movz`/`movk` + `add` + `add` + `ldr`, 6).
    pub fn ldur_w(&mut self, rt: u32, rn: u32, imm: i32) {
        debug_assert!((-256..=255).contains(&imm));
        self.emit(0xB840_0000 | (((imm as u32) & 0x1FF) << 12) | (rn << 5) | rt);
    }

    /// `LDURB Wt, [Xn, #imm]` — byte com extensão zero, mesmo offset
    /// com sinal de 9 bits do `ldur_w` (encodings conferidos com o
    /// binutils: base 0x38400000).
    pub fn ldur_b(&mut self, rt: u32, rn: u32, imm: i32) {
        debug_assert!((-256..=255).contains(&imm));
        self.emit(0x3840_0000 | (((imm as u32) & 0x1FF) << 12) | (rn << 5) | rt);
    }

    /// `LDURH Wt, [Xn, #imm]` — meia-palavra com extensão zero
    /// (encodings conferidos com o binutils: base 0x78400000).
    pub fn ldur_h(&mut self, rt: u32, rn: u32, imm: i32) {
        debug_assert!((-256..=255).contains(&imm));
        self.emit(0x7840_0000 | (((imm as u32) & 0x1FF) << 12) | (rn << 5) | rt);
    }

    /// `STUR Wt, [Xn, #imm]` — offset com sinal de 9 bits (-256..=255).
    /// Ver `ldur_w`.
    pub fn stur_w(&mut self, rt: u32, rn: u32, imm: i32) {
        debug_assert!((-256..=255).contains(&imm));
        self.emit(0xB800_0000 | (((imm as u32) & 0x1FF) << 12) | (rn << 5) | rt);
    }

    /// `STURB Wt, [Xn, #imm]` (base 0x38000000, conferida com o binutils).
    pub fn stur_b(&mut self, rt: u32, rn: u32, imm: i32) {
        debug_assert!((-256..=255).contains(&imm));
        self.emit(0x3800_0000 | (((imm as u32) & 0x1FF) << 12) | (rn << 5) | rt);
    }

    /// `STURH Wt, [Xn, #imm]` (base 0x78000000, conferida com o binutils).
    pub fn stur_h(&mut self, rt: u32, rn: u32, imm: i32) {
        debug_assert!((-256..=255).contains(&imm));
        self.emit(0x7800_0000 | (((imm as u32) & 0x1FF) << 12) | (rn << 5) | rt);
    }

    /// `STR Wt, [Xn, #imm]` (imm múltiplo de 4).
    pub fn str_w(&mut self, rt: u32, rn: u32, imm: u32) {
        self.emit(0xB900_0000 | (((imm / 4) & 0xFFF) << 10) | (rn << 5) | rt);
    }

    /// `STR Xt, [Xn, #imm]` (imm múltiplo de 8). Usado para guardar o LR
    /// (`X30`, 64 bits) no array de registradores (slots 16..=17).
    pub fn str_x(&mut self, rt: u32, rn: u32, imm: u32) {
        self.emit(0xF900_0000 | (((imm / 8) & 0xFFF) << 10) | (rn << 5) | rt);
    }

    /// `LDR Xt, [Xn, #imm]` (imm múltiplo de 8). Par de `str_x`.
    pub fn ldr_x(&mut self, rt: u32, rn: u32, imm: u32) {
        self.emit(0xF940_0000 | (((imm / 8) & 0xFFF) << 10) | (rn << 5) | rt);
    }

    /// `LDRB Wt, [Xn, #imm]`.
    pub fn ldrb_w(&mut self, rt: u32, rn: u32, imm: u32) {
        self.emit(0x3940_0000 | ((imm & 0xFFF) << 10) | (rn << 5) | rt);
    }

    /// `STRB Wt, [Xn, #imm]`.
    pub fn strb_w(&mut self, rt: u32, rn: u32, imm: u32) {
        self.emit(0x3900_0000 | ((imm & 0xFFF) << 10) | (rn << 5) | rt);
    }

    /// `LDRH Wt, [Xn, #imm]`.
    pub fn ldrh_w(&mut self, rt: u32, rn: u32, imm: u32) {
        self.emit(0x7940_0000 | (((imm / 2) & 0xFFF) << 10) | (rn << 5) | rt);
    }

    /// `STRH Wt, [Xn, #imm]`.
    pub fn strh_w(&mut self, rt: u32, rn: u32, imm: u32) {
        self.emit(0x7900_0000 | (((imm / 2) & 0xFFF) << 10) | (rn << 5) | rt);
    }

    /// `ADD Wd, Wn, Wm`.
    pub fn add_reg_w(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x0B00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    /// `ADD Xd, Xn, Xm`.
    pub fn add_reg_x64(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x8B00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    /// `MOV Xd, Xn` (alias `ORR Xd, XZR, Xn`).
    pub fn mov_reg_x(&mut self, rd: u32, rn: u32) {
        self.emit(0xAA00_03E0 | (rn << 16) | rd);
    }

    /// `BR Xn` (salto indireto para o endereço em `Xn`).
    pub fn br_x(&mut self, rn: u32) {
        self.emit(0xD61F_0000 | (rn << 5));
    }

    /// `BLR Xn` (chamada indireta: `X30 = PC+4`, salta para `Xn`).
    /// Codificação conferida contra `aarch64-linux-gnu-as`
    /// (`blr x9` = `0xD63F0120`).
    pub fn blr_x(&mut self, rn: u32) {
        self.emit(0xD63F_0000 | (rn << 5));
    }

    /// `FRINTZ Dd, Dn` (arredonda para inteiro em direção a zero).
    /// Codificação conferida contra `aarch64-linux-gnu-as`
    /// (`frintz d0, d1` = `0x1E65C020`).
    pub fn frintz_d(&mut self, rd: u32, rn: u32) {
        self.emit(0x1E65_C000 | (rn << 5) | rd);
    }

    /// `FRINTN Dd, Dn` (arredonda para o inteiro mais próximo, meio para
    /// par). É exatamente o `f64::round_ties_even` do Rust (usado pelo
    /// interpretador no `fprem1`): modo fixo, independente do `FPCR`.
    /// Codificação conferida contra `aarch64-linux-gnu-as`
    /// (`frintn d0, d1` = `0x1E644020`).
    pub fn frintn_d(&mut self, rd: u32, rn: u32) {
        self.emit(0x1E64_4000 | (rn << 5) | rd);
    }

    /// `ADR Xd, #imm` (endereço de `PC + imm`, `imm` com sinal de 21 bits).
    pub fn adr_x(&mut self, rd: u32, imm: i32) {
        debug_assert!((-1 << 20..1 << 20).contains(&imm));
        // imm21 com sinal: immlo = bits [1:0], immhi = bits [20:2].
        // (A forma antiga mascarava 20 bits e quebrava offsets negativos.)
        let u = (imm as u32) & 0x1F_FFFF;
        self.emit(0x1000_0000 | ((u & 3) << 29) | (((u >> 2) & 0x7_FFFF) << 5) | rd);
    }

    /// `BL #off` (off em instruções, relativo a esta instrução).
    pub fn bl(&mut self, off_words: i32) {
        let imm26 = (off_words as u32) & 0x03FF_FFFF;
        self.emit(0x9400_0000 | imm26);
    }

    /// `MOV Wd, Wn` (alias `ORR Wd, WZR, Wn`).
    pub fn mov_reg_w(&mut self, rd: u32, rn: u32) {
        self.emit(0x2A00_03E0 | (rn << 16) | rd);
    }

    /// `LDR Wt, [Xn, Xm]`.
    pub fn ldr_w_reg(&mut self, rt: u32, rn: u32, rm: u32) {
        self.emit(0xB860_6800 | (rm << 16) | (rn << 5) | rt);
    }

    /// `STR Wt, [Xn, Xm]`.
    pub fn str_w_reg(&mut self, rt: u32, rn: u32, rm: u32) {
        self.emit(0xB820_6800 | (rm << 16) | (rn << 5) | rt);
    }

    /// `LDR Wt, [Xn, Wm, UXTW #2]` (índice de tabela de u32).
    /// Conferido contra `aarch64-linux-gnu-as` (Fase 4).
    pub fn ldr_w_reg_uxtw2(&mut self, rt: u32, rn: u32, rm: u32) {
        self.emit(0xB860_5800 | (rm << 16) | (rn << 5) | rt);
    }

    /// `STR Wt, [Xn, Wm, UXTW #2]`.
    pub fn str_w_reg_uxtw2(&mut self, rt: u32, rn: u32, rm: u32) {
        self.emit(0xB820_5800 | (rm << 16) | (rn << 5) | rt);
    }

    /// `CBZ Xt, #off` (off em instruções; `patch_bcond` preenche).
    pub fn cbz_x(&mut self, rt: u32, off_words: i32) {
        let imm19 = (off_words as u32) & 0x7FFFF;
        self.emit(0xB400_0000 | (imm19 << 5) | rt);
    }

    /// `REV Wd, Wn` (byte-swap de 32 bits).
    pub fn rev_w(&mut self, rd: u32, rn: u32) {
        self.emit(0x5AC0_0800 | (rn << 5) | rd);
    }

    /// `CLZ Wd, Wn` (zeros à esquerda).
    pub fn clz_w(&mut self, rd: u32, rn: u32) {
        self.emit(0x5AC0_1000 | (rn << 5) | rd);
    }

    /// `RBIT Wd, Wn` (inverte a ordem dos bits).
    pub fn rbit_w(&mut self, rd: u32, rn: u32) {
        self.emit(0x5AC0_0000 | (rn << 5) | rd);
    }

    /// `ROR Wd, Wn, Wm`.
    pub fn ror_w_reg(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x1AC0_2C00 | (rm << 16) | (rn << 5) | rd);
    }

    /// `EXTR Wd, Wn, Wm, #lsb` (com Wn==Wm é `ROR Wd, Wn, #lsb`).
    pub fn extr_w(&mut self, rd: u32, rn: u32, rm: u32, lsb: u32) {
        self.emit(0x1380_0000 | (rm << 16) | ((lsb & 31) << 10) | (rn << 5) | rd);
    }

    /// `LDRB Wt, [Xn, Xm]`.
    pub fn ldrb_w_reg(&mut self, rt: u32, rn: u32, rm: u32) {
        self.emit(0x3860_6800 | (rm << 16) | (rn << 5) | rt);
    }

    /// `STRB Wt, [Xn, Xm]`.
    pub fn strb_w_reg(&mut self, rt: u32, rn: u32, rm: u32) {
        self.emit(0x3820_6800 | (rm << 16) | (rn << 5) | rt);
    }

    /// `LDRH Wt, [Xn, Xm]`.
    pub fn ldrh_w_reg(&mut self, rt: u32, rn: u32, rm: u32) {
        self.emit(0x7860_6800 | (rm << 16) | (rn << 5) | rt);
    }

    /// `STRH Wt, [Xn, Xm]`.
    pub fn strh_w_reg(&mut self, rt: u32, rn: u32, rm: u32) {
        self.emit(0x7820_6800 | (rm << 16) | (rn << 5) | rt);
    }

    /// `ADD Xd, Xn, Wm, UXTW #0` (estende o `Wm` de 32→64 bits sem sinal).
    pub fn add_x_xtw(&mut self, rd: u32, rn: u32, rm: u32) {
        // option=010 (UXTW) em bits [15:13]; imm3=0.
        self.emit(0x8B20_4000 | (rm << 16) | (rn << 5) | rd);
    }

    /// `ADD Wd, Wn, Wm, LSL #scale` (`scale` 0..=3).
    pub fn add_w_lsl(&mut self, rd: u32, rn: u32, rm: u32, scale: u32) {
        self.emit(0x0B00_0000 | (rm << 16) | (scale << 10) | (rn << 5) | rd);
    }

    /// `LSL Wd, Wn, #shift` (alias `UBFM Wd, Wn, #(-shift mod 32), #(31-shift)`).
    pub fn lsl_imm_w(&mut self, rd: u32, rn: u32, shift: u32) {
        let s = shift & 31;
        let immr = (32 - s) & 31;
        let imms = 31 - s;
        self.emit(0x5300_0000 | (immr << 16) | (imms << 10) | (rn << 5) | rd);
    }

    /// `LSR Wd, Wn, #shift`.
    pub fn lsr_imm_w(&mut self, rd: u32, rn: u32, shift: u32) {
        // UBFM Wd, Wn, #shift, #31
        self.emit(0x5300_0000 | ((shift & 31) << 16) | (31 << 10) | (rn << 5) | rd);
    }

    /// `ASR Wd, Wn, #shift`.
    pub fn asr_imm_w(&mut self, rd: u32, rn: u32, shift: u32) {
        // SBFM Wd, Wn, #shift, #31
        self.emit(0x1300_0000 | ((shift & 31) << 16) | (31 << 10) | (rn << 5) | rd);
    }

    /// `LSL Wd, Wn, Wm` (contagem em registrador).
    pub fn lsl_reg_w(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x1AC0_2000 | (rm << 16) | (rn << 5) | rd);
    }

    /// `LSR Wd, Wn, Wm`.
    pub fn lsr_reg_w(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x1AC0_2400 | (rm << 16) | (rn << 5) | rd);
    }

    /// `ASR Wd, Wn, Wm`.
    pub fn asr_reg_w(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x1AC0_2800 | (rm << 16) | (rn << 5) | rd);
    }

    /// `CSEL Xd, Xn, Xm, cond`.
    pub fn csel_x(&mut self, rd: u32, rn: u32, rm: u32, cond: u32) {
        self.emit(0x9A80_0000 | (rm << 16) | (cond << 12) | (rn << 5) | rd);
    }

    /// `CSEL Wd, Wn, Wm, cond` (32 bits).
    pub fn csel_w(&mut self, rd: u32, rn: u32, rm: u32, cond: u32) {
        self.emit(0x1A80_0000 | (rm << 16) | (cond << 12) | (rn << 5) | rd);
    }

    /// `AND Wd, Wn, Wm` (sem tocar em NZCV).
    ///
    /// Não há `and_imm_w`: o imediato lógico do AArch64 usa a codificação
    /// (N, immr, imms), NÃO um imediato de 12 bits — a versão anterior
    /// (`0x12000000 | (imm<<10)`) colocava o valor no campo `imms` e
    /// `& 7` virava máscara `0xFF` (o `top` da FPU ia para 255 e saía do
    /// array; ver `jit-x87-findings.md` §5). Para `& 7`/`& 1` use
    /// `ubfm_w(rd, rn, 0, 2)` / `ubfm_w(rd, rn, 0, 0)`.
    pub fn and_reg_w(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x0A00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    /// `AND Xd, Xn, Xm`.
    pub fn and_reg_x(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x8A00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    /// `ORR Xd, Xn, Xm`.
    pub fn orr_reg_x(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0xAA00_0000 | (rm << 16) | (rn << 5) | rd);
    }

    /// `BIC Wd, Wn, Wm` (`Rd = Rn & ~Rm`, sem tocar em NZCV).
    pub fn bic_reg_w(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x0A20_0000 | (rm << 16) | (rn << 5) | rd);
    }

    /// Carrega um `u64` imediato num X (movz + até 3 movk).
    pub fn mov_imm_x64(&mut self, rd: u32, v: u64) {
        self.movz_x(rd, (v & 0xFFFF) as u16, 0);
        if (v >> 16) & 0xFFFF != 0 {
            self.movk_x(rd, ((v >> 16) & 0xFFFF) as u16, 16);
        }
        if (v >> 32) & 0xFFFF != 0 {
            self.movk_x(rd, ((v >> 32) & 0xFFFF) as u16, 32);
        }
        if (v >> 48) & 0xFFFF != 0 {
            self.movk_x(rd, ((v >> 48) & 0xFFFF) as u16, 48);
        }
    }

    // ---- Ponto flutuante (double, 64 bits) ----
    //
    // Codificações verificadas contra o LLVM (`rustc --target
    // aarch64-unknown-linux-gnu` com `asm!`, ver
    // `out/validate-render/jit-x87-findings.md` §2). A aritmética é IEEE 754
    // double, bit-idêntica à do interpretador (que já usa `f64` — os 80 bits
    // do x87 são aproximados para `f64` lá também).

    /// `FMOV Dd, Xn` — move 64 bits de GPR para FP.
    pub fn fmov_d_x(&mut self, rd: u32, rn: u32) {
        self.emit(0x9E67_0000 | (rn << 5) | rd);
    }

    /// `FMOV Xd, Dn` — move FP para GPR de 64 bits.
    pub fn fmov_x_d(&mut self, rd: u32, rn: u32) {
        self.emit(0x9E66_0000 | (rn << 5) | rd);
    }

    /// `FADD Dd, Dn, Dm` (double).
    pub fn fadd_d(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x1E60_2800 | (rm << 16) | (rn << 5) | rd);
    }

    /// `FSUB Dd, Dn, Dm` (double).
    pub fn fsub_d(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x1E60_3800 | (rm << 16) | (rn << 5) | rd);
    }

    /// `FMUL Dd, Dn, Dm` (double).
    pub fn fmul_d(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x1E60_0800 | (rm << 16) | (rn << 5) | rd);
    }

    /// `FDIV Dd, Dn, Dm` (double).
    pub fn fdiv_d(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x1E60_1800 | (rm << 16) | (rn << 5) | rd);
    }

    /// `FSQRT Dd, Dn` (double).
    pub fn fsqrt_d(&mut self, rd: u32, rn: u32) {
        self.emit(0x1E61_C000 | (rn << 5) | rd);
    }

    /// `FNEG Dd, Dn` (double).
    pub fn fneg_d(&mut self, rd: u32, rn: u32) {
        self.emit(0x1E61_4000 | (rn << 5) | rd);
    }

    /// `FABS Dd, Dn` (double).
    pub fn fabs_d(&mut self, rd: u32, rn: u32) {
        self.emit(0x1E60_C000 | (rn << 5) | rd);
    }

    /// `FRINTA Dd, Dn` — arredonda para o inteiro mais próximo, meio para
    /// longe de zero. É exatamente o `f64::round` do Rust (usado pelo
    /// interpretador no `frndint`).
    pub fn frinta_d(&mut self, rd: u32, rn: u32) {
        self.emit(0x1E66_4000 | (rn << 5) | rd);
    }

    /// `FCMP Dn, Dm` — compara doubles e grava NZCV.
    pub fn fcmp_d(&mut self, rn: u32, rm: u32) {
        self.emit(0x1E60_2000 | (rm << 16) | (rn << 5));
    }

    /// `FCMP Dn, #0.0`.
    pub fn fcmpz_d(&mut self, rn: u32) {
        self.emit(0x1E60_2008 | (rn << 5));
    }

    /// `FCVT Dd, Sn` — float32 para double.
    pub fn fcvt_d_s(&mut self, rd: u32, rn: u32) {
        self.emit(0x1E22_C000 | (rn << 5) | rd);
    }

    /// `FCVT Sd, Dn` — double para float32.
    pub fn fcvt_s_d(&mut self, rd: u32, rn: u32) {
        self.emit(0x1E62_4000 | (rn << 5) | rd);
    }

    /// `SCVTF Dd, Wn` — int32 para double.
    pub fn scvtf_d_w(&mut self, rd: u32, rn: u32) {
        self.emit(0x1E62_0000 | (rn << 5) | rd);
    }

    /// `SCVTF Dd, Xn` — int64 para double.
    pub fn scvtf_d_x(&mut self, rd: u32, rn: u32) {
        self.emit(0x9E62_0000 | (rn << 5) | rd);
    }

    /// `FCVTZS Wd, Dn` — double para int32 (trunca para zero, satura).
    /// Igual ao `as i32` do Rust (trunca + satura).
    pub fn fcvtzs_w_d(&mut self, rd: u32, rn: u32) {
        self.emit(0x1E78_0000 | (rn << 5) | rd);
    }

    /// `FCVTZS Xd, Dn` — double para int64 (trunca para zero, satura).
    pub fn fcvtzs_x_d(&mut self, rd: u32, rn: u32) {
        self.emit(0x9E78_0000 | (rn << 5) | rd);
    }

    /// `LDR Dt, [Xn, Xm]` (double, offset por registrador, em bytes).
    pub fn ldr_d_reg(&mut self, rt: u32, rn: u32, rm: u32) {
        self.emit(0xFC60_6800 | (rm << 16) | (rn << 5) | rt);
    }

    /// `STR Dt, [Xn, Xm]` (double, offset por registrador, em bytes).
    pub fn str_d_reg(&mut self, rt: u32, rn: u32, rm: u32) {
        self.emit(0xFC20_6800 | (rm << 16) | (rn << 5) | rt);
    }

    /// `LDR St, [Xn, Xm]` (float, offset por registrador, em bytes).
    pub fn ldr_s_reg(&mut self, rt: u32, rn: u32, rm: u32) {
        self.emit(0xBC60_6800 | (rm << 16) | (rn << 5) | rt);
    }

    /// `STR St, [Xn, Xm]` (float, offset por registrador, em bytes).
    pub fn str_s_reg(&mut self, rt: u32, rn: u32, rm: u32) {
        self.emit(0xBC20_6800 | (rm << 16) | (rn << 5) | rt);
    }

    /// `LDR Dt, [Xn, #imm]` (double, offset imediato, múltiplo de 8, 0..=2040).
    pub fn ldr_d(&mut self, rt: u32, rn: u32, imm: u32) {
        debug_assert!(imm % 8 == 0 && imm <= 2040);
        self.emit(0xFD40_0000 | ((imm / 8) << 10) | (rn << 5) | rt);
    }

    /// `STR Dt, [Xn, #imm]` (double, offset imediato, múltiplo de 8, 0..=2040).
    pub fn str_d(&mut self, rt: u32, rn: u32, imm: u32) {
        debug_assert!(imm % 8 == 0 && imm <= 2040);
        self.emit(0xFD00_0000 | ((imm / 8) << 10) | (rn << 5) | rt);
    }

    /// `LDR St, [Xn, #imm]` (float, offset imediato, múltiplo de 4, 0..=1020).
    pub fn ldr_s(&mut self, rt: u32, rn: u32, imm: u32) {
        debug_assert!(imm % 4 == 0 && imm <= 1020);
        self.emit(0xBD40_0000 | ((imm / 4) << 10) | (rn << 5) | rt);
    }

    /// `STR St, [Xn, #imm]` (float, offset imediato, múltiplo de 4, 0..=1020).
    pub fn str_s(&mut self, rt: u32, rn: u32, imm: u32) {
        debug_assert!(imm % 4 == 0 && imm <= 1020);
        self.emit(0xBD00_0000 | ((imm / 4) << 10) | (rn << 5) | rt);
    }

    /// `LDR Ht, [Xn, #imm]` (half, offset imediato, múltiplo de 2, 0..=510).
    /// ATENÇÃO: `Ht` é o registrador FP/SIMD de meia precisão, NÃO o GPR
    /// `Wt` — para meia palavra de GPR use `ldrh_w` (0x79400000).
    pub fn ldr_h(&mut self, rt: u32, rn: u32, imm: u32) {
        debug_assert!(imm % 2 == 0 && imm <= 510);
        self.emit(0x7D40_0000 | ((imm / 2) << 10) | (rn << 5) | rt);
    }

    /// `STR Ht, [Xn, #imm]` (half, offset imediato, múltiplo de 2, 0..=510).
    /// ATENÇÃO: `Ht` é o registrador FP/SIMD de meia precisão, NÃO o GPR
    /// `Wt` — para meia palavra de GPR use `strh_w` (0x79000000).
    pub fn str_h(&mut self, rt: u32, rn: u32, imm: u32) {
        debug_assert!(imm % 2 == 0 && imm <= 510);
        self.emit(0x7D00_0000 | ((imm / 2) << 10) | (rn << 5) | rt);
    }

    /// `CBZ Wt, #off` (off em instruções, relativo a esta instrução).
    pub fn cbz_w(&mut self, rt: u32, off_words: i32) {
        let imm19 = (off_words as u32) & 0x7FFFF;
        self.emit(0x3400_0000 | (imm19 << 5) | rt);
    }

    /// `CBNZ Wt, #off` (off em instruções, relativo a esta instrução).
    /// Mesmo campo imm19 do `CBZ`/`B.cond` — `patch_bcond` serve para os três.
    pub fn cbnz_w(&mut self, rt: u32, off_words: i32) {
        let imm19 = (off_words as u32) & 0x7FFFF;
        self.emit(0x3500_0000 | (imm19 << 5) | rt);
    }

    /// `CBNZ Xt, #off` (64 bits; mesmo imm19 do `CBZ`/`B.cond`).
    pub fn cbnz_x(&mut self, rt: u32, off_words: i32) {
        let imm19 = (off_words as u32) & 0x7FFFF;
        self.emit(0xB500_0000 | (imm19 << 5) | rt);
    }

    /// `EOR Xd, Xn, Xm` (64 bits, sem flags).
    pub fn eor_reg_x(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0xCA00_0000 | (rm << 16) | (rn << 5) | rd);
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

    /// `SUB Xd, Xn, #imm` (SP pode ser `Xn`/`Xd`).
    pub fn sub_imm_x_sp(&mut self, rd: u32, rn: u32, imm: u32) {
        // imm12 ocupa [21:10]; op=1 (SUB), S=0, shift=0.
        self.emit(0xD100_0000 | ((imm & 0xFFF) << 10) | (rn << 5) | rd);
    }

    /// `ADD Xd, Xn, #imm` (SP permitido).
    pub fn add_imm_x_sp(&mut self, rd: u32, rn: u32, imm: u32) {
        self.emit(0x9100_0000 | ((imm & 0xFFF) << 10) | (rn << 5) | rd);
    }

    /// `STP Xt1, Xt2, [Xn, #imm]` (imm múltiplo de 8, faixa ±512).
    pub fn stp_x(&mut self, rt: u32, rt2: u32, rn: u32, imm: i32) {
        let imm7 = ((imm / 8) as u32) & 0x7F;
        self.emit(0xA900_0000 | (imm7 << 15) | (rt2 << 10) | (rn << 5) | rt);
    }

    /// `LDP Xt1, Xt2, [Xn, #imm]` (imm múltiplo de 8, faixa ±512).
    pub fn ldp_x(&mut self, rt: u32, rt2: u32, rn: u32, imm: i32) {
        let imm7 = ((imm / 8) as u32) & 0x7F;
        self.emit(0xA940_0000 | (imm7 << 15) | (rt2 << 10) | (rn << 5) | rt);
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

    // ---- NEON / SIMD (128 bits) ----
    //
    // Codificações verificadas contra `aarch64-linux-gnu-as`
    // (ver `out-neon-probe.s` / `out-neon-probe.o` no worktree
    // `impl/jit-sse-work`): cada função abaixo tem a palavra exata
    // conferida no `objdump` da sonda. Os helpers `v3`/`v2` emitem as
    // formas de 3/2 registradores com os campos `rm`/`rn`/`rd` nas
    // posições padrão.

    fn v3(&mut self, base: u32, rd: u32, rn: u32, rm: u32) {
        self.emit(base | (rm << 16) | (rn << 5) | rd);
    }

    fn v2(&mut self, base: u32, rd: u32, rn: u32) {
        self.emit(base | (rn << 5) | rd);
    }

    /// `LDR Qt, [Xn, #imm]` (imm múltiplo de 16, 0..=32760).
    pub fn ldr_q(&mut self, rt: u32, rn: u32, imm: u32) {
        debug_assert!(imm % 16 == 0 && imm <= 32760);
        self.emit(0x3DC0_0000 | ((imm / 16) << 10) | (rn << 5) | rt);
    }

    /// `STR Qt, [Xn, #imm]` (imm múltiplo de 16, 0..=32760).
    pub fn str_q(&mut self, rt: u32, rn: u32, imm: u32) {
        debug_assert!(imm % 16 == 0 && imm <= 32760);
        self.emit(0x3D80_0000 | ((imm / 16) << 10) | (rn << 5) | rt);
    }

    /// `LDR Qt, [Xn, Xm]` (offset por registrador).
    pub fn ldr_q_reg(&mut self, rt: u32, rn: u32, rm: u32) {
        self.emit(0x3CE0_6800 | (rm << 16) | (rn << 5) | rt);
    }

    /// `STR Qt, [Xn, Xm]` (offset por registrador).
    pub fn str_q_reg(&mut self, rt: u32, rn: u32, rm: u32) {
        self.emit(0x3CA0_6800 | (rm << 16) | (rn << 5) | rt);
    }

    /// `FADD Vd.4S, Vn.4S, Vm.4S` / `Vd.2D, Vn.2D, Vm.2D`.
    /// `double=false` → 4S, `true` → 2D.
    pub fn fadd_v(&mut self, rd: u32, rn: u32, rm: u32, double: bool) {
        self.v3(if double { 0x4E60_D400 } else { 0x4E20_D400 }, rd, rn, rm);
    }

    /// `FSUB` vetorial (mesma convenção do `fadd_v`).
    pub fn fsub_v(&mut self, rd: u32, rn: u32, rm: u32, double: bool) {
        self.v3(if double { 0x4EE0_D400 } else { 0x4EA0_D400 }, rd, rn, rm);
    }

    /// `FMUL` vetorial (mesma convenção do `fadd_v`).
    pub fn fmul_v(&mut self, rd: u32, rn: u32, rm: u32, double: bool) {
        self.v3(if double { 0x6E60_DC00 } else { 0x6E20_DC00 }, rd, rn, rm);
    }

    /// `FDIV` vetorial (mesma convenção do `fadd_v`).
    pub fn fdiv_v(&mut self, rd: u32, rn: u32, rm: u32, double: bool) {
        self.v3(if double { 0x6E60_FC00 } else { 0x6E20_FC00 }, rd, rn, rm);
    }

    /// `FSQRT Vd.4S/2D, Vn.4S/2D`.
    pub fn fsqrt_v(&mut self, rd: u32, rn: u32, double: bool) {
        self.v2(if double { 0x6EE1_F800 } else { 0x6EA1_F800 }, rd, rn);
    }

    /// `FMIN` vetorial.
    pub fn fmin_v(&mut self, rd: u32, rn: u32, rm: u32, double: bool) {
        self.v3(if double { 0x4EE0_F400 } else { 0x4EA0_F400 }, rd, rn, rm);
    }

    /// `FMAX` vetorial.
    pub fn fmax_v(&mut self, rd: u32, rn: u32, rm: u32, double: bool) {
        self.v3(if double { 0x4E60_F400 } else { 0x4E20_F400 }, rd, rn, rm);
    }

    /// `FCMEQ` vetorial (0 = igual, por lane).
    pub fn fcmeq_v(&mut self, rd: u32, rn: u32, rm: u32, double: bool) {
        self.v3(if double { 0x4E60_E400 } else { 0x4E20_E400 }, rd, rn, rm);
    }

    /// `FCMGT` vetorial (`Vn > Vm`, por lane).
    pub fn fcmgt_v(&mut self, rd: u32, rn: u32, rm: u32, double: bool) {
        self.v3(if double { 0x6EE0_E400 } else { 0x6EA0_E400 }, rd, rn, rm);
    }

    /// `FCMGE` vetorial (`Vn >= Vm`, por lane).
    pub fn fcmge_v(&mut self, rd: u32, rn: u32, rm: u32, double: bool) {
        self.v3(if double { 0x6E60_E400 } else { 0x6E20_E400 }, rd, rn, rm);
    }

    /// `FADD Sd, Sn, Sm` (single).
    pub fn fadd_s(&mut self, rd: u32, rn: u32, rm: u32) {
        self.v3(0x1E20_2800, rd, rn, rm);
    }

    /// `FSUB Sd, Sn, Sm` (single).
    pub fn fsub_s(&mut self, rd: u32, rn: u32, rm: u32) {
        self.v3(0x1E20_3800, rd, rn, rm);
    }

    /// `FMUL Sd, Sn, Sm` (single).
    pub fn fmul_s(&mut self, rd: u32, rn: u32, rm: u32) {
        self.v3(0x1E20_0800, rd, rn, rm);
    }

    /// `FDIV Sd, Sn, Sm` (single).
    pub fn fdiv_s(&mut self, rd: u32, rn: u32, rm: u32) {
        self.v3(0x1E20_1800, rd, rn, rm);
    }

    /// `FSUB Dd, Dn, Dm` (double) — par do `fadd_d` existente.
    pub fn fsub_d2(&mut self, rd: u32, rn: u32, rm: u32) {
        self.v3(0x1E60_3800, rd, rn, rm);
    }

    /// `FMUL Dd, Dn, Dm` (double) — par do `fadd_d` existente.
    pub fn fmul_d2(&mut self, rd: u32, rn: u32, rm: u32) {
        self.v3(0x1E60_0800, rd, rn, rm);
    }

    /// `FSQRT Sd, Sn` (single).
    pub fn fsqrt_s(&mut self, rd: u32, rn: u32) {
        self.v2(0x1E21_C000, rd, rn);
    }

    /// `FCMP Sn, Sm` (single) — grava NZCV.
    pub fn fcmp_s(&mut self, rn: u32, rm: u32) {
        self.emit(0x1E21_2000 | (rm << 16) | (rn << 5));
    }

    /// `FCMP Sn, #0.0` (single).
    pub fn fcmpz_s(&mut self, rn: u32) {
        self.emit(0x1E20_2008 | (rn << 5));
    }

    /// `FCSEL Sd, Sn, Sm, cond` (single).
    pub fn fcsel_s(&mut self, rd: u32, rn: u32, rm: u32, cond: u32) {
        // Base sem o campo Rm ([20:16]) — 0x1E22 tinha o bit 17 setado e
        // o rm saía como `rm|2` (confirmado com capstone: fcsel com rm=0
        // decodificava como rm=2).
        self.emit(0x1E20_0C00 | (rm << 16) | (cond << 12) | (rn << 5) | rd);
    }

    /// `FCSEL Dd, Dn, Dm, cond` (double).
    pub fn fcsel_d(&mut self, rd: u32, rn: u32, rm: u32, cond: u32) {
        self.emit(0x1E60_0C00 | (rm << 16) | (cond << 12) | (rn << 5) | rd);
    }

    /// `AND Vd.16B, Vn.16B, Vm.16B`.
    pub fn and_v(&mut self, rd: u32, rn: u32, rm: u32) {
        self.v3(0x4E20_1C00, rd, rn, rm);
    }

    /// `ORR Vd.16B, Vn.16B, Vm.16B`.
    pub fn orr_v(&mut self, rd: u32, rn: u32, rm: u32) {
        self.v3(0x4EA0_1C00, rd, rn, rm);
    }

    /// `EOR Vd.16B, Vn.16B, Vm.16B`.
    pub fn eor_v(&mut self, rd: u32, rn: u32, rm: u32) {
        self.v3(0x6E20_1C00, rd, rn, rm);
    }

    /// `BIC Vd.16B, Vn.16B, Vm.16B` (`Rd = Rn & ~Rm`).
    pub fn bic_v(&mut self, rd: u32, rn: u32, rm: u32) {
        self.v3(0x4E60_1C00, rd, rn, rm);
    }

    /// `BSL Vd.16B, Vn.16B, Vm.16B` — o seletor é o PRÓPRIO destino
    /// (lido e escrito): `Vd = (Vd & Vn) | (~Vd & Vm)`, i.e.
    /// `Vd[i] ? Vn[i] : Vm[i]`. NÃO é o "select" usual (`máscara ?
    /// valor : antigo`) — para esse padrão use `bit_v` (o seletor é
    /// `Vm`). Verificado por probe (`out/probe-bsl*.s`, QEMU).
    pub fn bsl_v(&mut self, rd: u32, rn: u32, rm: u32) {
        self.v3(0x6E60_1C00, rd, rn, rm);
    }

    /// `BIT Vd.16B, Vn.16B, Vm.16B` — `Vd = (Vm & Vn) | (~Vm & Vd)`,
    /// i.e. `Vm[i] ? Vn[i] : Vd[i]`. É o "select" usual: com
    /// `bit_v(qout, valor, máscara)`, lanes com a máscara em 1 pegam
    /// `valor` e as demais mantêm `qout`. Verificado por probe
    /// (`out/probe-bsl3.s`, QEMU).
    pub fn bit_v(&mut self, rd: u32, rn: u32, rm: u32) {
        self.v3(0x6EA0_1C00, rd, rn, rm);
    }

    /// `MVN Vd.16B, Vn.16B` (NOT vetorial).
    pub fn mvn_v(&mut self, rd: u32, rn: u32) {
        self.v2(0x6E20_5800, rd, rn);
    }

    /// Soma/subtração inteira vetorial.
    ///
    /// `size`: 0 = 16B, 1 = 8H, 2 = 4S, 3 = 2D. `sub=false` → ADD,
    /// `true` → SUB.
    pub fn addsub_v(&mut self, rd: u32, rn: u32, rm: u32, size: u32, sub: bool) {
        let base = if sub { 0x6E20_8400 } else { 0x4E20_8400 } | (size << 22);
        self.v3(base, rd, rn, rm);
    }

    /// `CMEQ` vetorial (igualdade por elemento). `size` como em `addsub_v`.
    pub fn cmeq_v(&mut self, rd: u32, rn: u32, rm: u32, size: u32) {
        self.v3(0x6E20_8C00 | (size << 22), rd, rn, rm);
    }

    /// `CMGT` vetorial (maior-que com sinal, por elemento).
    pub fn cmgt_v(&mut self, rd: u32, rn: u32, rm: u32, size: u32) {
        self.v3(0x4E20_3400 | (size << 22), rd, rn, rm);
    }

    /// `UMIN`/`UMAX` vetorial (sem sinal). `size` como em `addsub_v`.
    pub fn uminmax_v(&mut self, rd: u32, rn: u32, rm: u32, size: u32, is_max: bool) {
        let base = if is_max { 0x6E20_6400 } else { 0x6E20_6C00 } | (size << 22);
        self.v3(base, rd, rn, rm);
    }

    /// `SMIN`/`SMAX` vetorial (com sinal). `size` como em `addsub_v`.
    pub fn sminmax_v(&mut self, rd: u32, rn: u32, rm: u32, size: u32, is_max: bool) {
        let base = if is_max { 0x4E20_6400 } else { 0x4E20_6C00 } | (size << 22);
        self.v3(base, rd, rn, rm);
    }

    /// Soma/subtração inteira vetorial com saturação.
    ///
    /// `size`: 0 = 16B, 1 = 8H. `sub`/`unsigned` escolhem SQADD/UQADD/
    /// SQSUB/UQSUB.
    pub fn sataddsub_v(&mut self, rd: u32, rn: u32, rm: u32, size: u32, sub: bool, unsigned: bool) {
        let base = match (sub, unsigned) {
            (false, false) => 0x4E20_0C00,
            (false, true) => 0x6E20_0C00,
            (true, false) => 0x4E20_2C00,
            (true, true) => 0x6E20_2C00,
        } | (size << 22);
        self.v3(base, rd, rn, rm);
    }

    /// `URHADD` vetorial — média com arredondamento p/ cima
    /// (`(a+b+1)>>1`). `size`: 0 = 16B, 1 = 8H.
    pub fn urhadd_v(&mut self, rd: u32, rn: u32, rm: u32, size: u32) {
        self.v3(0x6E20_1400 | (size << 22), rd, rn, rm);
    }

    /// `MUL Vd.8H, Vn.8H, Vm.8H` (low 16 bits do produto).
    pub fn mul_v8h(&mut self, rd: u32, rn: u32, rm: u32) {
        self.v3(0x4E60_9C00, rd, rn, rm);
    }

    /// `SMULL`/`UMULL` (low) ou `SMULL2`/`UMULL2` (high):
    /// multiplica 4H→4S (`wide=false`) ou 2S→2D (`wide=true`).
    /// `high=false` → parte baixa, `true` → parte alta.
    pub fn mull_v(&mut self, rd: u32, rn: u32, rm: u32, wide: bool, high: bool, unsigned: bool) {
        let base = match (wide, high, unsigned) {
            (false, false, false) => 0x0E60_C000,
            (false, true, false) => 0x4E60_C000,
            (false, false, true) => 0x2E60_C000,
            (false, true, true) => 0x6E60_C000,
            (true, false, false) => 0x0EA0_C000,
            (true, true, false) => 0x4EA0_C000,
            (true, false, true) => 0x2EA0_C000,
            (true, true, true) => 0x6EA0_C000,
        };
        self.v3(base, rd, rn, rm);
    }

    /// `ADDP Vd.4S, Vn.4S, Vm.4S` (soma de pares adjacentes).
    pub fn addp_v4s(&mut self, rd: u32, rn: u32, rm: u32) {
        self.v3(0x4EA0_BC00, rd, rn, rm);
    }

    /// `SQXTN` (metade baixa) / `SQXTN2` (metade alta): estreita com
    /// saturação com sinal. `wide=false` → 4S→4H/8H; `true` → 2D→2S/4S.
    pub fn sqxtn_v(&mut self, rd: u32, rn: u32, wide: bool, high: bool) {
        let base = match (wide, high) {
            (false, false) => 0x0E61_4800,
            (false, true) => 0x4E61_4800,
            (true, false) => 0x0EA1_4800,
            (true, true) => 0x4EA1_4800,
        };
        self.v2(base, rd, rn);
    }

    /// `SQXTUN`/`SQXTUN2` (saturação sem sinal), forma 4S→4H/8H.
    /// (`packuswb` usa a forma 8H→8B, `sqxtun_v8b`.)
    pub fn sqxtun_v(&mut self, rd: u32, rn: u32, high: bool) {
        self.v2(if high { 0x6E61_2800 } else { 0x2E61_2800 }, rd, rn);
    }

    /// `SQXTN` (metade baixa) / `SQXTN2` (metade alta): estreita
    /// 8H→8B/16B com saturação com sinal (`packsswb`).
    pub fn sqxtn_v8b(&mut self, rd: u32, rn: u32, high: bool) {
        self.v2(if high { 0x4E21_4800 } else { 0x0E21_4800 }, rd, rn);
    }

    /// `SQXTUN`/`SQXTUN2`: estreita 8H→8B/16B com saturação sem
    /// sinal (`packuswb`).
    pub fn sqxtun_v8b(&mut self, rd: u32, rn: u32, high: bool) {
        self.v2(if high { 0x6E21_2800 } else { 0x2E21_2800 }, rd, rn);
    }

    /// `XTN` (metade baixa) / `XTN2` (metade alta): estreita sem
    /// saturação (pega os bits baixos). `wide=false` → 4S→4H/8H;
    /// `true` → 2D→2S/4S.
    pub fn xtn_v(&mut self, rd: u32, rn: u32, wide: bool, high: bool) {
        let base = match (wide, high) {
            (false, false) => 0x0E61_2800,
            (false, true) => 0x4E61_2800,
            (true, false) => 0x0EA1_2800,
            (true, true) => 0x4EA1_2800,
        };
        self.v2(base, rd, rn);
    }

    /// `SCVTF Vd.4S, Vn.4S` / `Vd.2D, Vn.2D` (int→float vetorial).
    pub fn scvtf_v(&mut self, rd: u32, rn: u32, double: bool) {
        self.v2(if double { 0x4E61_D800 } else { 0x4E21_D800 }, rd, rn);
    }

    /// `FCVTZS Vd.4S, Vn.4S` / `Vd.2D, Vn.2D` (float→int vetorial,
    /// trunca e **satura** — o chamador corrige inválido p/ 0x80000000).
    pub fn fcvtzs_v(&mut self, rd: u32, rn: u32, double: bool) {
        self.v2(if double { 0x4EE1_B800 } else { 0x4EA1_B800 }, rd, rn);
    }

    /// `SXTL Vd.2D, Vn.2S` (estende 2×i32 → 2×i64 com sinal).
    pub fn sxtl_v2d(&mut self, rd: u32, rn: u32) {
        self.v2(0x0F20_A400, rd, rn);
    }

    /// `FCVTL Vd.2D, Vn.2S` (alarga 2×f32 → 2×f64).
    pub fn fcvtl_v2d(&mut self, rd: u32, rn: u32) {
        self.v2(0x0E61_7800, rd, rn);
    }

    /// `FCVTN Vd.2S, Vn.2D` (estreita 2×f64 → 2×f32, lanes baixas).
    pub fn fcvtn_v2s(&mut self, rd: u32, rn: u32) {
        self.v2(0x0E61_6800, rd, rn);
    }

    /// Arredondamento escalar (`FRINTN`/`FRINTM`/`FRINTP`/`FRINTZ`).
    /// `mode`: 0 = nearest-even, 1 = floor, 2 = ceil, 3 = trunc.
    /// `double=false` → S, `true` → D.
    pub fn frint_s(&mut self, rd: u32, rn: u32, mode: u32, double: bool) {
        let base = match (double, mode) {
            (false, 0) => 0x1E24_4000,
            (false, 1) => 0x1E25_4000,
            (false, 2) => 0x1E24_C000,
            (false, _) => 0x1E25_C000,
            (true, 0) => 0x1E64_4000,
            (true, 1) => 0x1E65_4000,
            (true, 2) => 0x1E64_C000,
            (true, _) => 0x1E65_C000,
        };
        self.v2(base, rd, rn);
    }

    /// Arredondamento vetorial (`FRINT* Vd.4S/2D, Vn.4S/2D`).
    /// `mode` como em `frint_s`.
    pub fn frint_v(&mut self, rd: u32, rn: u32, mode: u32, double: bool) {
        let base = match (double, mode) {
            (false, 0) => 0x4E21_8800,
            (false, 1) => 0x4E21_9800,
            (false, 2) => 0x4EA1_8800,
            (false, _) => 0x4EA1_9800,
            (true, 0) => 0x4E61_8800,
            (true, 1) => 0x4E61_9800,
            (true, 2) => 0x4EE1_8800,
            (true, _) => 0x4EE1_9800,
        };
        self.v2(base, rd, rn);
    }

    /// `FMOV Sd, Wn`.
    pub fn fmov_s_w(&mut self, rd: u32, rn: u32) {
        self.emit(0x1E27_0000 | (rn << 5) | rd);
    }

    /// `FMOV Wd, Sn`.
    pub fn fmov_w_s(&mut self, rd: u32, rn: u32) {
        self.emit(0x1E26_0000 | (rn << 5) | rd);
    }

    /// `FMOV Sd, Sn`.
    pub fn fmov_s_s(&mut self, rd: u32, rn: u32) {
        self.emit(0x1E20_4000 | (rn << 5) | rd);
    }

    /// `FMOV Dd, Dn`.
    pub fn fmov_d_d(&mut self, rd: u32, rn: u32) {
        self.emit(0x1E60_4000 | (rn << 5) | rd);
    }

    /// `SCVTF Sd, Wn`.
    pub fn scvtf_s_w(&mut self, rd: u32, rn: u32) {
        self.emit(0x1E22_0000 | (rn << 5) | rd);
    }

    /// `SCVTF Sd, Xn`.
    pub fn scvtf_s_x(&mut self, rd: u32, rn: u32) {
        self.emit(0x9E22_0000 | (rn << 5) | rd);
    }

    /// `FCVTZS Wd, Sn`.
    pub fn fcvtzs_w_s(&mut self, rd: u32, rn: u32) {
        self.emit(0x1E38_0000 | (rn << 5) | rd);
    }

    /// `FCVTZS Xd, Sn`.
    pub fn fcvtzs_x_s(&mut self, rd: u32, rn: u32) {
        self.emit(0x9E38_0000 | (rn << 5) | rd);
    }

    /// Codificação `imm5` do índice de elemento (`DUP`/`INS`/`UMOV`):
    /// `imm5 = (idx << (k+1)) | (1 << k)`, `k = log2(tamanho em bytes)`.
    /// `size_log`: 0 = B, 1 = H, 2 = S, 3 = D.
    fn elem_imm5(idx: u32, size_log: u32) -> u32 {
        (idx << (size_log + 1)) | (1 << size_log)
    }

    /// `DUP Vd.8H/4S/2D, Wn/Xn` (broadcast do GPR).
    /// `size_log`: 1 = H (de W), 2 = S (de W), 3 = D (de X).
    pub fn dup_v_gpr(&mut self, rd: u32, rn: u32, size_log: u32) {
        let imm5 = 1 << size_log;
        self.emit(0x4E00_0C00 | (imm5 << 16) | (rn << 5) | rd);
    }

    /// `DUP Vd.4S/2D, Vn.S/D[0]` (broadcast do lane 0).
    /// `size_log`: 2 = S, 3 = D.
    pub fn dup_v_lane0(&mut self, rd: u32, rn: u32, size_log: u32) {
        let imm5 = 1 << size_log;
        self.emit(0x4E00_0400 | (imm5 << 16) | (rn << 5) | rd);
    }

    /// `INS Vd.H/S/D[idx], Wn/Xn` (insere o GPR num lane).
    /// `size_log`: 1 = H, 2 = S, 3 = D.
    pub fn ins_v_gpr(&mut self, rd: u32, idx: u32, rn: u32, size_log: u32) {
        let imm5 = Self::elem_imm5(idx, size_log);
        self.emit(0x4E00_1C00 | (imm5 << 16) | (rn << 5) | rd);
    }

    /// `INS Vd.S/D[dst_idx], Vn.S/D[0]` (copia o lane 0 de `Vn`).
    /// `size_log`: 2 = S, 3 = D.
    pub fn ins_v_lane0(&mut self, rd: u32, dst_idx: u32, rn: u32, size_log: u32) {
        let imm5 = Self::elem_imm5(dst_idx, size_log);
        self.emit(0x6E00_0400 | (imm5 << 16) | (rn << 5) | rd);
    }

    /// `UMOV Wd, Vn.H/S[idx]` (extrai lane com zero-extend, 32 bits).
    /// `size_log`: 1 = H, 2 = S.
    pub fn umov_w(&mut self, rd: u32, rn: u32, idx: u32, size_log: u32) {
        let imm5 = Self::elem_imm5(idx, size_log);
        self.emit(0x0E00_3C00 | (imm5 << 16) | (rn << 5) | rd);
    }

    /// `UMOV Xd, Vn.D[idx]` (extrai lane de 64 bits).
    pub fn umov_x(&mut self, rd: u32, rn: u32, idx: u32) {
        let imm5 = Self::elem_imm5(idx, 3);
        self.emit(0x4E00_3C00 | (imm5 << 16) | (rn << 5) | rd);
    }

    /// `ZIP1` vetorial (intercala as metades baixas).
    /// `size`: 0 = 16B, 1 = 8H, 2 = 4S, 3 = 2D.
    pub fn zip1_v(&mut self, rd: u32, rn: u32, rm: u32, size: u32) {
        self.v3(0x4E00_3800 | (size << 22), rd, rn, rm);
    }

    /// `ZIP2` vetorial (intercala as metades altas).
    pub fn zip2_v(&mut self, rd: u32, rn: u32, rm: u32, size: u32) {
        self.v3(0x4E00_7800 | (size << 22), rd, rn, rm);
    }

    /// `UZP1 Vd.4S, Vn.4S, Vm.4S` (elementos pares de `Vn`/`Vm`).
    pub fn uzp1_v4s(&mut self, rd: u32, rn: u32, rm: u32) {
        self.v3(0x4E80_1800, rd, rn, rm);
    }

    /// `EXT Vd.16B, Vn.16B, Vm.16B, #imm` (extrai 16 bytes a partir de
    /// `imm` na concatenação `Vm:Vn`).
    pub fn ext_v(&mut self, rd: u32, rn: u32, rm: u32, imm: u32) {
        self.emit(0x6E00_0000 | (rm << 16) | (imm << 11) | (rn << 5) | rd);
    }

    /// `USHR` vetorial por imediato (`shift` 1..=bits).
    /// `size_log`: 0 = B (esize 8), 1 = H (16), 2 = S (32), 3 = D (64).
    pub fn ushr_v_imm(&mut self, rd: u32, rn: u32, shift: u32, size_log: u32) {
        let esize = 8u32 << size_log;
        debug_assert!((1..=esize).contains(&shift));
        let imm = 2 * esize - shift;
        self.emit(0x6F00_0400 | (imm << 16) | (rn << 5) | rd);
    }

    /// `SSHR` vetorial por imediato (mesma convenção do `ushr_v_imm`).
    pub fn sshr_v_imm(&mut self, rd: u32, rn: u32, shift: u32, size_log: u32) {
        let esize = 8u32 << size_log;
        debug_assert!((1..=esize).contains(&shift));
        let imm = 2 * esize - shift;
        self.emit(0x4F00_0400 | (imm << 16) | (rn << 5) | rd);
    }

    /// `SHL` vetorial por imediato (`shift` 0..bits-1).
    pub fn shl_v_imm(&mut self, rd: u32, rn: u32, shift: u32, size_log: u32) {
        let esize = 8u32 << size_log;
        debug_assert!(shift < esize);
        let imm = esize + shift;
        self.emit(0x4F00_5400 | (imm << 16) | (rn << 5) | rd);
    }

    /// `USHL` vetorial por registrador (contagem por lane, com sinal).
    /// `size`: 0 = 16B, 1 = 8H, 2 = 4S, 3 = 2D.
    pub fn ushl_v(&mut self, rd: u32, rn: u32, rm: u32, size: u32) {
        self.v3(0x6E20_4400 | (size << 22), rd, rn, rm);
    }

    /// `SSHL` vetorial por registrador. `size` como em `ushl_v`.
    pub fn sshl_v(&mut self, rd: u32, rn: u32, rm: u32, size: u32) {
        self.v3(0x4E20_4400 | (size << 22), rd, rn, rm);
    }

    /// `UABD` vetorial (diferença absoluta). `size` como em `ushl_v`.
    pub fn uabd_v(&mut self, rd: u32, rn: u32, rm: u32, size: u32) {
        self.v3(0x6E20_7400 | (size << 22), rd, rn, rm);
    }

    /// `UADDLP` vetorial (soma de pares adjacentes, alargando).
    /// `to`: 0 = 16B→8H, 1 = 8H→4S, 2 = 4S→2D.
    pub fn uaddlp_v(&mut self, rd: u32, rn: u32, to: u32) {
        self.v2(0x6E20_2800 | (to << 22), rd, rn);
    }

    /// `MOVI Vd.4S, #0x80, LSL #24` — 0x80000000 em cada lane.
    pub fn movi_v4s_min(&mut self, rd: u32) {
        self.emit(0x4F04_6400 | rd);
    }

    /// `UBFM Xd, Xn, #immr, #imms`.
    pub fn ubfm_x(&mut self, rd: u32, rn: u32, immr: u32, imms: u32) {
        self.emit(0xD340_0000 | ((immr & 0x3F) << 16) | ((imms & 0x3F) << 10) | (rn << 5) | rd);
    }

    /// `LSR Xd, Xn, #shift`.
    pub fn lsr_imm_x(&mut self, rd: u32, rn: u32, shift: u32) {
        self.ubfm_x(rd, rn, shift, 63);
    }

    /// `LSL Xd, Xn, #shift` (alias UBFM).
    pub fn lsl_imm_x(&mut self, rd: u32, rn: u32, shift: u32) {
        self.ubfm_x(rd, rn, 64 - shift, 63 - shift);
    }

    /// `SBFM Xd, Xn, #immr, #imms` (`sbfm_x(d, s, 0, 31)` = SXTL: sinal-
    /// estende 32 -> 64 bits).
    pub fn sbfm_x(&mut self, rd: u32, rn: u32, immr: u32, imms: u32) {
        self.emit(0x9340_0000 | ((immr & 0x3F) << 16) | ((imms & 0x3F) << 10) | (rn << 5) | rd);
    }

    /// `CMP Xn, #imm` (64 bits).
    pub fn cmp_imm_x(&mut self, rn: u32, imm: u32) {
        self.emit(0xF100_0000 | ((imm & 0xFFF) << 10) | (rn << 5) | WZR);
    }

    /// `MUL Xd, Xn, Xm` (64 bits baixos do produto).
    pub fn mul_x(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x9B00_7C00 | (rm << 16) | (rn << 5) | rd);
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
