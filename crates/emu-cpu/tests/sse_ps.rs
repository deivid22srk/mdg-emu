//! SSE packed-single (`movss`/`shufps`/`addps`/`mulps`/`movhlps`) contra o x86 real.
//!
//! Regressão do Antz Extreme Racing: o jogo usa SSE para transformar vértices
//! (RenderWare, ex.: `0x4c1ce0` — `movss` + `shufps $0x0` para espalhar cada
//! componente do vetor, `movaps` + `mulps` pelas linhas da matriz, `addps`,
//! e o idiom `shufps $0xe5` + `movhlps` para guardar o vetor 3D). Sem essas
//! instruções o decodificador abortava com "instrução não implementada"
//! (`0f c6 c0 00 f3 0f 10 48 04...`) logo após o jogo sair de "Press any button"
//! e entrar na cena 3D. O JIT não traduz `Insn::Sse` (`supported()` retorna
//! false) e devolve o bloco ao interpretador — basta o interpretador cobrir.

use emu_api::cpu::{CpuBackend, Registers};
use emu_api::memory::GuestMemory;

fn f32bits(v: f32) -> u32 {
    v.to_bits()
}

/// Executa `code` (a partir de 0x1000) com os registradores dados e devolve
/// os registradores finais. `data` é uma lista de `(addr, bytes)` escritos
/// antes da execução.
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
        it.step(&mut regs, &mut arena).unwrap();
    }
    (regs, arena)
}

fn regs_with(xmm: [[u32; 4]; 8], eax: u32, ecx: u32, edx: u32) -> Registers {
    Registers {
        xmm,
        eax,
        ecx,
        edx,
        ..Registers::default()
    }
}

#[test]
fn movss_mem_load_zera_lanes_altas() {
    // movss xmm0, [eax] (F3 0F 10 00): lane 0 = m32, lanes 1..3 = 0.
    let code = [0xF3, 0x0F, 0x10, 0x00];
    let v = 2.5f32.to_le_bytes();
    let (regs, _) = run_seq(
        &code,
        &[(0x2000, &v)],
        regs_with(
            [
                [0xDEAD_BEEF; 4],
                [0; 4],
                [0; 4],
                [0; 4],
                [0; 4],
                [0; 4],
                [0; 4],
                [0; 4],
            ],
            0x2000,
            0,
            0,
        ),
        1,
    );
    assert_eq!(regs.xmm[0], [f32bits(2.5), 0, 0, 0]);
}

#[test]
fn movss_reg_preserva_lanes_altas() {
    // movss xmm0, xmm1 (F3 0F 10 C1): só a lane 0 de xmm0 muda.
    let code = [0xF3, 0x0F, 0x10, 0xC1];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            [
                [f32bits(1.0), f32bits(2.0), f32bits(3.0), f32bits(4.0)],
                [f32bits(9.0), 0, 0, 0],
                [0; 4],
                [0; 4],
                [0; 4],
                [0; 4],
                [0; 4],
                [0; 4],
            ],
            0,
            0,
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [f32bits(9.0), f32bits(2.0), f32bits(3.0), f32bits(4.0)]
    );
}

#[test]
fn movss_store_escreve_lane0() {
    // movss [eax], xmm2 (F3 0F 11 10): m32 = xmm2[0].
    let code = [0xF3, 0x0F, 0x11, 0x10];
    let (_, arena) = run_seq(
        &code,
        &[],
        regs_with(
            [
                [0; 4],
                [0; 4],
                [f32bits(7.5), f32bits(8.5), f32bits(9.5), f32bits(10.5)],
                [0; 4],
                [0; 4],
                [0; 4],
                [0; 4],
                [0; 4],
            ],
            0x2000,
            0,
            0,
        ),
        1,
    );
    assert_eq!(arena.read_u32(0x2000).unwrap(), f32bits(7.5));
    // Nada além dos 4 bytes foi tocado.
    assert_eq!(arena.read_u32(0x2004).unwrap(), 0);
}

#[test]
fn shufps_broadcast_e_padrao_e5() {
    // shufps xmm0, xmm0, 0 (0F C6 C0 00): espalha a lane 0.
    // shufps xmm2, xmm2, 0xe5 (0F C6 D2 E5): imm=11 10 01 01 ->
    // (a[1], a[1], b[2], b[3]) = (2.0, 2.0, 3.0, 4.0).
    let code = [0x0F, 0xC6, 0xC0, 0x00, 0x0F, 0xC6, 0xD2, 0xE5];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            [
                [f32bits(3.0), f32bits(1.0), f32bits(2.0), f32bits(4.0)],
                [0; 4],
                [f32bits(1.0), f32bits(2.0), f32bits(3.0), f32bits(4.0)],
                [0; 4],
                [0; 4],
                [0; 4],
                [0; 4],
                [0; 4],
            ],
            0,
            0,
            0,
        ),
        2,
    );
    assert_eq!(regs.xmm[0], [f32bits(3.0); 4]);
    assert_eq!(
        regs.xmm[2],
        [f32bits(2.0), f32bits(2.0), f32bits(3.0), f32bits(4.0)]
    );
}

