//! 3DNow! (0F 0F /r ib) + FEMMS (0F 0E).
//!
//! Regras (AMD 21928 / AMD64 Vol. 5 §1): registradores mm com 2× f32.
//! PFRCP/PFRSQRT usam só a lane baixa e replicam o resultado; PF2ID/
//! PF2IW truncam para zero e saturam; PFMIN/PFMAX dão +0.0 com zero
//! contra zero ou contra número do sinal "perdedor" (Tabs. 1-9/1-10);
//! zero exato em PFADD/PFSUB/PFSUBR/PFACC/PFNACC/PFPNACC leva o sinal
//! da fonte 1 (ou do operando baixo, nas lanes do PFACC); PFRCPIT1 =
//! 2 - d*s, PFRSQIT1 = (3 - d*s)/2, PFRCPIT2 = d*s;
//! a aritmética descarrega subnormais para zero e satura estouros em
//! ±FLT_MAX (nunca ±inf).

use emu_api::cpu::{CpuBackend, Registers};
use emu_api::memory::GuestMemory;

fn f(x: f32) -> u32 {
    x.to_bits()
}

fn pack(lo: f32, hi: f32) -> u64 {
    (f(lo) as u64) | ((f(hi) as u64) << 32)
}

fn unpack(v: u64) -> (f32, f32) {
    (f32::from_bits(v as u32), f32::from_bits((v >> 32) as u32))
}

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

/// Executa `0F 0F /r ib` com mod=3 (mm_dst, mm_src).
fn run3dnow(ctx: &mut Ctx, suffix: u8, dst: u8, src: u8, a: u64, b: u64) -> u64 {
    ctx.regs.mm[dst as usize] = a;
    ctx.regs.mm[src as usize] = b;
    let modrm = 0xC0 | (dst << 3) | src;
    step(ctx, &[0x0F, 0x0F, modrm, suffix]);
    ctx.regs.mm[dst as usize]
}

#[test]
fn pfadd_pfsub_pfsubr_pfmul() {
    let mut ctx = setup();
    assert_eq!(
        run3dnow(&mut ctx, 0x9E, 0, 1, pack(1.5, -2.0), pack(2.5, 3.0)),
        pack(4.0, 1.0)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0x9A, 0, 1, pack(5.0, 1.0), pack(2.0, 3.0)),
        pack(3.0, -2.0)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0xAA, 0, 1, pack(5.0, 1.0), pack(2.0, 3.0)),
        pack(-3.0, 2.0)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0xB4, 0, 1, pack(2.0, 3.0), pack(4.0, 5.0)),
        pack(8.0, 15.0)
    );
    // Zero exato leva o sinal da fonte 1 (AMD 26569 Tab. 1-5 nota 2):
    // PFADD(-1, +1) -> -0; PFSUB(a, a) -> sinal de a.
    assert_eq!(
        run3dnow(&mut ctx, 0x9E, 0, 1, pack(-1.0, 1.0), pack(1.0, -1.0)),
        pack(-0.0, 0.0)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0x9A, 0, 1, pack(5.0, -5.0), pack(5.0, -5.0)),
        pack(0.0, -0.0)
    );
    // PFSUBR(a, a) -> sinal da fonte 1 (o destino).
    assert_eq!(
        run3dnow(&mut ctx, 0xAA, 0, 1, pack(-3.0, 3.0), pack(-3.0, 3.0)),
        pack(-0.0, 0.0)
    );
}

