//! ACHADO-001: SSE3 mínimo — hadd/hsub/addsub (ps/pd), movsldup/
//! movshdup/movddup, maskmovq/maskmovdqu — e CPUID anunciando SSE3.
//!
//! Antes: `F2/F3 0F 12/16` devolviam `Ok(None)` no decoder e
//! `0F 7C/7D/D0/F7` não tinham braço — tudo caía em
//! `Unimplemented`/`exit(3)`. O JIT não traduz as variantes novas
//! (`sse_supported` = false): o bloco termina e o interpretador
//! executa, como nas demais instruções raras.

use emu_api::cpu::{CpuBackend, Registers};
use emu_api::memory::GuestMemory;

fn run(
    code: &[u8],
    data: &[(u32, &[u8])],
    mut regs: Registers,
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
    it.step(&mut regs, &mut arena).unwrap();
    (regs, arena)
}

fn xmm_f32(v: [f32; 4]) -> [u32; 4] {
    v.map(|x| x.to_bits())
}
fn xmm_f64(v: [f64; 2]) -> [u32; 4] {
    let a = v[0].to_bits();
    let b = v[1].to_bits();
    [a as u32, (a >> 32) as u32, b as u32, (b >> 32) as u32]
}
fn regs_xmm(x0: [u32; 4], x1: [u32; 4]) -> Registers {
    let mut xmm = [[0u32; 4]; 8];
    xmm[0] = x0;
    xmm[1] = x1;
    Registers {
        xmm,
        ..Registers::default()
    }
}

#[test]
fn haddps_e_hsubps() {
    // haddps xmm0, xmm1 (F2 0F 7C C1)
    let (regs, _) = run(
        &[0xF2, 0x0F, 0x7C, 0xC1],
        &[],
        regs_xmm(
            xmm_f32([1.0, 2.0, 3.0, 4.0]),
            xmm_f32([10.0, 20.0, 30.0, 40.0]),
        ),
    );
    assert_eq!(regs.xmm[0], xmm_f32([3.0, 7.0, 30.0, 70.0]));
    // hsubps xmm0, xmm1 (F2 0F 7D C1)
    let (regs, _) = run(
        &[0xF2, 0x0F, 0x7D, 0xC1],
        &[],
        regs_xmm(
            xmm_f32([1.0, 2.0, 3.0, 4.0]),
            xmm_f32([10.0, 20.0, 30.0, 40.0]),
        ),
    );
    assert_eq!(regs.xmm[0], xmm_f32([-1.0, -1.0, -10.0, -10.0]));
}

#[test]
fn haddpd_hsubpd_e_addsubpd() {
    // haddpd xmm0, xmm1 (66 0F 7C C1)
    let (regs, _) = run(
        &[0x66, 0x0F, 0x7C, 0xC1],
        &[],
        regs_xmm(xmm_f64([1.5, 2.5]), xmm_f64([10.0, 20.0])),
    );
    assert_eq!(regs.xmm[0], xmm_f64([4.0, 30.0]));
    // hsubpd (66 0F 7D C1)
    let (regs, _) = run(
        &[0x66, 0x0F, 0x7D, 0xC1],
        &[],
        regs_xmm(xmm_f64([1.5, 2.5]), xmm_f64([10.0, 20.0])),
    );
    assert_eq!(regs.xmm[0], xmm_f64([-1.0, -10.0]));
    // addsubpd (66 0F D0 C1): [a0-b0, a1+b1]
    let (regs, _) = run(
        &[0x66, 0x0F, 0xD0, 0xC1],
        &[],
        regs_xmm(xmm_f64([1.5, 2.5]), xmm_f64([10.0, 20.0])),
    );
    assert_eq!(regs.xmm[0], xmm_f64([-8.5, 22.5]));
}

#[test]
fn addsubps_alterna_sinais() {
    // addsubps xmm0, xmm1 (F2 0F D0 C1): [a0-b0, a1+b1, a2-b2, a3+b3]
    let (regs, _) = run(
        &[0xF2, 0x0F, 0xD0, 0xC1],
        &[],
        regs_xmm(
            xmm_f32([1.0, 2.0, 3.0, 4.0]),
            xmm_f32([10.0, 20.0, 30.0, 40.0]),
        ),
    );
    assert_eq!(regs.xmm[0], xmm_f32([-9.0, 22.0, -27.0, 44.0]));
}

