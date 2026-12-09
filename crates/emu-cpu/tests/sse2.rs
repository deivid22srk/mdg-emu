//! SSE2 double (item 3, P1): MOVLPD/MOVHPD, UNPCKLPD/HPD, ANDPD/
//! ORPD/ANDNPD, COMISD/UCOMISD, CMPPD/CMPSD, CVT*PD/PS/SD, PSHUFD,
//! PUNPCKLQDQ/HQDQ — mais SQRT/MIN/MAX duplos, LDDQU, MOVQ2DQ/
//! MOVDQ2Q, MOVD (correção) e fences.
//!
//! Depende da infraestrutura de prefixo/double do item 1.

use emu_api::cpu::{CpuBackend, Registers, StepResult};
use emu_api::memory::GuestMemory;

fn f32b(v: f32) -> u32 {
    v.to_bits()
}

fn f64w(v: f64) -> [u32; 2] {
    let b = v.to_bits();
    [b as u32, (b >> 32) as u32]
}

fn run_seq(
    code: &[u8],
    data: &[(u32, &[u8])],
    mut regs: Registers,
    steps: usize,
) -> (Registers, emu_mem::GuestArena) {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x5000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena.write(0x1000, code).unwrap();
    for (addr, bytes) in data {
        arena.write(*addr, bytes).unwrap();
    }
    regs.eip = 0x1000;
    let mut it = emu_cpu::Interpreter::new();
    for _ in 0..steps {
        let r = it.step(&mut regs, &mut arena).unwrap();
        assert_eq!(r, StepResult::Continue);
    }
    (regs, arena)
}

fn regs_with(xmm: [[u32; 4]; 8], mm: [u64; 8], eax: u32) -> Registers {
    Registers {
        xmm,
        mm,
        eax,
        ..Registers::default()
    }
}

fn xmm01(a: [u32; 4], b: [u32; 4]) -> [[u32; 4]; 8] {
    let mut x = [[0u32; 4]; 8];
    x[0] = a;
    x[1] = b;
    x
}

fn d2(a: f64, b: f64) -> [u32; 4] {
    let la = f64w(a);
    let lb = f64w(b);
    [la[0], la[1], lb[0], lb[1]]
}

#[test]
fn movlpd_movhpd() {
    // movlpd xmm0, [eax] (66 0F 12 00): double baixo = m64, alto intacto.
    let code = [0x66, 0x0F, 0x12, 0x00];
    let (regs, _) = run_seq(
        &code,
        &[(0x2000, &2.5f64.to_le_bytes())],
        regs_with(xmm01(d2(1.0, 100.0), [0; 4]), [0; 8], 0x2000),
        1,
    );
    assert_eq!(regs.xmm[0], d2(2.5, 100.0));
    // movlpd [eax], xmm0 (66 0F 13 00): grava só o double baixo.
    let code = [0x66, 0x0F, 0x13, 0x00];
    let (_, arena) = run_seq(
        &code,
        &[(0x2008, &[0xAA; 8])],
        regs_with(xmm01(d2(2.5, 100.0), [0; 4]), [0; 8], 0x2000),
        1,
    );
    assert_eq!(arena.read_u32(0x2000).unwrap(), f64w(2.5)[0]);
    assert_eq!(arena.read_u32(0x2004).unwrap(), f64w(2.5)[1]);
    assert_eq!(arena.read_u32(0x2008).unwrap(), 0xAAAA_AAAA);
    // movhpd xmm0, [eax] (66 0F 16 00): double alto = m64.
    let code = [0x66, 0x0F, 0x16, 0x00];
    let (regs, _) = run_seq(
        &code,
        &[(0x2000, &3.5f64.to_le_bytes())],
        regs_with(xmm01(d2(1.0, 100.0), [0; 4]), [0; 8], 0x2000),
        1,
    );
    assert_eq!(regs.xmm[0], d2(1.0, 3.5));
    // movhpd [eax], xmm0 (66 0F 17 00): grava o double alto.
    let code = [0x66, 0x0F, 0x17, 0x00];
    let (_, arena) = run_seq(
        &code,
        &[],
        regs_with(xmm01(d2(1.0, 3.5), [0; 4]), [0; 8], 0x2000),
        1,
    );
    assert_eq!(arena.read_u32(0x2000).unwrap(), f64w(3.5)[0]);
    assert_eq!(arena.read_u32(0x2004).unwrap(), f64w(3.5)[1]);
}

