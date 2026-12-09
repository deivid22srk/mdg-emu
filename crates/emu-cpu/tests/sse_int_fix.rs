//! Correções de mis-decode do cluster E e dos shifts reg-reg
//! (mesma classe do item 1 — encontrados durante o trabalho).
//!
//! O mapa antigo dizia `0F E0–E3` = add/sub saturado com sinal e
//! `0F E8/E9/EA/EC` = `psub` simples. O mapa real (Intel SDM /
//! `arch/x86/lib/x86-opcode-map.txt`):
//!   E0 = `pavgb`, E1 = `psraw`, E2 = `psrad`, E3 = `pavgw`,
//!   E8 = `psubsb`, E9 = `psubsw`, EA = `pminsw`, EC = `paddsb`,
//!   ED = `paddsw`, EE = `pmaxsw`, F8–FB = `psubb/w/d/q`.
//! Dois testes antigos de `mmx_ops.rs` codificavam os opcodes
//! errados e passavam só porque o decoder também estava errado —
//! foram corrigidos junto (0F E8→F8, E9→F9, EA→FA, E0→EC).
//!
//! Também coberto aqui: `pmovmskb` (0F D7 — o decoder antigo
//! retornava `None` apesar de existir execução para ele) e os
//! shifts reg-reg `psrl/psra/psll` (0F D1–D3 / F1–F3).

use emu_api::cpu::{CpuBackend, Registers, StepResult};
use emu_api::memory::GuestMemory;

fn run_seq(
    code: &[u8],
    mut regs: Registers,
    steps: usize,
) -> Registers {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x5000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena.write(0x1000, code).unwrap();
    regs.eip = 0x1000;
    let mut it = emu_cpu::Interpreter::new();
    for _ in 0..steps {
        let r = it.step(&mut regs, &mut arena).unwrap();
        assert_eq!(r, StepResult::Continue);
    }
    regs
}

fn regs_mm(a: u64, b: u64) -> Registers {
    let mut mm = [0u64; 8];
    mm[0] = a;
    mm[1] = b;
    Registers {
        mm,
        ..Registers::default()
    }
}

fn regs_xmm(a: [u32; 4], b: [u32; 4]) -> Registers {
    let mut xmm = [[0u32; 4]; 8];
    xmm[0] = a;
    xmm[1] = b;
    Registers {
        xmm,
        ..Registers::default()
    }
}

#[test]
fn pavgb_e_pavgw() {
    // pavgb mm0, mm1 (0F E0 C1): (a+b+1)>>1 por byte.
    // [200, 101] e [100, 100] -> [(200+100+1)/2=150, (101+100+1)/2=101].
    let regs = run_seq(&[0x0F, 0xE0, 0xC1], regs_mm(0x65C8, 0x6464), 1);
    assert_eq!(regs.mm[0].to_le_bytes(), [150, 101, 0, 0, 0, 0, 0, 0]);
    // pavgw mm0, mm1 (0F E3 C1): words [0xFFFF, 0x0001] e [0x0001, 0xFFFF]
    // -> [0x8000, 0x8000].
    let regs = run_seq(
        &[0x0F, 0xE3, 0xC1],
        regs_mm(0x0001_FFFF, 0xFFFF_0001),
        1,
    );
    assert_eq!(regs.mm[0], 0x8000_8000);
    // Forma 66 (128 bits): pavgb xmm0, xmm1 (66 0F E0 C1).
    let regs = run_seq(
        &[0x66, 0x0F, 0xE0, 0xC1],
        regs_xmm([0xC8C8C8C8, 0, 0, 0], [0x64646464, 0, 0, 0]),
        1,
    );
    assert_eq!(regs.xmm[0][0], 0x96969696);
}

