//! SSE1 que faltava (item 2, P0): MOVLPS/MOVHPS, ANDPS/ORPS/ANDNPS,
//! UNPCKLPS/UNPCKHPS, CMPPS/CMPSS, COMISS/UCOMISS, MOVMSKPS, SQRT/
//! RSQRT/RCP (PS+SS), MIN/MAX (PS+SS), PEXTRW/PINSRW, PMULHUW,
//! PSHUFW, MOVNTPS/MOVNTQ.
//!
//! Quase todos eram `Unknown` antes; `movlps/movhps` aparecem ~280×
//! em cada jogo 3D.

use emu_api::cpu::{CpuBackend, Registers, StepResult};
use emu_api::memory::GuestMemory;

fn f32b(v: f32) -> u32 {
    v.to_bits()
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

#[test]
fn movlps_load_store() {
    // movlps xmm0, [eax] (0F 12 00): baixo = m64, alto preservado.
    let code = [0x0F, 0x12, 0x00];
    let mut mem = [0u8; 8];
    mem[..4].copy_from_slice(&10.0f32.to_le_bytes());
    mem[4..].copy_from_slice(&20.0f32.to_le_bytes());
    let (regs, _) = run_seq(
        &code,
        &[(0x2000, &mem)],
        regs_with(
            xmm01([1, 2, 3, 4], [0; 4]),
            [0; 8],
            0x2000,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [f32b(10.0), f32b(20.0), 3, 4]
    );
    // movlps [eax], xmm0 (0F 13 00): grava só 8 bytes.
    let code = [0x0F, 0x13, 0x00];
    let (_, arena) = run_seq(
        &code,
        &[(0x2008, &[0xAA; 8])],
        regs_with(
            xmm01([f32b(10.0), f32b(20.0), 3, 4], [0; 4]),
            [0; 8],
            0x2000,
        ),
        1,
    );
    assert_eq!(arena.read_u32(0x2000).unwrap(), f32b(10.0));
    assert_eq!(arena.read_u32(0x2004).unwrap(), f32b(20.0));
    assert_eq!(arena.read_u32(0x2008).unwrap(), 0xAAAA_AAAA);
}

#[test]
fn movhps_load_store_e_movlhps() {
    // movhps xmm0, [eax] (0F 16 00): alto = m64, baixo preservado.
    let code = [0x0F, 0x16, 0x00];
    let mut mem = [0u8; 8];
    mem[..4].copy_from_slice(&30.0f32.to_le_bytes());
    mem[4..].copy_from_slice(&40.0f32.to_le_bytes());
    let (regs, _) = run_seq(
        &code,
        &[(0x2000, &mem)],
        regs_with(
            xmm01([1, 2, 3, 4], [0; 4]),
            [0; 8],
            0x2000,
        ),
        1,
    );
    assert_eq!(regs.xmm[0], [1, 2, f32b(30.0), f32b(40.0)]);
    // movhps [eax], xmm0 (0F 17 00): grava as lanes altas.
    let code = [0x0F, 0x17, 0x00];
    let (_, arena) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01([1, 2, f32b(30.0), f32b(40.0)], [0; 4]),
            [0; 8],
            0x2000,
        ),
        1,
    );
    assert_eq!(arena.read_u32(0x2000).unwrap(), f32b(30.0));
    assert_eq!(arena.read_u32(0x2004).unwrap(), f32b(40.0));
    // movlhps xmm0, xmm1 (0F 16 C1): alto de xmm0 = baixo de xmm1.
    let code = [0x0F, 0x16, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01([1, 2, 3, 4], [5, 6, 7, 8]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.xmm[0], [1, 2, 5, 6]);
}

#[test]
fn andps_orps_andnps() {
    // andps (0F 54 C1), orps (0F 55 C1), andnps (0F 56 C1).
    let a = [0xFF00FF00u32, 0x0F0F0F0F, 0xAAAAAAAA, 0x12345678];
    let b = [0x0F0F0F0Fu32, 0xFF00FF00, 0x55555555, 0x87654321];
    let code = [
        0x0F, 0x54, 0xC1, // andps xmm0, xmm1
        0x0F, 0x55, 0xC1, // orps xmm0, xmm1
        0x0F, 0x56, 0xC1, // andnps xmm0, xmm1
    ];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01(a, b), [0; 8], 0),
        3,
    );
    // andps: a&b; orps: (a&b)|b = b; andnps: ~b & b = 0.
    assert_eq!(regs.xmm[0], [0, 0, 0, 0]);
    // Andnps isolado: ~a & b.
    let code = [0x0F, 0x56, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm01(a, b), [0; 8], 0),
        1,
    );
    let mut want = [0u32; 4];
    for i in 0..4 {
        want[i] = !a[i] & b[i];
    }
    assert_eq!(regs.xmm[0], want);
}