#[test]
fn unpcklpd_e_unpckhpd() {
    // unpcklpd xmm0, xmm1 (66 0F 14 C1): [a0, b0].
    let code = [0x66, 0x0F, 0x14, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01(d2(1.0, 2.0), d2(3.0, 4.0)), [0; 8], 0),
        1,
    );
    assert_eq!(regs.xmm[0], d2(1.0, 3.0));
    // unpckhpd xmm0, xmm1 (66 0F 15 C1): [a1, b1].
    let code = [0x66, 0x0F, 0x15, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01(d2(1.0, 2.0), d2(3.0, 4.0)), [0; 8], 0),
        1,
    );
    assert_eq!(regs.xmm[0], d2(2.0, 4.0));
}

#[test]
fn andpd_orpd_andnpd() {
    let a = [0xFF00FF00u32, 0x0F0F0F0F, 0xAAAAAAAA, 0x12345678];
    let b = [0x0F0F0F0Fu32, 0xFF00FF00, 0x55555555, 0x87654321];
    // andpd (66 0F 54 C1), orpd (66 0F 55 C1), andnpd (66 0F 56 C1).
    let code = [
        0x66, 0x0F, 0x54, 0xC1, // andpd
        0x66, 0x0F, 0x55, 0xC1, // orpd -> b
        0x66, 0x0F, 0x56, 0xC1, // andnpd -> 0
    ];
    let (regs, _) = run_seq(&code, &[], regs_with(xmm01(a, b), [0; 8], 0), 3);
    assert_eq!(regs.xmm[0], [0; 4]);
    let code = [0x66, 0x0F, 0x56, 0xC1];
    let (regs, _) = run_seq(&code, &[], regs_with(xmm01(a, b), [0; 8], 0), 1);
    let mut want = [0u32; 4];
    for i in 0..4 {
        want[i] = !a[i] & b[i];
    }
    assert_eq!(regs.xmm[0], want);
}

#[test]
fn comisd_e_ucomisd_flags() {
    // comisd xmm0, xmm1 (66 0F 2E C1); ucomisd (66 0F 2F C1).
    for (op, a, b, want) in [
        (0x2Eu8, 2.0f64, 1.0f64, 0u32),
        (0x2E, 1.0, 2.0, 1),
        (0x2E, 2.0, 2.0, 64),
        (0x2E, f64::NAN, 2.0, 69),
        (0x2F, 1.0, 2.0, 1),
        (0x2F, f64::NAN, 2.0, 69),
    ] {
        let code = [0x66, 0x0F, op, 0xC1];
        let (regs, _) = run_seq(
            &code,
            &[],
            regs_with(xmm01(d2(a, 0.0), d2(b, 0.0)), [0; 8], 0),
            1,
        );
        assert_eq!(regs.eflags & 0x8D7, want, "op=0x{op:02X} a={a} b={b}");
    }
}

#[test]
fn movmskpd() {
    // movmskpd eax, xmm0 (66 0F 50 C0): bit i = sinal do double i.
    let code = [0x66, 0x0F, 0x50, 0xC0];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01(d2(-1.0, 2.0), [0; 4]), [0; 8], 0),
        1,
    );
    assert_eq!(regs.eax, 0b01);
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01(d2(1.0, -2.0), [0; 4]), [0; 8], 0),
        1,
    );
    assert_eq!(regs.eax, 0b10);
}

#[test]
fn cmppd_e_cmpsd() {
    // cmppd xmm0, xmm1, 0 (66 0F C2 C1 00 — EQ).
    let code = [0x66, 0x0F, 0xC2, 0xC1, 0x00];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01(d2(1.0, 2.0), d2(1.0, 3.0)), [0; 8], 0),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [0xFFFF_FFFF, 0xFFFF_FFFF, 0, 0]
    );
    // cmppd UNORD com NaN no double alto.
    let code = [0x66, 0x0F, 0xC2, 0xC1, 0x03];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01(d2(1.0, f64::NAN), d2(1.0, 3.0)), [0; 8], 0),
        1,
    );
    assert_eq!(regs.xmm[0], [0, 0, 0xFFFF_FFFF, 0xFFFF_FFFF]);
    // cmpsd xmm0, xmm1, 1 (F2 0F C2 C1 01 — LT): só o double baixo.
    let code = [0xF2, 0x0F, 0xC2, 0xC1, 0x01];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01(d2(2.0, 100.0), d2(3.0, 200.0)), [0; 8], 0),
        1,
    );
    let hi = f64w(100.0);
    assert_eq!(
        regs.xmm[0],
        [0xFFFF_FFFF, 0xFFFF_FFFF, hi[0], hi[1]]
    );
}