#[test]
fn pfacc_pfnacc_pfpnacc() {
    let mut ctx = setup();
    assert_eq!(
        run3dnow(&mut ctx, 0xAE, 0, 1, pack(1.0, 2.0), pack(10.0, 20.0)),
        pack(3.0, 30.0)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0x8A, 0, 1, pack(1.0, 2.0), pack(10.0, 20.0)),
        pack(-1.0, -10.0)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0x8E, 0, 1, pack(1.0, 2.0), pack(10.0, 20.0)),
        pack(3.0, -10.0)
    );
    // Zero exato na lane leva o sinal do operando baixo (Tab. 1-4):
    // PFACC: a0+a1 = 0 -> sinal de a0; b0+b1 = 0 -> sinal de b0.
    assert_eq!(
        run3dnow(&mut ctx, 0xAE, 0, 1, pack(-1.0, 1.0), pack(2.0, -2.0)),
        pack(-0.0, 0.0)
    );
    // PFNACC: a0-a1 = 0 -> sinal de a0; b0-b1 = 0 -> sinal de b0.
    assert_eq!(
        run3dnow(&mut ctx, 0x8A, 0, 1, pack(-1.0, -1.0), pack(-2.0, -2.0)),
        pack(-0.0, -0.0)
    );
    // PFPNACC: a0+a1 = 0 -> sinal de a0; b0-b1 = 0 -> sinal de b0.
    assert_eq!(
        run3dnow(&mut ctx, 0x8E, 0, 1, pack(-1.0, 1.0), pack(2.0, 2.0)),
        pack(-0.0, 0.0)
    );
}

#[test]
fn pfmin_pfmax() {
    let mut ctx = setup();
    assert_eq!(
        run3dnow(&mut ctx, 0x94, 0, 1, pack(1.0, -2.0), pack(2.0, -3.0)),
        pack(1.0, -3.0)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0xA4, 0, 1, pack(1.0, -2.0), pack(2.0, -3.0)),
        pack(2.0, -2.0)
    );
    // Dois zeros (qualquer combinação de sinal) dão +0.0.
    assert_eq!(
        run3dnow(&mut ctx, 0x94, 0, 1, pack(0.0, -0.0), pack(-0.0, 0.0)),
        pack(0.0, 0.0)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0xA4, 0, 1, pack(0.0, -0.0), pack(-0.0, 0.0)),
        pack(0.0, 0.0)
    );
    // Zero contra diferente de zero do sinal "perdedor" dá +0.0
    // (AMD 26569 Tabs. 1-9/1-10): PFMAX(-0, -5) -> +0; PFMIN(-0, +5) -> +0.
    assert_eq!(
        run3dnow(&mut ctx, 0xA4, 0, 1, pack(-0.0, -5.0), pack(-5.0, -0.0)),
        pack(0.0, 0.0)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0x94, 0, 1, pack(-0.0, 5.0), pack(5.0, -0.0)),
        pack(0.0, 0.0)
    );
    // Zero contra o sinal "vencedor" devolve o número (não +0.0).
    assert_eq!(
        run3dnow(&mut ctx, 0xA4, 0, 1, pack(0.0, -0.0), pack(5.0, 5.0)),
        pack(5.0, 5.0)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0x94, 0, 1, pack(0.0, -0.0), pack(-5.0, -5.0)),
        pack(-5.0, -5.0)
    );
    // NaN: indefinido no manual; aqui mantém o destino.
    assert_eq!(
        run3dnow(&mut ctx, 0x94, 0, 1, pack(1.0, 2.0), pack(f32::NAN, 3.0)),
        pack(1.0, 2.0)
    );
}

#[test]
fn pfcmp() {
    let mut ctx = setup();
    let mask = f32::from_bits(0xFFFF_FFFF);
    assert_eq!(
        run3dnow(&mut ctx, 0x90, 0, 1, pack(2.0, 1.0), pack(2.0, 3.0)),
        pack(mask, 0.0)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0xA0, 0, 1, pack(2.0, 1.0), pack(2.0, 3.0)),
        pack(0.0, 0.0)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0xB0, 0, 1, pack(2.0, 1.0), pack(2.0, 1.0)),
        pack(mask, mask)
    );
    // -0 == +0.
    assert_eq!(
        run3dnow(&mut ctx, 0xB0, 0, 1, pack(-0.0, 0.0), pack(0.0, -0.0)),
        pack(mask, mask)
    );
    // NaN -> falso (0).
    assert_eq!(
        run3dnow(&mut ctx, 0x90, 0, 1, pack(f32::NAN, 1.0), pack(1.0, 1.0)),
        pack(0.0, mask)
    );
}