#[test]
fn unpcklps_e_unpckhps() {
    // unpcklps xmm0, xmm1 (0F 14 C1): [a0, b0, a1, b1].
    let code = [0x0F, 0x14, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01([1, 2, 3, 4], [5, 6, 7, 8]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.xmm[0], [1, 5, 2, 6]);
    // unpckhps xmm0, xmm1 (0F 15 C1): [a2, b2, a3, b3].
    let code = [0x0F, 0x15, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01([1, 2, 3, 4], [5, 6, 7, 8]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.xmm[0], [3, 7, 4, 8]);
}

#[test]
fn cmpps_predicados() {
    // cmpps xmm0, xmm1, imm8 (0F C2 C1 imm): EQ=0, LT=1, LE=2,
    // UNORD=3, NEQ=4, NLT=5, NLE=6, ORD=7.
    let a = [1.0f32, 2.0, 3.0, f32::NAN];
    let b = [1.0f32, 3.0, 2.0, 5.0];
    let abits: [u32; 4] = [f32b(a[0]), f32b(a[1]), f32b(a[2]), f32b(a[3])];
    let bbits: [u32; 4] = [f32b(b[0]), f32b(b[1]), f32b(b[2]), f32b(b[3])];
    // EQ: [T, F, F, F]; LT: [F, T, F, F]; LE: [T, T, F, F];
    // UNORD: [F, F, F, T]; NEQ: [F, T, T, T]; ORD: [T, T, T, F].
    for (pred, want) in [
        (0u8, [0xFFFF_FFFFu32, 0, 0, 0]),
        (1u8, [0, 0xFFFF_FFFF, 0, 0]),
        (2u8, [0xFFFF_FFFF, 0xFFFF_FFFF, 0, 0]),
        (3u8, [0, 0, 0, 0xFFFF_FFFF]),
        (4u8, [0, 0xFFFF_FFFF, 0xFFFF_FFFF, 0xFFFF_FFFF]),
        (5u8, [0xFFFF_FFFF, 0, 0xFFFF_FFFF, 0xFFFF_FFFF]),
        (6u8, [0, 0, 0xFFFF_FFFF, 0xFFFF_FFFF]),
        (7u8, [0xFFFF_FFFF, 0xFFFF_FFFF, 0xFFFF_FFFF, 0]),
    ] {
        let code = [0x0F, 0xC2, 0xC1, pred];
        let (regs, _) = run_seq(
            &code,
            &[],
            regs_with(xmm01(abits, bbits), [0; 8], 0),
            1,
        );
        assert_eq!(regs.xmm[0], want, "pred={pred}");
    }
}

#[test]
fn cmpss_escalar_preserva_lanes() {
    // cmpss xmm0, xmm1, 1 (F3 0F C2 C1 01 — LT): só lane 0 muda.
    let code = [0xF3, 0x0F, 0xC2, 0xC1, 0x01];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01([f32b(2.0), 0x1111_1111, 0x2222_2222, 0x3333_3333], [f32b(3.0), 0, 0, 0]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [0xFFFF_FFFF, 0x1111_1111, 0x2222_2222, 0x3333_3333]
    );
}

#[test]
fn comiss_e_ucomiss_flags() {
    // comiss xmm0, xmm1 (0F 2E C1); ucomiss (0F 2F C1).
    // EFLAGS: CF=1, PF=4, ZF=64. Maior: 0. Menor: CF. Igual: ZF.
    // Não-ordenado: CF|PF|ZF = 69.
    for (op, a, b, want) in [
        (0x2Eu8, 2.0f32, 1.0f32, 0u32),
        (0x2E, 1.0, 2.0, 1),
        (0x2E, 2.0, 2.0, 64),
        (0x2E, f32::NAN, 2.0, 69),
        (0x2E, 2.0, f32::NAN, 69),
        (0x2F, 2.0, 1.0, 0),
        (0x2F, 1.0, 2.0, 1),
        (0x2F, 2.0, 2.0, 64),
        (0x2F, f32::NAN, 2.0, 69),
    ] {
        let code = [0x0F, op, 0xC1];
        let (regs, _) = run_seq(
            &code,
            &[],
            regs_with(
                xmm01([f32b(a), 0, 0, 0], [f32b(b), 0, 0, 0]),
                [0; 8],
                0,
            ),
            1,
        );
        assert_eq!(regs.eflags & 0x8D7, want, "op=0x{op:02X} a={a} b={b}");
        // SF/AF/OF são limpos.
        assert_eq!(regs.eflags & (0x80 | 0x10 | 0x800), 0);
    }
}

#[test]
fn movmskps() {
    // movmskps eax, xmm0 (0F 50 C0): bit i = sinal da lane i.
    let code = [0x0F, 0x50, 0xC0];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [0x8000_0000, 0x0000_0000, 0x8000_0000, 0x7F80_0000],
                [0; 4],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.eax, 0b0101);
}

#[test]
fn sqrtps_e_sqrtss() {
    // sqrtps xmm0, xmm1 (0F 51 C1): [1, 4, 9, 16] -> [1, 2, 3, 4].
    let code = [0x0F, 0x51, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [0; 4],
                [f32b(1.0), f32b(4.0), f32b(9.0), f32b(16.0)],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [f32b(1.0), f32b(2.0), f32b(3.0), f32b(4.0)]
    );
    // sqrtps de negativo (exceto -0.0) -> QNaN indefinido 0xFFC00000.
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [0; 4],
                [f32b(-1.0), f32b(-0.0), f32b(f32::INFINITY), f32b(f32::NAN)],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [0xFFC0_0000, f32b(-0.0), f32b(f32::INFINITY), f32b(f32::NAN)]
    );
    // sqrtss xmm0, xmm1 (F3 0F 51 C1): só lane 0; resto preservado.
    let code = [0xF3, 0x0F, 0x51, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [f32b(9.0), 0x1111_1111, 0x2222_2222, 0x3333_3333],
                [f32b(16.0), 0, 0, 0],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [f32b(4.0), 0x1111_1111, 0x2222_2222, 0x3333_3333]
    );
}

