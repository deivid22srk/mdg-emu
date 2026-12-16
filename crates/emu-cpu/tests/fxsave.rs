//! `FXSAVE`/`FXRSTOR` (0F AE /0,/1): layout da área de 512 bytes (Intel
//! SDM Tab. 10-1) e round-trip do estado x87/SSE.
//!
//! Layout: 0–1 FCW, 2–3 FSW (TOP nos bits 11–13), 4 FTW abreviado
//! (bit i = 1 se st(i) vazio), 6–7 FOP, 8–11 FIP, 16–19 FDP, 24–27
//! MXCSR, 28–31 MXCSR_MASK (0x0000FFFF), 32–159 ST0–ST7 (16 bytes
//! cada: f80 de 10 bytes + 6 reservados = 0), 160–287 XMM0–XMM7.

use emu_api::cpu::{CpuBackend, Registers};
use emu_api::memory::GuestMemory;

struct Ctx {
    arena: emu_mem::GuestArena,
    regs: Registers,
    it: emu_cpu::Interpreter,
}

fn setup() -> Ctx {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    Ctx {
        arena,
        regs: Registers {
            eip: 0x1000,
            ..Registers::default()
        },
        it: emu_cpu::Interpreter::new(),
    }
}

fn step(ctx: &mut Ctx, bytes: &[u8]) {
    ctx.arena.write(0x1000, bytes).unwrap();
    ctx.regs.eip = 0x1000;
    ctx.it.step(&mut ctx.regs, &mut ctx.arena).unwrap();
}

fn fxsave(ctx: &mut Ctx, addr: u32) {
    // fxsave [addr] (0F AE /0: ModRM 0x05 = mod 0, reg 0, rm 101 disp32)
    step(
        ctx,
        &[
            0x0F,
            0xAE,
            0x05,
            addr as u8,
            (addr >> 8) as u8,
            (addr >> 16) as u8,
            (addr >> 24) as u8,
        ],
    );
}

fn fxrstor(ctx: &mut Ctx, addr: u32) {
    // fxrstor [addr] (0F AE /1: ModRM 0x0D = mod 0, reg 1, rm 101 disp32)
    step(
        ctx,
        &[
            0x0F,
            0xAE,
            0x0D,
            addr as u8,
            (addr >> 8) as u8,
            (addr >> 16) as u8,
            (addr >> 24) as u8,
        ],
    );
}

/// Lê os 10 bytes do f80 de st(i) na área.
fn read_st(ctx: &Ctx, base: u32, i: u32) -> (u64, u16) {
    let off = base + 32 + 16 * i;
    let mant = (ctx.arena.read_u32(off).unwrap() as u64)
        | ((ctx.arena.read_u32(off + 4).unwrap() as u64) << 32);
    let exp = ctx.arena.read_u16(off + 8).unwrap();
    (mant, exp)
}

#[test]
fn fxsave_layout_basico() {
    let mut ctx = setup();
    // fld1 (D9 E8) -> st(0)=1.0; fld qword [0x2000]=2.0 (DD 05 disp32).
    ctx.arena.write_u32(0x2000, 0).unwrap();
    ctx.arena.write_u32(0x2004, 0x4000_0000).unwrap(); // 2.0f64
    step(&mut ctx, &[0xD9, 0xE8]);
    step(&mut ctx, &[0xDD, 0x05, 0x00, 0x20, 0x00, 0x00]);
    ctx.regs.xmm[0] = [0x3F80_0000, 0x4000_0000, 0x4040_0000, 0x4080_0000];
    // O default de Registers tem mxcsr = 0; o hardware após reset tem
    // 0x1F80 — ajusta aqui para o layout esperado.
    ctx.regs.mxcsr = 0x1F80;
    fxsave(&mut ctx, 0x2100);
    // FCW = 0x037F.
    assert_eq!(ctx.arena.read_u16(0x2100).unwrap(), 0x037F);
    // FSW: top = 6 (dois pushes a partir de 0), sem condições.
    assert_eq!(ctx.arena.read_u16(0x2102).unwrap(), 0x3000);
    // FTW: st(0) e st(1) ocupados -> bits 0,1 = 0; resto = 1 (0xFC).
    assert_eq!(ctx.arena.read_u8(0x2104).unwrap(), 0xFC);
    // MXCSR = 0x1F80 (default), MXCSR_MASK = 0x0000FFFF.
    assert_eq!(ctx.arena.read_u32(0x2118).unwrap(), 0x1F80);
    assert_eq!(ctx.arena.read_u32(0x211C).unwrap(), 0x0000_FFFF);
    // ST0 = 2.0: exp 0x4000, mant 0x8000000000000000.
    assert_eq!(read_st(&ctx, 0x2100, 0), (0x8000_0000_0000_0000, 0x4000));
    // ST1 = 1.0: exp 0x3FFF, mant 0x8000000000000000.
    assert_eq!(read_st(&ctx, 0x2100, 1), (0x8000_0000_0000_0000, 0x3FFF));
    // Bytes reservados do ST0 = 0.
    assert_eq!(ctx.arena.read_u32(0x2100 + 32 + 10).unwrap(), 0);
    assert_eq!(ctx.arena.read_u16(0x2100 + 32 + 14).unwrap(), 0);
    // XMM0 (offset 160): 1.0, 2.0, 3.0, 4.0 em f32.
    assert_eq!(ctx.arena.read_u32(0x2100 + 160).unwrap(), 0x3F80_0000);
    assert_eq!(ctx.arena.read_u32(0x2100 + 164).unwrap(), 0x4000_0000);
    assert_eq!(ctx.arena.read_u32(0x2100 + 168).unwrap(), 0x4040_0000);
    assert_eq!(ctx.arena.read_u32(0x2100 + 172).unwrap(), 0x4080_0000);
}