#[test]
fn pfrcp_pfrsqrt_lane_baixa_replicada() {
    let mut ctx = setup();
    // PFRCP usa SÓ a lane baixa da fonte (4.0), replica nas duas.
    assert_eq!(
        run3dnow(&mut ctx, 0x96, 0, 1, pack(0.0, 0.0), pack(4.0, 999.0)),
        pack(0.25, 0.25)
    );
    // 0 -> ±FLT_MAX (não inf), com o sinal da fonte.
    assert_eq!(
        run3dnow(&mut ctx, 0x96, 0, 1, pack(0.0, 0.0), pack(0.0, 8.0)),
        pack(f32::MAX, f32::MAX)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0x96, 0, 1, pack(0.0, 0.0), pack(-2.0, 8.0)),
        pack(-0.5, -0.5)
    );
    // PFRSQRT(4.0) = 0.5; PFRSQRT(-4.0) = -0.5 (sinal da fonte).
    assert_eq!(
        run3dnow(&mut ctx, 0x97, 0, 1, pack(0.0, 0.0), pack(4.0, 999.0)),
        pack(0.5, 0.5)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0x97, 0, 1, pack(0.0, 0.0), pack(-4.0, 1.0)),
        pack(-0.5, -0.5)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0x97, 0, 1, pack(0.0, 0.0), pack(0.0, 1.0)),
        pack(f32::MAX, f32::MAX)
    );
}

#[test]
fn iteracoes_newton() {
    let mut ctx = setup();
    // PFRCPIT1: 2 - 0.24*4 = 1.04.
    let r = run3dnow(&mut ctx, 0xA6, 0, 1, pack(0.24, 0.0), pack(4.0, 0.0));
    assert_eq!(r, pack(2.0f32 - 0.24f32 * 4.0f32, 2.0f32));
    // PFRCPIT2: 1.04*0.24 = 0.2496.
    let r = run3dnow(&mut ctx, 0xB6, 0, 1, pack(1.04, 0.0), pack(0.24, 0.0));
    assert_eq!(r, pack(1.04f32 * 0.24f32, 0.0));
    // PFRSQIT1: (3 - 0.25*4)/2 = 1.0 (lane baixa); (3 - 0*0)/2 = 1.5.
    let r = run3dnow(&mut ctx, 0xA7, 0, 1, pack(0.25, 0.0), pack(4.0, 0.0));
    assert_eq!(r, pack(1.0, 1.5));
}

#[test]
fn sequencia_reciproco_completa() {
    let mut ctx = setup();
    // 1/4: PFRCP(4.0) = 0.25; PFRCPIT1 -> 2 - 0.25*4 = 1.0;
    // PFRCPIT2 -> 1.0*0.25 = 0.25.
    let x0 = run3dnow(&mut ctx, 0x96, 0, 1, pack(0.0, 0.0), pack(4.0, 0.0));
    assert_eq!(unpack(x0), (0.25, 0.25));
    let x1 = run3dnow(&mut ctx, 0xA6, 0, 1, x0, pack(4.0, 0.0));
    assert_eq!(unpack(x1).0, 1.0);
    let x2 = run3dnow(&mut ctx, 0xB6, 0, 1, x1, x0);
    assert_eq!(unpack(x2).0, 0.25);
    // 1/sqrt(4): PFRSQRT(4.0) = 0.5; PFMUL(0.5,0.5) = 0.25;
    // PFRSQIT1 -> (3 - 0.25*4)/2 = 1.0; PFRCPIT2 -> 1.0*0.5 = 0.5.
    let y0 = run3dnow(&mut ctx, 0x97, 2, 3, pack(0.0, 0.0), pack(4.0, 0.0));
    assert_eq!(unpack(y0).0, 0.5);
    let y1 = run3dnow(&mut ctx, 0xB4, 2, 2, y0, y0);
    assert_eq!(unpack(y1).0, 0.25);
    let y2 = run3dnow(&mut ctx, 0xA7, 2, 3, y1, pack(4.0, 0.0));
    assert_eq!(unpack(y2).0, 1.0);
    let y3 = run3dnow(&mut ctx, 0xB6, 2, 3, y2, y0);
    assert_eq!(unpack(y3).0, 0.5);
}