#[test]
fn rsqrtps_e_rcpps() {
    // rsqrtps xmm0, xmm1 (0F 52 C1): 1/sqrt(x).
    let code = [0x0F, 0x52, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [0; 4],
                [f32b(4.0), f32b(1.0), f32b(0.0), f32b(-1.0)],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [f32b(0.5), f32b(1.0), f32b(f32::INFINITY), 0xFFC0_0000]
    );
    // rcpps xmm0, xmm1 (0F 53 C1): 1/x; 1/0 = +inf; 1/-0 = -inf.
    let code = [0x0F, 0x53, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [0; 4],
                [f32b(2.0), f32b(0.0), f32b(-0.0), f32b(f32::INFINITY)],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [
            f32b(0.5),
            f32b(f32::INFINITY),
            f32b(f32::NEG_INFINITY),
            f32b(0.0)
        ]
    );
    // rsqrtss xmm0, xmm1 (F3 0F 52 C1): só lane 0.
    let code = [0xF3, 0x0F, 0x52, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [f32b(4.0), 0x1111_1111, 0x2222_2222, 0x3333_3333],
                [f32b(4.0), 0, 0, 0],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [f32b(0.5), 0x1111_1111, 0x2222_2222, 0x3333_3333]
    );
    // rcpss xmm0, xmm1 (F3 0F 53 C1): 1/src na lane 0.
    let code = [0xF3, 0x0F, 0x53, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [f32b(4.0), 0x1111_1111, 0x2222_2222, 0x3333_3333],
                [f32b(4.0), 0, 0, 0],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [f32b(0.25), 0x1111_1111, 0x2222_2222, 0x3333_3333]
    );
}

#[test]
fn minps_maxps_semantica_intel() {
    // minps xmm0, xmm1 (0F 5D C1); maxps (0F 5F C1).
    // Se um operando é NaN, o resultado é o SEGUNDO operando.
    // ±0.0: min(-0, +0) = +0 (segundo); max(+0, -0) = -0 (segundo).
    let code = [0x0F, 0x5D, 0xC1]; // minps
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [f32b(f32::NAN), f32b(5.0), f32b(-0.0), f32b(3.0)],
                [f32b(5.0), f32b(f32::NAN), f32b(0.0), f32b(7.0)],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [f32b(5.0), f32b(f32::NAN), f32b(0.0), f32b(3.0)]
    );
    let code = [0x0F, 0x5F, 0xC1]; // maxps
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [f32b(f32::NAN), f32b(5.0), f32b(0.0), f32b(3.0)],
                [f32b(5.0), f32b(f32::NAN), f32b(-0.0), f32b(7.0)],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [f32b(5.0), f32b(f32::NAN), f32b(-0.0), f32b(7.0)]
    );
    // minss/maxss escalares (F3 0F 5D/5F C1): só lane 0.
    let code = [0xF3, 0x0F, 0x5D, 0xC1, 0xF3, 0x0F, 0x5F, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [f32b(3.0), 0x1111_1111, 0x2222_2222, 0x3333_3333],
                [f32b(7.0), 0, 0, 0],
            ),
            [0; 8],
            0,
        ),
        2,
    );
    // minss: 3; maxss: max(3, 7) = 7.
    assert_eq!(
        regs.xmm[0],
        [f32b(7.0), 0x1111_1111, 0x2222_2222, 0x3333_3333]
    );
}