#[test]
fn cvtps2pd_e_cvtpd2ps() {
    // cvtps2pd xmm0, xmm1 (0F 5A C1): [1.5, -2.5] -> doubles.
    let code = [0x0F, 0x5A, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01([0; 4], [f32b(1.5), f32b(-2.5), f32b(9.0), f32b(8.0)]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.xmm[0], d2(1.5, -2.5));
    // cvtpd2ps xmm0, xmm1 (66 0F 5A C1): [1.5, -2.5] -> floats, alto 0.
    let code = [0x66, 0x0F, 0x5A, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01([0xDEAD_BEEF; 4], d2(1.5, -2.5)), [0; 8], 0),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [f32b(1.5), f32b(-2.5), 0, 0]
    );
}

#[test]
fn cvtss2sd_e_cvtsd2ss() {
    // cvtss2sd xmm0, xmm1 (F3 0F 5A C1): baixo = double, alto preservado.
    let code = [0xF3, 0x0F, 0x5A, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(d2(1.0, 100.0), [f32b(2.5), 0, 0, 0]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.xmm[0], d2(2.5, 100.0));
    // cvtsd2ss xmm0, xmm1 (F2 0F 5A C1): só a lane 0 vira float;
    // lanes 1..3 preservadas (lane 1 = palavra alta do double 1.0
    // original, 0x3FF00000 — NÃO zerada).
    let code = [0xF2, 0x0F, 0x5A, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(d2(1.0, 100.0), d2(2.5, 200.0)),
            [0; 8],
            0,
        ),
        1,
    );
    let hi = f64w(100.0);
    assert_eq!(
        regs.xmm[0],
        [f32b(2.5), f64w(1.0)[1], hi[0], hi[1]]
    );
}

#[test]
fn cvtdq2ps_cvtps2dq_cvttps2dq() {
    // cvtdq2ps xmm0, xmm1 (0F 5B C1): [3, -2, 2147483647, -2147483648] -> floats.
    let code = [0x0F, 0x5B, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01([0; 4], [3, (-2i32) as u32, 0x7FFF_FFFF, 0x8000_0000]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [
            f32b(3.0),
            f32b(-2.0),
            f32b(2_147_483_648.0),
            f32b(-2_147_483_648.0)
        ]
    );
    // cvtps2dq xmm0, xmm1 (66 0F 5B C1): rounding nearest-even;
    // inválido (NaN, fora do range) -> 0x80000000.
    let code = [0x66, 0x0F, 0x5B, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [0; 4],
                [f32b(1.5), f32b(2.5), f32b(f32::NAN), f32b(1.0e30)],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.xmm[0], [2, 2, 0x8000_0000, 0x8000_0000]);
    // cvttps2dq xmm0, xmm1 (F3 0F 5B C1): trunca [1.9, -1.9, 2.5, -2.5].
    let code = [0xF3, 0x0F, 0x5B, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [0; 4],
                [f32b(1.9), f32b(-1.9), f32b(2.5), f32b(-2.5)],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.xmm[0], [1, (-1i32) as u32, 2, (-2i32) as u32]);
}

#[test]
fn cvtpd2dq_cvttpd2dq_cvtdq2pd() {
    // cvtpd2dq xmm0, xmm1 (F2 0F E6 C1): [1.5, 2.5] -> [2, 2, 0, 0].
    let code = [0xF2, 0x0F, 0xE6, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01([0xDEAD_BEEF; 4], d2(1.5, 2.5)), [0; 8], 0),
        1,
    );
    assert_eq!(regs.xmm[0], [2, 2, 0, 0]);
    // cvttpd2dq xmm0, xmm1 (66 0F E6 C1): trunca [1.9, -1.9].
    let code = [0x66, 0x0F, 0xE6, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01([0xDEAD_BEEF; 4], d2(1.9, -1.9)), [0; 8], 0),
        1,
    );
    assert_eq!(regs.xmm[0], [1, (-1i32) as u32, 0, 0]);
    // cvtdq2pd xmm0, xmm1 (F3 0F E6 C1): [3, -2] -> doubles.
    let code = [0xF3, 0x0F, 0xE6, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01([0; 4], [3, (-2i32) as u32, 9, 8]), [0; 8], 0),
        1,
    );
    assert_eq!(regs.xmm[0], d2(3.0, -2.0));
}