#[test]
fn movdup_reg_e_mem() {
    let src = xmm_f32([1.0, 2.0, 3.0, 4.0]);
    // movsldup xmm0, xmm1 (F3 0F 12 C1): [s0,s0,s2,s2]
    let (regs, _) = run(&[0xF3, 0x0F, 0x12, 0xC1], &[], regs_xmm([0; 4], src));
    assert_eq!(regs.xmm[0], xmm_f32([1.0, 1.0, 3.0, 3.0]));
    // movshdup xmm0, xmm1 (F3 0F 16 C1): [s1,s1,s3,s3]
    let (regs, _) = run(&[0xF3, 0x0F, 0x16, 0xC1], &[], regs_xmm([0; 4], src));
    assert_eq!(regs.xmm[0], xmm_f32([2.0, 2.0, 4.0, 4.0]));
    // movddup xmm0, xmm1 (F2 0F 12 C1): duplica o qword baixo
    let (regs, _) = run(&[0xF2, 0x0F, 0x12, 0xC1], &[], regs_xmm([0; 4], src));
    assert_eq!(regs.xmm[0], xmm_f32([1.0, 2.0, 1.0, 2.0]));
    // movddup xmm0, [eax] (F2 0F 12 00): lê só m64
    let mut data = Vec::new();
    for v in [5.0f32, 6.0] {
        data.extend_from_slice(&v.to_le_bytes());
    }
    let mut r = regs_xmm([0; 4], [0; 4]);
    r.eax = 0x2000;
    let (regs, _) = run(&[0xF2, 0x0F, 0x12, 0x00], &[(0x2000, &data)], r);
    assert_eq!(regs.xmm[0], xmm_f32([5.0, 6.0, 5.0, 6.0]));
    // haddps xmm0, [eax] (F2 0F 7C 00): fonte de memória
    let mut data = Vec::new();
    for v in [10.0f32, 20.0, 30.0, 40.0] {
        data.extend_from_slice(&v.to_le_bytes());
    }
    let mut r = regs_xmm(xmm_f32([1.0, 2.0, 3.0, 4.0]), [0; 4]);
    r.eax = 0x2000;
    let (regs, _) = run(&[0xF2, 0x0F, 0x7C, 0x00], &[(0x2000, &data)], r);
    assert_eq!(regs.xmm[0], xmm_f32([3.0, 7.0, 30.0, 70.0]));
}

#[test]
fn maskmovdqu_e_maskmovq_escrevem_so_bytes_mascarados() {
    // maskmovdqu xmm0, xmm1 (66 0F F7 C1): [edi] recebe os bytes de
    // xmm0 onde a máscara xmm1 tem MSB setado.
    let mut r = regs_xmm(
        [0x0403_0201, 0x0807_0605, 0x0C0B_0A09, 0x100F_0E0D],
        [0xFF00_FF00, 0x0000_FFFF, 0xFFFF_FFFF, 0x0000_0000],
    );
    r.edi = 0x3000;
    let (_, arena) = run(&[0x66, 0x0F, 0xF7, 0xC1], &[(0x3000, &[0xAA; 16])], r);
    let mut got = [0u8; 16];
    for (i, b) in got.iter_mut().enumerate() {
        *b = arena.read_u8(0x3000 + i as u32).unwrap();
    }
    assert_eq!(
        got,
        [
            0xAA, 0x02, 0xAA, 0x04, // máscara FF00FF00 (LE: 00 FF 00 FF)
            0x05, 0x06, 0xAA, 0xAA, // 0000FFFF (LE: FF FF 00 00)
            0x09, 0x0A, 0x0B, 0x0C, // FFFFFFFF
            0xAA, 0xAA, 0xAA, 0xAA, // 00000000
        ]
    );
    // maskmovq mm0, mm1 (0F F7 C1): 8 bytes.
    let mut r = Registers {
        edi: 0x3000,
        ..Registers::default()
    };
    r.mm[0] = 0x0807_0605_0403_0201;
    r.mm[1] = 0xFF00_FF00_FF00_FF00;
    let (_, arena) = run(&[0x0F, 0xF7, 0xC1], &[(0x3000, &[0xAA; 8])], r);
    let mut got = [0u8; 8];
    for (i, b) in got.iter_mut().enumerate() {
        *b = arena.read_u8(0x3000 + i as u32).unwrap();
    }
    assert_eq!(got, [0xAA, 0x02, 0xAA, 0x04, 0xAA, 0x06, 0xAA, 0x08]);
}

#[test]
fn cpuid_anuncia_sse3() {
    let r = Registers {
        eax: 1,
        ..Registers::default()
    };
    let (regs, _) = run(&[0x0F, 0xA2], &[], r);
    assert_ne!(regs.ecx & 1, 0, "ECX bit 0 (SSE3) deve estar setado");
}