#[test]
fn addps_mulps_basicos() {
    // mulps xmm0, xmm3 (0F 59 C3); addps xmm1, xmm0 (0F 58 C8).
    let code = [0x0F, 0x59, 0xC3, 0x0F, 0x58, 0xC8];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            [
                [f32bits(2.0); 4],
                [f32bits(10.0), f32bits(20.0), f32bits(30.0), f32bits(40.0)],
                [0; 4],
                [f32bits(3.0); 4],
                [0; 4],
                [0; 4],
                [0; 4],
                [0; 4],
            ],
            0,
            0,
            0,
        ),
        2,
    );
    assert_eq!(regs.xmm[0], [f32bits(6.0); 4]);
    assert_eq!(
        regs.xmm[1],
        [f32bits(16.0), f32bits(26.0), f32bits(36.0), f32bits(46.0)]
    );
}

#[test]
fn movhlps_pega_lanes_altas() {
    // movhlps xmm0, xmm2 (0F 12 C2): xmm0[0..1] = xmm2[2..3].
    let code = [0x0F, 0x12, 0xC2];
    let (regs, _) = run_seq(
        &code,
        &[],
        regs_with(
            [
                [f32bits(1.0), f32bits(2.0), f32bits(3.0), f32bits(4.0)],
                [0; 4],
                [f32bits(5.0), f32bits(6.0), f32bits(7.0), f32bits(8.0)],
                [0; 4],
                [0; 4],
                [0; 4],
                [0; 4],
                [0; 4],
            ],
            0,
            0,
            0,
        ),
        1,
    );
    assert_eq!(
        regs.xmm[0],
        [f32bits(7.0), f32bits(8.0), f32bits(3.0), f32bits(4.0)]
    );
}

#[test]
fn transformacao_vertice_0x4c1ce0_com_matriz_identidade() {
    // Reproduz o núcleo de 0x4c1ce0: vec (1,2,3) * identidade = (1,2,3).
    // eax = vec, ecx = matriz 4x4, edx = saída.
    let mut mat = Vec::new();
    for row in 0..4 {
        for col in 0..4 {
            mat.extend_from_slice(&(if row == col { 1.0f32 } else { 0.0f32 }).to_le_bytes());
        }
    }
    let mut vec = Vec::new();
    for v in [1.0f32, 2.0, 3.0] {
        vec.extend_from_slice(&v.to_le_bytes());
    }
    let code: &[u8] = &[
        0xF3, 0x0F, 0x10, 0x00, // movss xmm0, [eax]
        0x0F, 0xC6, 0xC0, 0x00, // shufps xmm0, xmm0, 0
        0xF3, 0x0F, 0x10, 0x48, 0x04, // movss xmm1, [eax+4]
        0x0F, 0xC6, 0xC9, 0x00, // shufps xmm1, xmm1, 0
        0xF3, 0x0F, 0x10, 0x50, 0x08, // movss xmm2, [eax+8]
        0x0F, 0xC6, 0xD2, 0x00, // shufps xmm2, xmm2, 0
        0x0F, 0x28, 0x19, // movaps xmm3, [ecx]
        0x0F, 0x28, 0x61, 0x10, // movaps xmm4, [ecx+16]
        0x0F, 0x28, 0x69, 0x20, // movaps xmm5, [ecx+32]
        0x0F, 0x28, 0x71, 0x30, // movaps xmm6, [ecx+48]
        0x0F, 0x59, 0xC3, // mulps xmm0, xmm3
        0x0F, 0x59, 0xCC, // mulps xmm1, xmm4
        0x0F, 0x59, 0xD5, // mulps xmm2, xmm5
        0x0F, 0x58, 0xC8, // addps xmm1, xmm0
        0x0F, 0x58, 0xD6, // addps xmm2, xmm6
        0x0F, 0x58, 0xD1, // addps xmm2, xmm1
        0xF3, 0x0F, 0x11, 0x12, // movss [edx], xmm2
        0x0F, 0xC6, 0xD2, 0xE5, // shufps xmm2, xmm2, 0xe5
        0xF3, 0x0F, 0x11, 0x52, 0x04, // movss [edx+4], xmm2
        0x0F, 0x12, 0xC2, // movhlps xmm0, xmm2
        0xF3, 0x0F, 0x11, 0x42, 0x08, // movss [edx+8], xmm0
    ];
    let (regs, arena) = run_seq(
        code,
        &[(0x2000, &vec), (0x3000, &mat)],
        regs_with([[0; 4]; 8], 0x2000, 0x3000, 0x4000),
        21,
    );
    assert_eq!(arena.read_u32(0x4000).unwrap(), f32bits(1.0));
    assert_eq!(arena.read_u32(0x4004).unwrap(), f32bits(2.0));
    assert_eq!(arena.read_u32(0x4008).unwrap(), f32bits(3.0));
    let _ = regs;
}
