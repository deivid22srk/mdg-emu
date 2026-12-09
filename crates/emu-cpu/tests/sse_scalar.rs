//! Correção dos prefixos F2/F3/66 no `decode_sse()` (item 1, P0).
//!
//! Antes desta correção o decoder ignorava o prefixo em quase tudo e
//! decodificava as formas escalares/duplas como packed-single:
//! `addss` somava 4 lanes e destruía as lanes 1–3, `addsd` somava
//! floats em vez de doubles, `movsd` movia 128 bits em vez de 64,
//! `cvtsi2ss` virava `cvtsi2sd`, `shufpd` virava `shufps`, `movdqu`
//! virava `movq` (64 bits). ~520 ocorrências nos jogos calculavam
//! errado em silêncio (mesma classe do bug `fild`).
//!
//! Cada teste verifica que só a lane (ou o double) certa muda e que
//! as lanes altas do destino são preservadas — é exatamente o que a
//! decodificação errada destruía.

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

fn xmm1(v: [u32; 4]) -> [[u32; 4]; 8] {
    let mut x = [[0u32; 4]; 8];
    x[0] = v;
    x
}

fn xmm01(a: [u32; 4], b: [u32; 4]) -> [[u32; 4]; 8] {
    let mut x = [[0u32; 4]; 8];
    x[0] = a;
    x[1] = b;
    x
}

#[test]
fn addss_soma_so_a_lane0() {
    // addss xmm0, xmm1 (F3 0F 58 C1): lane 0 = 1+10; lanes 1..3 intactas.
    let code = [0xF3, 0x0F, 0x58, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [f32b(1.0), f32b(2.0), f32b(3.0), f32b(4.0)],
                [f32b(10.0), f32b(20.0), f32b(30.0), f32b(40.0)],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [f32b(11.0), f32b(2.0), f32b(3.0), f32b(4.0)]
    );
}

#[test]
fn mulss_subss_divss_escalares() {
    // mulss xmm0, xmm1 (F3 0F 59 C1); subss (F3 0F 5C C1); divss (F3 0F 5E C1).
    let code = [
        0xF3, 0x0F, 0x59, 0xC1, // mulss xmm0, xmm1
        0xF3, 0x0F, 0x5C, 0xC1, // subss xmm0, xmm1
        0xF3, 0x0F, 0x5E, 0xC1, // divss xmm0, xmm1
    ];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [f32b(6.0), f32b(2.0), f32b(3.0), f32b(4.0)],
                [f32b(3.0), f32b(20.0), f32b(30.0), f32b(40.0)],
            ),
            [0; 8],
            0,
        ),
        3,
    );
    // ((6*3) - 3) / 3 = 5 na lane 0; resto preservado.
    assert_eq!(
        regs.xmm[0],
        [f32b(5.0), f32b(2.0), f32b(3.0), f32b(4.0)]
    );
}