#[test]
fn pshufd_pshuflw_pshufhw() {
    // pshufd xmm0, xmm1, 0x1B (66 0F 70 C1 1B): inverte dwords.
    let code = [0x66, 0x0F, 0x70, 0xC1, 0x1B];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01([0; 4], [1, 2, 3, 4]), [0; 8], 0),
        1,
    );
    assert_eq!(regs.xmm[0], [4, 3, 2, 1]);
    // pshuflw xmm0, xmm1, 0x1B (F2 0F 70 C1 1B): inverte words da
    // metade baixa; metade alta preservada DO DESTINO.
    let code = [0xF2, 0x0F, 0x70, 0xC1, 0x1B];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01([0x1111_2222, 0x3333_4444, 0xAAAA_BBBB, 0xCCCC_DDDD], [0x1111_2222, 0x3333_4444, 0x5555_6666, 0x7777_8888]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [0x4444_3333, 0x2222_1111, 0xAAAA_BBBB, 0xCCCC_DDDD]
    );
    // pshufhw xmm0, xmm1, 0x1B (F3 0F 70 C1 1B): inverte words da
    // metade alta; metade baixa preservada DO DESTINO.
    let code = [0xF3, 0x0F, 0x70, 0xC1, 0x1B];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01([0x1111_2222, 0x3333_4444, 0xAAAA_BBBB, 0xCCCC_DDDD], [0x1111_2222, 0x3333_4444, 0x5555_6666, 0x7777_8888]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [0x1111_2222, 0x3333_4444, 0x8888_7777, 0x6666_5555]
    );
}

#[test]
fn punpcklqdq_e_punpckhqdq() {
    // punpcklqdq xmm0, xmm1 (66 0F 6C C1): [a0, b0].
    let code = [0x66, 0x0F, 0x6C, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01(d2(1.0, 2.0), d2(3.0, 4.0)), [0; 8], 0),
        1,
    );
    assert_eq!(regs.xmm[0], d2(1.0, 3.0));
    // punpckhqdq xmm0, xmm1 (66 0F 6D C1): [a1, b1].
    let code = [0x66, 0x0F, 0x6D, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01(d2(1.0, 2.0), d2(3.0, 4.0)), [0; 8], 0),
        1,
    );
    assert_eq!(regs.xmm[0], d2(2.0, 4.0));
}

#[test]
fn sqrtpd_minpd_maxpd_sqrtsd_minsd_maxsd() {
    // sqrtpd xmm0, xmm1 (66 0F 51 C1).
    let code = [0x66, 0x0F, 0x51, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01([0; 4], d2(4.0, 9.0)), [0; 8], 0),
        1,
    );
    assert_eq!(regs.xmm[0], d2(2.0, 3.0));
    // minpd (66 0F 5D C1) com NaN -> segundo operando.
    let code = [0x66, 0x0F, 0x5D, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01(d2(f64::NAN, 5.0), d2(3.0, f64::NAN)), [0; 8], 0),
        1,
    );
    assert_eq!(regs.xmm[0], d2(3.0, f64::NAN));
    // maxpd (66 0F 5F C1).
    let code = [0x66, 0x0F, 0x5F, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01(d2(1.0, 5.0), d2(3.0, 2.0)), [0; 8], 0),
        1,
    );
    assert_eq!(regs.xmm[0], d2(3.0, 5.0));
    // sqrtsd xmm0, xmm1 (F2 0F 51 C1): só o double baixo.
    let code = [0xF2, 0x0F, 0x51, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01(d2(9.0, 100.0), d2(16.0, 200.0)), [0; 8], 0),
        1,
    );
    assert_eq!(regs.xmm[0], d2(4.0, 100.0));
    // minsd/maxsd (F2 0F 5D/5F C1): só o double baixo.
    let code = [0xF2, 0x0F, 0x5D, 0xC1, 0xF2, 0x0F, 0x5F, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01(d2(3.0, 100.0), d2(7.0, 200.0)), [0; 8], 0),
        2,
    );
    assert_eq!(regs.xmm[0], d2(7.0, 100.0));
}