#[test]
fn psraw_psrad_reg_form() {
    // psraw mm0, mm1 (0F E1 C1): shift = low64(mm1) = 2.
    // words [-8, 7, -32768, 0] >> 2 -> [-2, 1, -8192, 0].
    let mut regs = regs_mm(0x0000_8000_0007_FFF8, 2);
    regs = run_seq(&[0x0F, 0xE1, 0xC1], regs, 1);
    assert_eq!(regs.mm[0], 0x0000_E000_0001_FFFE);
    // psrad mm0, mm1 (0F E2 C1): shift = 1.
    // dwords [-16, 0x7FFFFFFF] >> 1 -> [-8, 0x3FFFFFFF].
    let regs = run_seq(
        &[0x0F, 0xE2, 0xC1],
        regs_mm(0x7FFF_FFFF_FFFF_FFF0, 1),
        1,
    );
    assert_eq!(regs.mm[0], 0x3FFF_FFFF_FFFF_FFF8);
    // psraw com count >= 16: tudo vira 0 (positivo) ou -1 (negativo).
    let regs = run_seq(
        &[0x0F, 0xE1, 0xC1],
        regs_mm(0x7FFF_7FFF_7FFF_7FFF, 100),
        1,
    );
    assert_eq!(regs.mm[0], 0);
    let regs = run_seq(
        &[0x0F, 0xE1, 0xC1],
        regs_mm(0x8000_8000_8000_8000, 100),
        1,
    );
    assert_eq!(regs.mm[0], 0xFFFF_FFFF_FFFF_FFFF);
}

#[test]
fn psrl_psll_reg_form() {
    // psrlw mm0, mm1 (0F D1 C1): shift = 4.
    // words [0x1234, 0xFFFF] >> 4 -> [0x0123, 0x0FFF].
    let regs = run_seq(
        &[0x0F, 0xD1, 0xC1],
        regs_mm(0x0000_0000_FFFF_1234, 4),
        1,
    );
    assert_eq!(regs.mm[0], 0x0000_0000_0FFF_0123);
    // psrld mm0, mm1 (0F D2 C1): shift = 8.
    let regs = run_seq(
        &[0x0F, 0xD2, 0xC1],
        regs_mm(0x1234_5678_9ABC_DEF0, 8),
        1,
    );
    assert_eq!(regs.mm[0], 0x0012_3456_009A_BCDE);
    // psrlq mm0, mm1 (0F D3 C1): shift = 32.
    let regs = run_seq(
        &[0x0F, 0xD3, 0xC1],
        regs_mm(0xDEAD_BEEF_CAFE_1234, 32),
        1,
    );
    assert_eq!(regs.mm[0], 0x0000_0000_DEAD_BEEF);
    // psllw mm0, mm1 (0F F1 C1): shift = 4.
    let regs = run_seq(
        &[0x0F, 0xF1, 0xC1],
        regs_mm(0x0000_0000_0001_1234, 4),
        1,
    );
    assert_eq!(regs.mm[0], 0x0000_0000_0010_2340);
    // pslld mm0, mm1 (0F F2 C1): shift = 16.
    let regs = run_seq(
        &[0x0F, 0xF2, 0xC1],
        regs_mm(0x0000_1234_0000_5678, 16),
        1,
    );
    assert_eq!(regs.mm[0], 0x1234_0000_5678_0000);
    // psllq mm0, mm1 (0F F3 C1): shift = 8.
    let regs = run_seq(
        &[0x0F, 0xF3, 0xC1],
        regs_mm(0x0000_0000_00FF_FF00, 8),
        1,
    );
    assert_eq!(regs.mm[0], 0x0000_0000_FFFF_0000);
}

#[test]
fn pminsw_pmaxsw() {
    // pminsw mm0, mm1 (0F EA C1): words [100, -100, 5, -5] vs
    // [50, -50, 10, -10] -> [50, -100, 5, -10].
    let regs = run_seq(
        &[0x0F, 0xEA, 0xC1],
        regs_mm(0xFFFB_0005_FF9C_0064, 0xFFF6_000A_FFCE_0032),
        1,
    );
    assert_eq!(regs.mm[0], 0xFFF6_0005_FF9C_0032);
    // pmaxsw mm0, mm1 (0F EE C1) -> [100, -50, 10, -5].
    let regs = run_seq(
        &[0x0F, 0xEE, 0xC1],
        regs_mm(0xFFFB_0005_FF9C_0064, 0xFFF6_000A_FFCE_0032),
        1,
    );
    assert_eq!(regs.mm[0], 0xFFFB_000A_FFCE_0064);
}