#[test]
fn addss_mem_le_so_4_bytes() {
    // addss xmm0, [eax] (F3 0F 58 00): lane 0 = 1+5; resto preservado.
    let code = [0xF3, 0x0F, 0x58, 0x00];
    let (regs, _) = run_seq(
        &code,
        &[(0x2000, &5.0f32.to_le_bytes())],
        regs_with(
            xmm1([f32b(1.0), f32b(2.0), f32b(3.0), f32b(4.0)]),
            [0; 8],
            0x2000,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [f32b(6.0), f32b(2.0), f32b(3.0), f32b(4.0)]
    );
}

#[test]
fn addsd_preserva_double_alto() {
    // addsd xmm0, xmm1 (F2 0F 58 C1): double baixo 1.5+2.5=4.0;
    // double alto (100.0) preservado — não somado com 200.0.
    let code = [0xF2, 0x0F, 0x58, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [f64w(1.5)[0], f64w(1.5)[1], f64w(100.0)[0], f64w(100.0)[1]],
                [f64w(2.5)[0], f64w(2.5)[1], f64w(200.0)[0], f64w(200.0)[1]],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    let lo = f64w(4.0);
    let hi = f64w(100.0);
    assert_eq!(regs.xmm[0], [lo[0], lo[1], hi[0], hi[1]]);
}

#[test]
fn mulsd_subsd_divsd_escalares() {
    // mulsd (F2 0F 59 C1); subsd (F2 0F 5C C1); divsd (F2 0F 5E C1).
    let code = [
        0xF2, 0x0F, 0x59, 0xC1, // mulsd xmm0, xmm1
        0xF2, 0x0F, 0x5C, 0xC1, // subsd xmm0, xmm1
        0xF2, 0x0F, 0x5E, 0xC1, // divsd xmm0, xmm1
    ];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [f64w(6.0)[0], f64w(6.0)[1], f64w(100.0)[0], f64w(100.0)[1]],
                [f64w(3.0)[0], f64w(3.0)[1], f64w(200.0)[0], f64w(200.0)[1]],
            ),
            [0; 8],
            0,
        ),
        3,
    );
    // ((6*3) - 3) / 3 = 5 no double baixo; alto preservado.
    let lo = f64w(5.0);
    let hi = f64w(100.0);
    assert_eq!(regs.xmm[0], [lo[0], lo[1], hi[0], hi[1]]);
}

#[test]
fn addpd_mulpd_subpd_divpd_packed_double() {
    // addpd (66 0F 58 C1) soma os DOIS doubles como double (não como
    // 4 floats: 1.5+2.5=4.0 e 100.0+200.0=300.0, não lixo de float).
    let code = [
        0x66, 0x0F, 0x58, 0xC1, // addpd xmm0, xmm1
        0x66, 0x0F, 0x59, 0xC1, // mulpd xmm0, xmm1
        0x66, 0x0F, 0x5C, 0xC1, // subpd xmm0, xmm1
        0x66, 0x0F, 0x5E, 0xC1, // divpd xmm0, xmm1
    ];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [f64w(1.5)[0], f64w(1.5)[1], f64w(100.0)[0], f64w(100.0)[1]],
                [f64w(2.5)[0], f64w(2.5)[1], f64w(200.0)[0], f64w(200.0)[1]],
            ),
            [0; 8],
            0,
        ),
        4,
    );
    // baixo: ((1.5+2.5)*2.5-2.5)/2.5 = 3.0; alto: ((100+200)*200-200)/200 = 299.0
    let lo = f64w(3.0);
    let hi = f64w(299.0);
    assert_eq!(regs.xmm[0], [lo[0], lo[1], hi[0], hi[1]]);
}

#[test]
fn movsd_load_mem_zera_double_alto() {
    // movsd xmm0, [eax] (F2 0F 10 00): baixo = m64, alto = 0.
    let code = [0xF2, 0x0F, 0x10, 0x00];
    let (regs, _) = run_seq(
        &code,
        &[(0x2000, &2.5f64.to_le_bytes())],
        regs_with(
            xmm1([0xDEAD_BEEF, 0xDEAD_BEEF, 0xDEAD_BEEF, 0xDEAD_BEEF]),
            [0; 8],
            0x2000,
        ),
        1,
    );
    let lo = f64w(2.5);
    assert_eq!(regs.xmm[0], [lo[0], lo[1], 0, 0]);
}