#[test]
fn conversoes_inteiro_float() {
    let mut ctx = setup();
    // PI2FD: 2× i32 -> 2× f32.
    assert_eq!(
        run3dnow(
            &mut ctx,
            0x0D,
            0,
            1,
            0,
            (5u32 as u64) | ((-3i32 as u32 as u64) << 32)
        ),
        pack(5.0, -3.0)
    );
    // PI2FW: words 0 e 2 (low word de cada dword) -> f32.
    // dword0 = 0x00050003 (word0=3), dword1 = 0xFFFE0007 (word2=7).
    let b = (0x0005_0003u32 as u64) | ((0xFFFE_0007u32 as u64) << 32);
    assert_eq!(run3dnow(&mut ctx, 0x0C, 0, 1, 0, b), pack(3.0, 7.0));
    // PF2ID: truncamento para zero + saturação.
    assert_eq!(
        run3dnow(&mut ctx, 0x1D, 0, 1, 0, pack(1.9, -1.9)),
        (1u64) | ((-1i32 as u32 as u64) << 32)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0x1D, 0, 1, 0, pack(3e9, -3e9)),
        (0x7FFF_FFFFu64) | ((0x8000_0000u64) << 32)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0x1D, 0, 1, 0, pack(f32::NAN, 0.5)),
        (0x8000_0000u64)
    );
    // PF2IW: truncamento + saturação em 16 bits (sign-extend).
    assert_eq!(
        run3dnow(&mut ctx, 0x1C, 0, 1, 0, pack(100.9, -100.9)),
        (100u64) | (((-100i32 as u32) as u64) << 32)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0x1C, 0, 1, 0, pack(40000.0, -40000.0)),
        (0x7FFFu64) | ((0xFFFF_8000u64) << 32)
    );
    assert_eq!(
        run3dnow(&mut ctx, 0x1C, 0, 1, 0, pack(f32::NAN, 1.0)),
        (0xFFFF_8000u64) | ((1u64) << 32)
    );
}

#[test]
fn pmulhrw_pswapd_pavgusb() {
    let mut ctx = setup();
    // PMULHRW: ((a*b + 0x8000) >> 16) por word, com sinal.
    let a: u64 = 0x7FFF_C000_4000_4000;
    let b: u64 = 0x0002_4000_8000_4000;
    let r = run3dnow(&mut ctx, 0xB7, 0, 1, a, b);
    // words: (0x4000*0x4000+0x8000)>>16 = 0x1000;
    // (0x4000*-0x8000+0x8000)>>16 = -0x2000 -> 0xE000;
    // (-0x4000*0x4000+0x8000)>>16 = -0x1000 -> 0xF000;
    // (0x7FFF*2+0x8000)>>16 = 1.
    assert_eq!(r, 0x0001_F000_E000_1000);
    // PSWAPD: troca os dois dwords.
    assert_eq!(
        run3dnow(&mut ctx, 0xBB, 0, 1, 0x5566_7788_1122_3344, 0),
        0x1122_3344_5566_7788
    );
    // PAVGUSB: (a+b+1)>>1 por byte, sem sinal.
    // bytes altos: 0x64/0x65 -> 101 (0x65); 0xFF/0xFF -> 255;
    // 0x0A/0x0B -> 11; bytes baixos (0+0+1)>>1 = 0.
    let a: u64 = 0x0AFF_6400_0000_0000;
    let b: u64 = 0x0BFF_6500_0000_0000;
    let r = run3dnow(&mut ctx, 0xBF, 0, 1, a, b);
    assert_eq!(r, 0x0BFF_6500_0000_0000);
}