#[test]
fn pextrw_e_pinsrw() {
    // pextrw eax, mm0, 1 (0F C5 C0 01): word 1 (bits 16..31).
    let code = [0x0F, 0xC5, 0xC0, 0x01];
    let mut mm = [0u64; 8];
    mm[0] = 0x1111_2222_3333_4444;
    let (regs, _) = run_seq(&code, &[], regs_with([[0; 4]; 8], mm, 0), 1);
    assert_eq!(regs.eax, 0x3333);
    // pinsrw mm0, eax, 2 (0F C4 C0 02): word 2 (bits 32..47) =
    // low16(eax) = 0xBEEF. mm0 = 0x1111_2222_3333_4444 (word 2 é
    // 0x2222) -> 0x1111_BEEF_3333_4444.
    let code = [0x0F, 0xC4, 0xC0, 0x02];
    let mut regs = regs_with([[0; 4]; 8], mm, 0);
    regs.eax = 0xDEAD_BEEF;
    let (regs, _) = run_seq(&code, &[], regs, 1);
    assert_eq!(regs.mm[0], 0x1111_BEEF_3333_4444);
    // Forma 66 (xmm): pextrw eax, xmm0, 5 (66 0F C5 C0 05).
    let code = [0x66, 0x0F, 0xC5, 0xC0, 0x05];
    let mut xmm = [[0u32; 4]; 8];
    xmm[0] = [0x1111_2222, 0x3333_4444, 0x5555_6666, 0x7777_8888];
    let (regs, _) = run_seq(&code, &[], regs_with(xmm, [0; 8], 0), 1);
    assert_eq!(regs.eax, 0x5555);
    // pinsrw xmm0, eax, 5 (66 0F C4 C0 05).
    let code = [0x66, 0x0F, 0xC4, 0xC0, 0x05];
    let mut regs = regs_with(xmm, [0; 8], 0);
    regs.eax = 0xABCD;
    let (regs, _) = run_seq(&code, &[], regs, 1);
    assert_eq!(
        regs.xmm[0],
        [0x1111_2222, 0x3333_4444, 0xABCD_6666, 0x7777_8888]
    );
}

#[test]
fn pmulhuw() {
    // pmulhuw mm0, mm1 (0F E4 C1): high16 do produto não sinalizado.
    // mm0 words [0xFFFF, 0x8000, 0x0000, 0x0001],
    // mm1 words [0xFFFF, 0x0002, 0x1234, 0x0002]:
    // 0xFFFF*0xFFFF=0xFFFE0001 -> 0xFFFE; 0x8000*0x0002=0x10000 -> 0x0001;
    // 0 -> 0; 0x0002 -> 0.
    let code = [0x0F, 0xE4, 0xC1];
    let mut mm = [0u64; 8];
    mm[0] = 0x0001_0000_8000_FFFF;
    mm[1] = 0x0002_1234_0002_FFFF;
    let (regs, _) = run_seq(&code, &[], regs_with([[0; 4]; 8], mm, 0), 1);
    assert_eq!(regs.mm[0], 0x0000_0000_0001_FFFE);
}

#[test]
fn pshufw() {
    // pshufw mm0, mm1, 0x1B (0F 70 C1 1B): inverte a ordem das words.
    let code = [0x0F, 0x70, 0xC1, 0x1B];
    let mut mm = [0u64; 8];
    mm[1] = 0x1111_2222_3333_4444;
    let (regs, _) = run_seq(&code, &[], regs_with([[0; 4]; 8], mm, 0), 1);
    assert_eq!(regs.mm[0], 0x4444_3333_2222_1111);
    // pshufw mm0, mm1, 0x00: todas as words = word 0 da fonte.
    let code = [0x0F, 0x70, 0xC1, 0x00];
    let (regs, _) = run_seq(&code, &[], regs_with([[0; 4]; 8], mm, 0), 1);
    assert_eq!(regs.mm[0], 0x4444_4444_4444_4444);
}

#[test]
fn movntps_e_movntq() {
    // movntps [eax], xmm0 (0F 2B 00): 16 bytes (store não-temporal).
    let code = [0x0F, 0x2B, 0x00];
    let (_, arena) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01([1, 2, 3, 4], [0; 4]),
            [0; 8],
            0x2000,
        ),
        1,
    );
    for i in 0..4 {
        assert_eq!(arena.read_u32(0x2000 + 4 * i).unwrap(), (i + 1) as u32);
    }
    // movntq [eax], mm0 (0F E7 00): 8 bytes.
    let code = [0x0F, 0xE7, 0x00];
    let mut mm = [0u64; 8];
    mm[0] = 0xDEAD_BEEF_CAFE_1234;
    let (_, arena) = run_seq(&code, &[], regs_with([[0; 4]; 8], mm, 0x2000), 1);
    assert_eq!(arena.read_u32(0x2000).unwrap(), 0xCAFE_1234);
    assert_eq!(arena.read_u32(0x2004).unwrap(), 0xDEAD_BEEF);
}