#[test]
fn fxsave_f80_valores_especiais() {
    let mut ctx = setup();
    // fld qword [0x2000] com vários valores; fxsave; checa os 10 bytes.
    let cases: &[(u64, u64, u16)] = &[
        // 1.5: exp 0x3FFF, mant 0xC000000000000000.
        (0x3FF8_0000_0000_0000, 0xC000_0000_0000_0000, 0x3FFF),
        // -2.0: exp 0xC000 (sinal + 0x4000), mant 0x8000...
        (0xC000_0000_0000_0000, 0x8000_0000_0000_0000, 0xC000),
        // +inf: exp 0x7FFF, mant 0x8000...
        (0x7FF0_0000_0000_0000, 0x8000_0000_0000_0000, 0x7FFF),
        // NaN quieto: exp 0x7FFF, mant 0xC000... (bit quieto preservado).
        (0x7FF8_0000_0000_0000, 0xC000_0000_0000_0000, 0x7FFF),
        // 5e-324 (menor subnormal f64): mant 0x8000..., E = 15309 = 0x3BCD.
        (0x0000_0000_0000_0001, 0x8000_0000_0000_0000, 0x3BCD),
    ];
    for (bits, mant, exp) in cases {
        ctx.arena.write_u32(0x2000, *bits as u32).unwrap();
        ctx.arena.write_u32(0x2004, (*bits >> 32) as u32).unwrap();
        step(&mut ctx, &[0xDB, 0xE3]); // finit: limpa a pilha
        step(&mut ctx, &[0xDD, 0x05, 0x00, 0x20, 0x00, 0x00]); // fld [0x2000]
        fxsave(&mut ctx, 0x2100);
        assert_eq!(read_st(&ctx, 0x2100, 0), (*mant, *exp), "bits={bits:#x}");
    }
}

#[test]
fn fxsave_fxrstor_subnormal_round_trip() {
    let mut ctx = setup();
    // 5e-324 (menor subnormal f64): fld -> fxsave -> fxrstor -> fstp
    // volta bit a bit. Antes do fix do expoente, o FXSAVE gravava
    // E = 0x3B8E (valor 2^-1137), que voltava como 0.0.
    ctx.arena.write_u32(0x2000, 0x0000_0001).unwrap();
    ctx.arena.write_u32(0x2004, 0x0000_0000).unwrap();
    step(&mut ctx, &[0xDD, 0x05, 0x00, 0x20, 0x00, 0x00]); // fld [0x2000]
    fxsave(&mut ctx, 0x2100);
    assert_eq!(read_st(&ctx, 0x2100, 0), (0x8000_0000_0000_0000, 0x3BCD));
    step(&mut ctx, &[0xDB, 0xE3]); // finit: limpa a pilha
    fxrstor(&mut ctx, 0x2100);
    step(&mut ctx, &[0xDD, 0x1D, 0x00, 0x22, 0x00, 0x00]); // fstp [0x2200]
    assert_eq!(ctx.arena.read_u32(0x2200).unwrap(), 0x0000_0001);
    assert_eq!(ctx.arena.read_u32(0x2204).unwrap(), 0x0000_0000);
}