#[test]
fn dnow_ftz_e_saturacao() {
    let mut ctx = setup();
    // Overflow: 1e38 * 10 = 1e39 -> satura em FLT_MAX (não inf).
    assert_eq!(
        run3dnow(&mut ctx, 0xB4, 0, 1, pack(1e38, 1.0), pack(10.0, 1.0)),
        pack(f32::MAX, 1.0)
    );
    // Subnormal: 1e-40 é subnormal em f32 -> tratado como zero.
    assert_eq!(
        run3dnow(&mut ctx, 0x9E, 0, 1, pack(1e-40, 1.0), pack(0.0, 1.0)),
        pack(0.0, 2.0)
    );
    // Resultado subnormal -> zero: 1e-38 * 1e-10 = 1e-48.
    assert_eq!(
        run3dnow(&mut ctx, 0xB4, 0, 1, pack(1e-38, 1.0), pack(1e-10, 1.0)),
        pack(0.0, 1.0)
    );
    // NaN passa intacto pela aritmética.
    let r = run3dnow(&mut ctx, 0x9E, 0, 1, pack(f32::NAN, 1.0), pack(1.0, 1.0));
    assert!(unpack(r).0.is_nan());
    assert_eq!(unpack(r).1, 2.0);
}

#[test]
fn dnow_operando_memoria() {
    let mut ctx = setup();
    ctx.arena.write_u32(0x2000, f(2.0)).unwrap();
    ctx.arena.write_u32(0x2004, f(3.0)).unwrap();
    ctx.regs.mm[0] = pack(1.0, 1.0);
    // pfadd mm0, [0x2000] (0F 0F 05 00 20 00 00 9E)
    step(&mut ctx, &[0x0F, 0x0F, 0x05, 0x00, 0x20, 0x00, 0x00, 0x9E]);
    assert_eq!(ctx.regs.mm[0], pack(3.0, 4.0));
}

#[test]
fn dnow_sufixo_invalido_e_tamanho() {
    // Sufixo 0x00 não existe -> Unknown.
    assert!(emu_cpu::decode::insn_len(&[0x0F, 0x0F, 0xC1, 0x00]).is_err());
    // pfadd mm0, mm1 = 4 bytes.
    assert_eq!(
        emu_cpu::decode::insn_len(&[0x0F, 0x0F, 0xC1, 0x9E]).unwrap(),
        4
    );
    // pfadd mm0, [disp32] = 8 bytes.
    assert_eq!(
        emu_cpu::decode::insn_len(&[0x0F, 0x0F, 0x05, 0x00, 0x20, 0x00, 0x00, 0x9E]).unwrap(),
        8
    );
    // FEMMS = 2 bytes.
    assert_eq!(emu_cpu::decode::insn_len(&[0x0F, 0x0E]).unwrap(), 2);
}

#[test]
fn femms_libera_x87() {
    let mut ctx = setup();
    // fld1 (D9 E8) -> st(0)=1.0; femms (0F 0E) libera tudo;
    // fxsave [0x2000] (0F AE 00 00 20 00 00) -> FTW (offset 4) = 0xFF.
    step(&mut ctx, &[0xD9, 0xE8]);
    step(&mut ctx, &[0x0F, 0x0E]);
    step(&mut ctx, &[0x0F, 0xAE, 0x05, 0x00, 0x20, 0x00, 0x00]);
    assert_eq!(ctx.arena.read_u8(0x2004).unwrap(), 0xFF);
}