#[test]
fn lddqu_movq2dq_movdq2q() {
    // lddqu xmm0, [eax] (F2 0F F0 00): 16 bytes, não-alinhado ok.
    let mut data = [0u8; 16];
    for (i, b) in data.iter_mut().enumerate() {
        *b = (i + 1) as u8;
    }
    let code = [0xF2, 0x0F, 0xF0, 0x00];
    let (regs, _) = run_seq(
        &code,
        &[(0x2001, &data)],
        regs_with([[0; 4]; 8], [0; 8], 0x2001),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [
            u32::from_le_bytes([1, 2, 3, 4]),
            u32::from_le_bytes([5, 6, 7, 8]),
            u32::from_le_bytes([9, 10, 11, 12]),
            u32::from_le_bytes([13, 14, 15, 16]),
        ]
    );
    // movq2dq xmm0, mm1 (F3 0F D6 C1): baixo = mm1, alto = 0.
    let code = [0xF3, 0x0F, 0xD6, 0xC1];
    let mut mm = [0u64; 8];
    mm[1] = 0xDEAD_BEEF_CAFE_1234;
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with([[0xFFFF_FFFF; 4]; 8], mm, 0),
        1,
    );
    assert_eq!(regs.xmm[0], [0xCAFE_1234, 0xDEAD_BEEF, 0, 0]);
    // movdq2q mm0, xmm1 (F2 0F D6 C1): mm0 = baixo de xmm1.
    let code = [0xF2, 0x0F, 0xD6, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01([0; 4], [0xCAFE_1234, 0xDEAD_BEEF, 9, 8]), [0; 8], 0),
        1,
    );
    assert_eq!(regs.mm[0], 0xDEAD_BEEF_CAFE_1234);
}

#[test]
fn movd_xmm_gpr_corrige_bugs() {
    // movd xmm0, eax (66 0F 6E C0): o decoder antigo lia de xmm em
    // vez do GPR. xmm0 = [eax, 0, 0, 0].
    let code = [0x66, 0x0F, 0x6E, 0xC0];
    let mut regs = regs_with([[0xDEAD_BEEF; 4]; 8], [0; 8], 0);
    regs.eax = 0x1234_5678;
    let (regs, _) = run_seq(&code, &[], regs, 1);
    assert_eq!(regs.xmm[0], [0x1234_5678, 0, 0, 0]);
    // movd eax, xmm0 (66 0F 7E C0): o decoder antigo escrevia em xmm0
    // em vez do GPR.
    let code = [0x66, 0x0F, 0x7E, 0xC0];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01([0x1234_5678, 0xAAAA_BBBB, 0, 0], [0; 4]), [0; 8], 0),
        1,
    );
    assert_eq!(regs.eax, 0x1234_5678);
    assert_eq!(regs.xmm[0], [0x1234_5678, 0xAAAA_BBBB, 0, 0]);
    // movd [eax], xmm0 (66 0F 7E 00): grava só 4 bytes (o código
    // antigo gravava 128 bits via `Store` genérico).
    let code = [0x66, 0x0F, 0x7E, 0x00];
    let (_, arena) = run_seq(
        &code,
        &[(0x2004, &[0xAA; 4])],
        regs_with(xmm01([0x1234_5678, 0xAAAA_BBBB, 0, 0], [0; 4]), [0; 8], 0x2000),
        1,
    );
    assert_eq!(arena.read_u32(0x2000).unwrap(), 0x1234_5678);
    assert_eq!(arena.read_u32(0x2004).unwrap(), 0xAAAA_AAAA);
}