#[test]
fn fxsave_fxrstor_round_trip() {
    let mut ctx = setup();
    ctx.arena.write_u32(0x2000, 0).unwrap();
    ctx.arena.write_u32(0x2004, 0x4000_0000).unwrap(); // 2.0f64
    step(&mut ctx, &[0xD9, 0xE8]); // fld1
    step(&mut ctx, &[0xDD, 0x05, 0x00, 0x20, 0x00, 0x00]); // fld 2.0
    ctx.regs.xmm[3] = [0x1111_1111, 0x2222_2222, 0x3333_3333, 0x4444_4444];
    fxsave(&mut ctx, 0x2100);
    // Zera o estado visível e restaura da área.
    ctx.regs.xmm = [[0; 4]; 8];
    step(&mut ctx, &[0xDB, 0xE3]); // finit
    fxrstor(&mut ctx, 0x2100);
    // Salva de novo em outra área e compara os 288 bytes escritos.
    fxsave(&mut ctx, 0x2300);
    let mut a = [0u8; 288];
    let mut b = [0u8; 288];
    ctx.arena.read(0x2100, &mut a).unwrap();
    ctx.arena.read(0x2300, &mut b).unwrap();
    assert_eq!(a, b);
    assert_eq!(
        ctx.regs.xmm[3],
        [0x1111_1111, 0x2222_2222, 0x3333_3333, 0x4444_4444]
    );
}

#[test]
fn fxrstor_modifica_estado() {
    let mut ctx = setup();
    // Escreve uma área à mão: ST0 = 3.0 (exp 0x4000, mant 0xC000...),
    // FSW com top=3, FTW com só st(0) ocupado, XMM0 = 5.0f32.
    ctx.arena.write_u16(0x2100, 0x037F).unwrap(); // FCW
    ctx.arena.write_u16(0x2102, 0x1800).unwrap(); // FSW: top=3
    ctx.arena.write_u8(0x2104, 0xFE).unwrap(); // FTW: só st(0) ocupado
    ctx.arena.write_u32(0x2100 + 32, 0).unwrap();
    ctx.arena.write_u32(0x2100 + 36, 0xC000_0000).unwrap();
    ctx.arena.write_u16(0x2100 + 40, 0x4000).unwrap();
    ctx.arena.write_u32(0x2100 + 160, 0x40A0_0000).unwrap(); // 5.0f32
    fxrstor(&mut ctx, 0x2100);
    fxsave(&mut ctx, 0x2300);
    // ST0 continua 3.0; top continua 3 (FSW = 0x1800); FTW = 0xFE.
    assert_eq!(read_st(&ctx, 0x2300, 0), (0xC000_0000_0000_0000, 0x4000));
    assert_eq!(ctx.arena.read_u16(0x2302).unwrap(), 0x1800);
    assert_eq!(ctx.arena.read_u8(0x2304).unwrap(), 0xFE);
    assert_eq!(ctx.arena.read_u32(0x2300 + 160).unwrap(), 0x40A0_0000);
}

#[test]
fn fxsave_fxrstor_endereco_nao_mapeado_falha() {
    let mut ctx = setup();
    // fxsave [0x7F000000]: endereço fora da arena.
    ctx.arena
        .write(0x1000, &[0x0F, 0xAE, 0x05, 0x00, 0x00, 0x00, 0x7F])
        .unwrap();
    ctx.regs.eip = 0x1000;
    assert!(ctx.it.step(&mut ctx.regs, &mut ctx.arena).is_err());
    // fxrstor [0x7F000000] idem.
    ctx.arena
        .write(0x1000, &[0x0F, 0xAE, 0x0D, 0x00, 0x00, 0x00, 0x7F])
        .unwrap();
    ctx.regs.eip = 0x1000;
    assert!(ctx.it.step(&mut ctx.regs, &mut ctx.arena).is_err());
}

#[test]
fn fxsave_tamanho_e_formas_invalidas() {
    // fxsave [disp32] = 7 bytes.
    assert_eq!(
        emu_cpu::decode::insn_len(&[0x0F, 0xAE, 0x05, 0x00, 0x20, 0x00, 0x00]).unwrap(),
        7
    );
    // fxsave com registrador (mod=3) é #UD.
    assert!(emu_cpu::decode::insn_len(&[0x0F, 0xAE, 0xC0]).is_err());
    // fxrstor com registrador (mod=3) é #UD.
    assert!(emu_cpu::decode::insn_len(&[0x0F, 0xAE, 0xC8]).is_err());
}