#[test]
fn movsd_load_reg_preserva_double_alto() {
    // movsd xmm0, xmm1 (F2 0F 10 C1): só o double baixo muda.
    let code = [0xF2, 0x0F, 0x10, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [f64w(1.0)[0], f64w(1.0)[1], f64w(100.0)[0], f64w(100.0)[1]],
                [f64w(9.0)[0], f64w(9.0)[1], f64w(200.0)[0], f64w(200.0)[1]],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    let lo = f64w(9.0);
    let hi = f64w(100.0);
    assert_eq!(regs.xmm[0], [lo[0], lo[1], hi[0], hi[1]]);
}

#[test]
fn movsd_store_mem_escreve_so_8_bytes() {
    // movsd [eax], xmm1 (F2 0F 11 08): 8 bytes; nada além.
    let code = [0xF2, 0x0F, 0x11, 0x08];
    let (_, arena) = run_seq(
        &code,
        &[(0x2008, &[0xAA; 8])],
        regs_with(
            xmm01(
                [0; 4],
                [f64w(2.5)[0], f64w(2.5)[1], f64w(200.0)[0], f64w(200.0)[1]],
            ),
            [0; 8],
            0x2000,
        ),
        1,
    );
    assert_eq!(arena.read_u32(0x2000).unwrap(), f64w(2.5)[0]);
    assert_eq!(arena.read_u32(0x2004).unwrap(), f64w(2.5)[1]);
    // Os 8 bytes seguintes (0x2008..0x2010) não foram tocados.
    assert_eq!(arena.read_u32(0x2008).unwrap(), 0xAAAA_AAAA);
    assert_eq!(arena.read_u32(0x200C).unwrap(), 0xAAAA_AAAA);
}

#[test]
fn movsd_store_reg_reg() {
    // movsd xmm0, xmm1 (F2 0F 11 C8 — reg=1 fonte, rm=0 destino):
    // só o double baixo de xmm0 muda.
    let code = [0xF2, 0x0F, 0x11, 0xC8];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [f64w(1.0)[0], f64w(1.0)[1], f64w(100.0)[0], f64w(100.0)[1]],
                [f64w(9.0)[0], f64w(9.0)[1], f64w(200.0)[0], f64w(200.0)[1]],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    let lo = f64w(9.0);
    let hi = f64w(100.0);
    assert_eq!(regs.xmm[0], [lo[0], lo[1], hi[0], hi[1]]);
}

#[test]
fn movdqu_load_store_128_bits() {
    // movdqu xmm0, [eax] (F3 0F 6F 00) carrega 16 bytes (não 8, como
    // o `movq` que o decoder produzia antes); movdqu [eax], xmm0
    // (F3 0F 7F 00) grava 16 bytes.
    let mut data = [0u8; 16];
    for (i, b) in data.iter_mut().enumerate() {
        *b = i as u8 + 1;
    }
    let code = [
        0xF3, 0x0F, 0x6F, 0x00, // movdqu xmm0, [eax]
        0xF3, 0x0F, 0x7F, 0x01, // movdqu [ecx], xmm0
    ];
    let mut regs = regs_with([[0; 4]; 8], [0; 8], 0x2000);
    regs.ecx = 0x3000;
    let (regs, arena) = run_seq(&code, &[(0x2000, &data)], regs, 2);
    assert_eq!(
        regs.xmm[0],
        [
            u32::from_le_bytes([1, 2, 3, 4]),
            u32::from_le_bytes([5, 6, 7, 8]),
            u32::from_le_bytes([9, 10, 11, 12]),
            u32::from_le_bytes([13, 14, 15, 16]),
        ]
    );
    for i in 0..16 {
        assert_eq!(arena.read_u8(0x3000 + i).unwrap(), i as u8 + 1);
    }
}

#[test]
fn movdqu_reg_reg() {
    // movdqu xmm0, xmm1 (F3 0F 6F C1): 128 bits.
    let code = [0xF3, 0x0F, 0x6F, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01([0; 4], [1, 2, 3, 4]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.xmm[0], [1, 2, 3, 4]);
}

#[test]
fn shufpd_seleciona_doubles() {
    // shufpd xmm0, xmm1, 0x01 (66 0F C6 C1 01): SDM — baixo = src ALTO
    // (bit0=1 → SRC[127:64]), alto = dst alto (bit1=0).
    let code = [0x66, 0x0F, 0xC6, 0xC1, 0x01];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [f64w(1.0)[0], f64w(1.0)[1], f64w(2.0)[0], f64w(2.0)[1]],
                [f64w(3.0)[0], f64w(3.0)[1], f64w(4.0)[0], f64w(4.0)[1]],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    let lo = f64w(4.0);
    let hi = f64w(2.0);
    assert_eq!(regs.xmm[0], [lo[0], lo[1], hi[0], hi[1]]);
    // shufpd xmm0, xmm1, 0x02: baixo = dst baixo, alto = src alto.
    let code = [0x66, 0x0F, 0xC6, 0xC1, 0x02];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [f64w(1.0)[0], f64w(1.0)[1], f64w(2.0)[0], f64w(2.0)[1]],
                [f64w(3.0)[0], f64w(3.0)[1], f64w(4.0)[0], f64w(4.0)[1]],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    let lo = f64w(1.0);
    let hi = f64w(4.0);
    assert_eq!(regs.xmm[0], [lo[0], lo[1], hi[0], hi[1]]);
}

#[test]
fn cvtpi2ps_e_cvtpi2pd() {
    // cvtpi2ps xmm0, mm1 (0F 2A C1): mm1 = [3, -2] (i32) -> [3.0, -2.0, 0, 0].
    let code = [0x0F, 0x2A, 0xC1];
    let mut mm = [0u64; 8];
    mm[1] = (3u32 as u64) | ((-2i32 as u32 as u64) << 32);
    let (regs, _) = run_seq(&code, &[], regs_with([[0xDEAD_BEEF; 4]; 8], mm, 0), 1);
    assert_eq!(regs.xmm[0], [f32b(3.0), f32b(-2.0), 0, 0]);
    // cvtpi2pd xmm0, mm1 (66 0F 2A C1): [3.0, -2.0] como doubles.
    let code = [0x66, 0x0F, 0x2A, 0xC1];
    let (regs, _) = run_seq(&code, &[], regs_with([[0xDEAD_BEEF; 4]; 8], mm, 0), 1);
    let lo = f64w(3.0);
    let hi = f64w(-2.0);
    assert_eq!(regs.xmm[0], [lo[0], lo[1], hi[0], hi[1]]);
}

#[test]
fn cvtsi2ss_preserva_lanes_altas() {
    // cvtsi2ss xmm0, eax (F3 0F 2A C0): eax=-7 -> lane 0 = -7.0f;
    // lanes 1..3 preservadas (o código anterior zerava a lane 1 e
    // escrevia double).
    let code = [0xF3, 0x0F, 0x2A, 0xC0];
    let mut regs = regs_with(
        xmm1([f32b(1.0), f32b(2.0), f32b(3.0), f32b(4.0)]),
        [0; 8],
        0,
    );
    regs.eax = (-7i32) as u32;
    let (regs, _) = run_seq(&code, &[], regs, 1);
    assert_eq!(
        regs.xmm[0],
        [f32b(-7.0), f32b(2.0), f32b(3.0), f32b(4.0)]
    );
}

#[test]
fn cvtsi2sd_preserva_double_alto() {
    // cvtsi2sd xmm0, eax (F2 0F 2A C0): baixo = -7.0, alto preservado.
    let code = [0xF2, 0x0F, 0x2A, 0xC0];
    let mut regs = regs_with(
        xmm1([f64w(1.0)[0], f64w(1.0)[1], f64w(100.0)[0], f64w(100.0)[1]]),
        [0; 8],
        0,
    );
    regs.eax = (-7i32) as u32;
    let (regs, _) = run_seq(&code, &[], regs, 1);
    let lo = f64w(-7.0);
    let hi = f64w(100.0);
    assert_eq!(regs.xmm[0], [lo[0], lo[1], hi[0], hi[1]]);
}

#[test]
fn cvttps2pi_e_cvtps2pi() {
    // cvttps2pi mm0, xmm1 (0F 2C C1): trunca [1.9, -2.9] -> [1, -2].
    let code = [0x0F, 0x2C, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01([0; 4], [f32b(1.9), f32b(-2.9), f32b(0.0), f32b(0.0)]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.mm[0], (1u64) | (((-2i32) as u32 as u64) << 32));
    // cvtps2pi mm0, xmm1 (0F 2D C1): rounding nearest-even (MXCSR
    // padrão): [1.5, 2.5] -> [2, 2] (empate p/ par).
    let code = [0x0F, 0x2D, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01([0; 4], [f32b(1.5), f32b(2.5), f32b(0.0), f32b(0.0)]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.mm[0], 2u64 | (2u64 << 32));
}

#[test]
fn cvttpd2pi_e_cvtpd2pi() {
    // cvttpd2pi mm0, xmm1 (66 0F 2C C1): trunca [1.9, -2.9] -> [1, -2].
    let code = [0x66, 0x0F, 0x2C, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [0; 4],
                [f64w(1.9)[0], f64w(1.9)[1], f64w(-2.9)[0], f64w(-2.9)[1]],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.mm[0], (1u64) | (((-2i32) as u32 as u64) << 32));
    // cvtpd2pi mm0, xmm1 (66 0F 2D C1): [1.5, 2.5] -> [2, 2].
    let code = [0x66, 0x0F, 0x2D, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [0; 4],
                [f64w(1.5)[0], f64w(1.5)[1], f64w(2.5)[0], f64w(2.5)[1]],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.mm[0], 2u64 | (2u64 << 32));
}

#[test]
fn cvttss2si_e_cvtss2si() {
    // cvttss2si eax, xmm1 (F3 0F 2C C1): trunca 7.9 -> 7.
    let code = [0xF3, 0x0F, 0x2C, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01([0; 4], [f32b(7.9), f32b(0.0), f32b(0.0), f32b(0.0)]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.eax, 7);
    // cvtss2si eax, xmm1 (F3 0F 2D C1): nearest-even: 7.5 -> 8, 8.5 -> 8.
    let code = [0xF3, 0x0F, 0x2D, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01([0; 4], [f32b(7.5), f32b(0.0), f32b(0.0), f32b(0.0)]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.eax, 8);
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01([0; 4], [f32b(8.5), f32b(0.0), f32b(0.0), f32b(0.0)]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.eax, 8);
}

#[test]
fn cvttsd2si_e_cvtsd2si() {
    // cvttsd2si eax, xmm1 (F2 0F 2C C1): trunca -7.9 -> -7.
    let code = [0xF2, 0x0F, 0x2C, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [0; 4],
                [f64w(-7.9)[0], f64w(-7.9)[1], f64w(0.0)[0], f64w(0.0)[1]],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.eax, (-7i32) as u32);
    // cvtsd2si eax, xmm1 (F2 0F 2D C1): -7.5 -> -8 (nearest-even).
    let code = [0xF2, 0x0F, 0x2D, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01(
                [0; 4],
                [f64w(-7.5)[0], f64w(-7.5)[1], f64w(0.0)[0], f64w(0.0)[1]],
            ),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.eax, (-8i32) as u32);
}

#[test]
fn cvt2si_invalido_vira_0x80000000() {
    // NaN, ±inf e fora de [-2^31, 2^31) viram o inteiro indefinido —
    // não o saturado do `as` do Rust (NaN→0, +inf→i32::MAX).
    let code = [0xF3, 0x0F, 0x2C, 0xC1]; // cvttss2si eax, xmm1
    for v in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        1.0e30,
        -1.0e30,
        2_147_483_648.0,
    ] {
        let (regs, _) = run_seq(
            &code,
            &[],
            regs_with(
                xmm01([0; 4], [f32b(v), 0, 0, 0]),
                [0; 8],
                0,
            ),
            1,
        );
        assert_eq!(regs.eax, 0x8000_0000, "valor {v}");
    }
    // -2^31 é válido e vira i32::MIN.
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm01([0; 4], [f32b(-2_147_483_648.0), 0, 0, 0]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(regs.eax, 0x8000_0000);
}

#[test]
fn cvtss2si_respeita_rounding_do_mxcsr() {
    // cvtss2si com RC=01 (p/ baixo): 1.9 -> 1. Com RC=10 (p/ cima):
    // 1.1 -> 2. Com RC=11 (trunca): -1.9 -> -1.
    let code = [0xF3, 0x0F, 0x2D, 0xC1];
    for (rc, v, want) in [
        (1u32, 1.9f32, 1i32),
        (2u32, 1.1f32, 2i32),
        (3u32, -1.9f32, -1i32),
    ] {
        let mut regs = regs_with(
            xmm01([0; 4], [f32b(v), 0, 0, 0]),
            [0; 8],
            0,
        );
        regs.mxcsr = rc << 13;
        let (regs, _) = run_seq(&code, &[], regs, 1);
        assert_eq!(regs.eax, want as u32, "RC={rc} valor={v}");
    }
}

#[test]
fn psrldq_e_pslldq() {
    // psrldq xmm0, 4 (66 0F 73 D8 04): bytes p/ a direita.
    let code = [0x66, 0x0F, 0x73, 0xD8, 0x04];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm1([
                0x04030201, 0x08070605, 0x0C0B0A09, 0x100F0E0D,
            ]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [0x08070605, 0x0C0B0A09, 0x100F0E0D, 0x00000000]
    );
    // pslldq xmm0, 4 (66 0F 73 F8 04): bytes p/ a esquerda.
    let code = [0x66, 0x0F, 0x73, 0xF8, 0x04];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            xmm1([
                0x04030201, 0x08070605, 0x0C0B0A09, 0x100F0E0D,
            ]),
            [0; 8],
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [0x00000000, 0x04030201, 0x08070605, 0x0C0B0A09]
    );
    // psrldq xmm0, 16 zera tudo.
    let code = [0x66, 0x0F, 0x73, 0xD8, 0x10];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(xmm1([0xFFFFFFFF; 4]), [0; 8], 0),
        1,
    );
    assert_eq!(regs.xmm[0], [0; 4]);
}

#[test]
fn psraq_nao_existe_sem_66() {
    // `0F 73 /3` sem `66` é reservado (não existe `psraq`): o decoder
    // antigo o executava como `psra` de 64 bits. Agora é Unimplemented.
    let code = [0x0F, 0x73, 0xD8, 0x04];
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x5000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena.write(0x1000, &code).unwrap();
    let mut regs = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    let mut it = emu_cpu::Interpreter::new();
    let r = it.step(&mut regs, &mut arena).unwrap();
    assert!(matches!(r, StepResult::Unimplemented { .. }));
}

#[test]
fn decode_lens_prefixadas() {
    // Comprimentos: F3 0F 58 C1 = 4; F2 0F 10 00 = 4; 66 0F C6 C1 02 = 5.
    let regs = Registers::default();
    for (bytes, len) in [
        ([0xF3u8, 0x0F, 0x58, 0xC1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], 4u8),
        ([0xF2, 0x0F, 0x10, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], 4u8),
        ([0x66, 0x0F, 0xC6, 0xC1, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], 5u8),
        ([0xF3, 0x0F, 0x6F, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], 4u8),
    ] {
        let (_, l) = emu_cpu::decode(&bytes, &regs).unwrap();
        assert_eq!(l, len, "bytes {bytes:02X?}");
    }
    // `0F 73 /3` sem `66` não decodifica.
    let bytes = [0x0Fu8, 0x73, 0xD8, 0x04, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    assert!(emu_cpu::decode(&bytes, &regs).is_err());
}