#[test]
fn pmuludq() {
    // pmuludq mm0, mm1 (0F F4 C1): na forma MMX só os dwords BAIXOS
    // entram (um produto de 64 bits): 0xFFFFFFFF * 0x00000002
    // = 0x1_FFFFFFFE. (Os dwords altos NÃO são multiplicados na
    // forma MMX — isso só existe na forma 66/SSE2, abaixo.)
    let regs = run_seq(
        &[0x0F, 0xF4, 0xC1],
        regs_mm(0x0000_0002_FFFF_FFFF, 0x0000_0003_0000_0002),
        1,
    );
    assert_eq!(regs.mm[0], 0x0000_0001_FFFF_FFFE);
    // Forma 66 (128 bits): dwords pares 0 e 2, dois produtos de
    // 64 bits: [0xFFFFFFFF*2, 3*3] = [0x1_FFFFFFFE, 9].
    let regs = run_seq(
        &[0x66, 0x0F, 0xF4, 0xC1],
        regs_xmm([0xFFFF_FFFF, 2, 3, 4], [2, 0, 3, 0]),
        1,
    );
    assert_eq!(regs.xmm[0], [0xFFFF_FFFE, 0x0000_0001, 9, 0]);
}

#[test]
fn pmovmskb_agora_decodifica() {
    // pmovmskb eax, mm0 (0F D7 C0): o decoder antigo retornava
    // `None` apesar de existir código de execução para `Movmsk`.
    let regs = run_seq(
        &[0x0F, 0xD7, 0xC0],
        regs_mm(0x8080_8080_8080_8080, 0),
        1,
    );
    assert_eq!(regs.eax, 0xFF);
    let regs = run_seq(
        &[0x0F, 0xD7, 0xC0],
        regs_mm(0x01_02_03_04_05_06_07_08, 0),
        1,
    );
    assert_eq!(regs.eax, 0x00);
    // Forma 66 (16 bits, xmm): pmovmskb eax, xmm0 (66 0F D7 C0).
    let regs = run_seq(
        &[0x66, 0x0F, 0xD7, 0xC0],
        regs_xmm([0x80808080, 0x00000000, 0x80808080, 0x00000000], [0; 4]),
        1,
    );
    assert_eq!(regs.eax, 0x0F0F);
}

#[test]
fn psubb_w_d_q_opcodes_corretos() {
    // 0F F8/F9/FA/FB são psubb/w/d/q. (0F E8/E9 são psubsb/psubsw —
    // saturação — e o teste antigo de mmx_ops.rs os usava errado.)
    // psubb: [0x01, 0x02] - [0x02, 0x03] -> [0xFF, 0xFF].
    let regs = run_seq(
        &[0x0F, 0xF8, 0xC1],
        regs_mm(0x0000_0000_0000_0201, 0x0000_0000_0000_0302),
        1,
    );
    assert_eq!(regs.mm[0], 0x0000_0000_0000_FFFF);
    // psubq: 0x10 - 0x20 = 0xFFFFFFFFFFFFFFF0.
    let regs = run_seq(
        &[0x0F, 0xFB, 0xC1],
        regs_mm(0x10, 0x20),
        1,
    );
    assert_eq!(regs.mm[0], 0xFFFF_FFFF_FFFF_FFF0);
    // psubsb (0F E8) satura: [-128] - [1] -> [-128], não -129.
    let regs = run_seq(
        &[0x0F, 0xE8, 0xC1],
        regs_mm(0x80, 0x01),
        1,
    );
    assert_eq!(regs.mm[0], 0x80);
}