#[test]
fn movq_xmm_f3_7e() {
    // `movq xmm0, xmm1` (`F3 0F 7E C1`): move 64 bits e zera os 64
    // altos do destino. Regressão (revisão, B1): sem o braço `F3` a
    // instrução decodificava como `movd` MMX — reg-reg escrevia os
    // 32 bits baixos de `mm0` em `ecx` e deixava `xmm0` intacto.
    let regs = Registers::default();
    let bytes = [0xF3u8, 0x0F, 0x7E, 0xC1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let (insn, len) = emu_cpu::decode(&bytes, &regs).unwrap();
    assert_eq!(len, 4);
    assert!(matches!(
        insn,
        emu_cpu::Insn::Sse(emu_cpu::sse::Sse::MovqXmm {
            dst: 0,
            src_xmm: Some(1),
            mem: None,
        })
    ));
    let code = [0xF3, 0x0F, 0x7E, 0xC1];
    let mut mm = [0u64; 8];
    mm[0] = 0xDEAD_BEEF_CAFE_1234;
    let mut regs = regs_with(xmm01([0xFFFF_FFFF; 4], d2(2.5, 100.0)), mm, 0);
    regs.ecx = 0x1111_2222;
    let (regs, _) = run_seq(&code, &[], regs, 1);
    // 64 bits preservados (não truncados para 32), altos zerados.
    assert_eq!(regs.xmm[0], [f64w(2.5)[0], f64w(2.5)[1], 0, 0]);
    // O mis-decode antigo escreveria em `ecx` a partir de `mm0`.
    assert_eq!(regs.ecx, 0x1111_2222);
    assert_eq!(regs.mm[0], 0xDEAD_BEEF_CAFE_1234);
    // `movq xmm0, [eax]` (`F3 0F 7E 00`): load de 64 bits da memória.
    let code = [0xF3, 0x0F, 0x7E, 0x00];
    let (regs, arena) = run_seq(
        &code,
        &[(0x2000, &2.5f64.to_le_bytes())],
        regs_with(xmm01([0xFFFF_FFFF; 4], [0; 4]), mm, 0x2000),
        1,
    );
    assert_eq!(regs.xmm[0], [f64w(2.5)[0], f64w(2.5)[1], 0, 0]);
    // O mis-decode antigo escrevia 32 bits de `mm0` por cima do slot.
    assert_eq!(arena.read_u32(0x2000).unwrap(), f64w(2.5)[0]);
    assert_eq!(arena.read_u32(0x2004).unwrap(), f64w(2.5)[1]);
    // Formas inválidas não decodificam (#UD): `F2 0F 7E` e
    // `F2`/`F3 0F 6E` caíam nos braços MMX.
    for bytes in [
        [0xF2u8, 0x0F, 0x7E, 0xC0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        [0xF2, 0x0F, 0x6E, 0xC0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        [0xF3, 0x0F, 0x6E, 0xC0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    ] {
        assert!(emu_cpu::decode(&bytes, &regs).is_err(), "bytes {bytes:02X?}");
    }
}

#[test]
fn fences_sao_noop() {
    // lfence (0F AE E8), mfence (0F AE F0), sfence (0F AE F8):
    // executam como no-op e avançam o eip.
    let code = [
        0x0F, 0xAE, 0xE8, // lfence
        0x0F, 0xAE, 0xF0, // mfence
        0x0F, 0xAE, 0xF8, // sfence
    ];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with([[0; 4]; 8], [0; 8], 0),
        3,
    );
    assert_eq!(regs.eip, 0x1000 + 9);
}

#[test]
fn ldmxcsr_stmxcsr_roundtrip() {
    // stmxcsr [eax] (0F AE 18) grava o MXCSR; ldmxcsr [eax]
    // (0F AE 10) carrega. O MXCSR padrão do interpretador é 0x1F80
    // (na prática o guest o inicializa; aqui só o roundtrip importa).
    let code = [
        0x0F, 0xAE, 0x10, // ldmxcsr [eax]
        0x0F, 0xAE, 0x18, // stmxcsr [eax]
    ];
    let mx = (0x1F80u32 | (1 << 13)).to_le_bytes(); // RC=01 (p/ baixo)
    let (_, arena) = run_seq(
        &code,
        &[(0x2000, &mx)],
        regs_with([[0; 4]; 8], [0; 8], 0x2000),
        2,
    );
    assert_eq!(arena.read_u32(0x2000).unwrap(), 0x1F80 | (1 << 13));
}
