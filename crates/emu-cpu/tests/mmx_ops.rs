//! Instruções MMX (64 bits, `regs.mm`).
//!
//! Regressão: o Madagascar morria em ~750M–800M com "instrução não
//! implementada [0f, 60, ...]" (`punpcklbw`) depois que o bit MMX foi
//! adicionado ao CPUID + o `movq` MMX real — com MMX anunciado, o jogo
//! toma o path MMX e usa `punpck*`, `movd`, `padd*`, `psub*`, `pxor`,
//! `pand`, `por`, `pmaddwd`, shifts, etc. Sem o prefixo `66` esses
//! opcodes são MMX (64 bits); com `66` são SSE2 (128 bits). Vários
//! deles nem eram decodificados (→ `Unimplemented`) e outros (`pxor`/
//! `pand`/`por`/`pcmpeq`) eram decodificados como SSE 128-bit e
//! operavam no registrador errado (`xmm` em vez de `mm`).
//!
//! Cada teste codifica a instrução e verifica o `mm` resultante (ou a
//! memória / GPR). Valores esperados como arrays de bytes little-endian.

use emu_api::cpu::{CpuBackend, Registers};
use emu_api::memory::GuestMemory;

fn setup(code: &[u8]) -> (emu_mem::GuestArena, emu_cpu::Interpreter, Registers) {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    for base in [0x1000u32, 0x2000, 0x3000] {
        arena
            .map_region(
                base,
                0x1000,
                emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
            )
            .unwrap();
    }
    arena.write(0x1000, code).unwrap();
    let it = emu_cpu::Interpreter::new();
    let regs = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    (arena, it, regs)
}

/// Roda 1 instrução com `mm[i]` inicial e GPRs iniciais; devolve `regs`.
/// GPR: 0=eax, 1=ecx, 2=edx, 3=ebx, 4=esp, 5=ebp, 6=esi, 7=edi.
fn run1(code: &[u8], mm: &[(usize, u64)], gpr: &[(usize, u32)]) -> Registers {
    let (mut arena, mut it, mut regs) = setup(code);
    for (i, v) in mm {
        regs.mm[*i] = *v;
    }
    for (i, v) in gpr {
        match i {
            0 => regs.eax = *v,
            1 => regs.ecx = *v,
            2 => regs.edx = *v,
            3 => regs.ebx = *v,
            4 => regs.esp = *v,
            5 => regs.ebp = *v,
            6 => regs.esi = *v,
            _ => regs.edi = *v,
        }
    }
    it.step(&mut regs, &mut arena).unwrap();
    regs
}

/// ModRM reg-reg (mod=3): dst=`reg`, src=`rm`.
fn modrm(reg: u8, rm: u8) -> u8 {
    0xC0 | (reg << 3) | rm
}

fn b64(b: [u8; 8]) -> u64 {
    u64::from_le_bytes(b)
}

#[test]
fn punpcklbw_intercala_bytes_baixos() {
    // punpcklbw mm0,mm1 (0F 60) — o crash do Madagascar.
    let regs = run1(
        &[0x0f, 0x60, modrm(0, 1)],
        &[
            (0, b64([0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08])),
            (1, b64([0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18])),
        ],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0x01, 0x11, 0x02, 0x12, 0x03, 0x13, 0x04, 0x14]
    );
}

#[test]
fn punpckhbw_intercala_bytes_altos() {
    // punpckhbw mm0,mm1 (0F 68)
    let regs = run1(
        &[0x0f, 0x68, modrm(0, 1)],
        &[
            (0, b64([0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08])),
            (1, b64([0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18])),
        ],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0x05, 0x15, 0x06, 0x16, 0x07, 0x17, 0x08, 0x18]
    );
}

#[test]
fn punpcklwd_e_punpckhwd_intercalam_words() {
    // punpcklwd mm0,mm1 (0F 61): words [1,2,3,4] x [0x11,0x12,0x13,0x14]
    let regs = run1(
        &[0x0f, 0x61, modrm(0, 1)],
        &[
            (0, b64([0x01, 0x00, 0x02, 0x00, 0x03, 0x00, 0x04, 0x00])),
            (1, b64([0x11, 0x00, 0x12, 0x00, 0x13, 0x00, 0x14, 0x00])),
        ],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0x01, 0x00, 0x11, 0x00, 0x02, 0x00, 0x12, 0x00]
    );
    // punpckhwd mm0,mm1 (0F 69)
    let regs = run1(
        &[0x0f, 0x69, modrm(0, 1)],
        &[
            (0, b64([0x01, 0x00, 0x02, 0x00, 0x03, 0x00, 0x04, 0x00])),
            (1, b64([0x11, 0x00, 0x12, 0x00, 0x13, 0x00, 0x14, 0x00])),
        ],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0x03, 0x00, 0x13, 0x00, 0x04, 0x00, 0x14, 0x00]
    );
}

#[test]
fn punpckldq_e_punpckhdq_intercalam_dwords() {
    // punpckldq mm0,mm1 (0F 62)
    let regs = run1(
        &[0x0f, 0x62, modrm(0, 1)],
        &[
            (0, b64([0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00])),
            (1, b64([0x11, 0x00, 0x00, 0x00, 0x12, 0x00, 0x00, 0x00])),
        ],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0x01, 0x00, 0x00, 0x00, 0x11, 0x00, 0x00, 0x00]
    );
    // punpckhdq mm0,mm1 (0F 6A)
    let regs = run1(
        &[0x0f, 0x6a, modrm(0, 1)],
        &[
            (0, b64([0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00])),
            (1, b64([0x11, 0x00, 0x00, 0x00, 0x12, 0x00, 0x00, 0x00])),
        ],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0x02, 0x00, 0x00, 0x00, 0x12, 0x00, 0x00, 0x00]
    );
}

#[test]
fn movd_mmx_carrega_e_grava_32_bits() {
    // movd mm0,eax (0F 6E, mod=3) — eax=0x12345678 -> mm0=0x12345678 (high zero)
    let regs = run1(&[0x0f, 0x6e, modrm(0, 0)], &[(0, 0xFFFF_FFFF_FFFF_FFFF)], &[(0, 0x1234_5678)]);
    assert_eq!(regs.mm[0], 0x1234_5678);
    // movd eax,mm0 (0F 7E, mod=3) — mm0 low -> eax
    let regs = run1(&[0x0f, 0x7e, modrm(0, 0)], &[(0, 0xAABB_CCDD_1122_3344)], &[]);
    assert_eq!(regs.eax, 0x1122_3344);
}

#[test]
fn pxor_pand_por_pandn_mmx() {
    let a = b64([0xFF, 0x0F, 0xF0, 0x00, 0x55, 0xAA, 0x12, 0x34]);
    let b = b64([0x0F, 0xF0, 0xFF, 0x00, 0xAA, 0x55, 0x34, 0x12]);
    // pxor mm0,mm1 (0F EF)
    let regs = run1(&[0x0f, 0xef, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    assert_eq!(regs.mm[0], a ^ b);
    // pand mm0,mm1 (0F DB)
    let regs = run1(&[0x0f, 0xdb, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    assert_eq!(regs.mm[0], a & b);
    // por mm0,mm1 (0F EB)
    let regs = run1(&[0x0f, 0xeb, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    assert_eq!(regs.mm[0], a | b);
    // pandn mm0,mm1 (0F DF): ~a & b
    let regs = run1(&[0x0f, 0xdf, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    assert_eq!(regs.mm[0], !a & b);
}

#[test]
fn pxor_com_66_ainda_e_sse_128_bits() {
    // 66 0F EF xmm0,xmm1 — deve operar no xmm, NÃO no mm.
    let (mut arena, mut it, mut regs) = setup(&[0x66, 0x0f, 0xef, modrm(0, 1)]);
    regs.xmm[0] = [0xFFFF_FFFF, 0, 0, 0];
    regs.xmm[1] = [0x0F0F_0F0F, 0, 0, 0];
    regs.mm[0] = 0xDEAD_BEEF_CAFE_F00D;
    it.step(&mut regs, &mut arena).unwrap();
    assert_eq!(regs.xmm[0], [0xF0F0_F0F0, 0, 0, 0]);
    assert_eq!(regs.mm[0], 0xDEAD_BEEF_CAFE_F00D, "pxor SSE não deve tocar mm");
}

#[test]
fn padd_e_psub_mmx_por_tamanho() {
    let a = b64([0x01, 0x02, 0xFF, 0x7F, 0x00, 0x00, 0x01, 0x00]);
    let b = b64([0x02, 0x03, 0x01, 0x01, 0x00, 0x00, 0xFF, 0xFF]);
    // paddb mm0,mm1 (0F FC): bytes com wrap
    let regs = run1(&[0x0f, 0xfc, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0x03, 0x05, 0x00, 0x80, 0x00, 0x00, 0x00, 0xFF]
    );
    // paddw mm0,mm1 (0F FD): words [0x0201+0x0302=0x0503, 0x7FFF+0x0101=0x8100, 0, 0x0001+0xFFFF=0]
    let regs = run1(&[0x0f, 0xfd, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0x03, 0x05, 0x00, 0x81, 0x00, 0x00, 0x00, 0x00]
    );
    // paddd mm0,mm1 (0F FE): dwords
    let regs = run1(&[0x0f, 0xfe, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    assert_eq!(regs.mm[0], a.wrapping_add(b));
    // paddq mm0,mm1 (0F D4): qword
    let regs = run1(&[0x0f, 0xd4, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    assert_eq!(regs.mm[0], a.wrapping_add(b));
    // psubb mm0,mm1 (0F F8): bytes com wrap (0x01-0x02=0xFF).
    // (O teste anterior usava 0F E8 — que é `psubsb`, saturação —
    // e passava só porque o decoder também estava errado.)
    let regs = run1(&[0x0f, 0xf8, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0xFF, 0xFF, 0xFE, 0x7E, 0x00, 0x00, 0x02, 0x01]
    );
    // psubw mm0,mm1 (0F F9)
    let regs = run1(&[0x0f, 0xf9, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    assert_eq!(regs.mm[0], {
        let mut out = [0u8; 8];
        let ab = a.to_le_bytes();
        let bb = b.to_le_bytes();
        for i in 0..4 {
            let w = u16::from_le_bytes([ab[2 * i], ab[2 * i + 1]])
                .wrapping_sub(u16::from_le_bytes([bb[2 * i], bb[2 * i + 1]]));
            out[2 * i..2 * i + 2].copy_from_slice(&w.to_le_bytes());
        }
        u64::from_le_bytes(out)
    });
    // psubd mm0,mm1 (0F FA)
    let regs = run1(&[0x0f, 0xfa, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    assert_eq!(regs.mm[0], a.wrapping_sub(b));
    // psubq mm0,mm1 (0F FB): qword
    let regs = run1(&[0x0f, 0xfb, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    assert_eq!(regs.mm[0], a.wrapping_sub(b));
}

#[test]
fn pcmpeq_e_pcmpgt_mmx() {
    let a = b64([0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08]);
    let b = b64([0x01, 0xFF, 0x03, 0x00, 0x05, 0x06, 0x00, 0x08]);
    // pcmpeqb mm0,mm1 (0F 74)
    let regs = run1(&[0x0f, 0x74, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0xFF, 0x00, 0xFF, 0x00, 0xFF, 0xFF, 0x00, 0xFF]
    );
    // pcmpeqw mm0,mm1 (0F 75): words [0x0201,0x0403,0x0605,0x0807] vs [0xFF01,0x0003,0x0605,0x0800]
    let regs = run1(&[0x0f, 0x75, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00]
    );
    // pcmpgtb mm0,mm1 (0F 64): com sinal (0x02>0xFF? não, 0xFF=-1)
    let regs = run1(&[0x0f, 0x64, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0x00, 0xFF, 0x00, 0xFF, 0x00, 0x00, 0xFF, 0x00]
    );
    // pcmpgtd mm0,mm1 (0F 66): dword0 0x04030201 > 0x0003FF01 (true);
    // dword1 0x08070605 == 0x08070605 (false).
    let regs = run1(
        &[0x0f, 0x66, modrm(0, 1)],
        &[
            (0, a),
            (1, b64([0x01, 0xFF, 0x03, 0x00, 0x05, 0x06, 0x07, 0x08])),
        ],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00]
    );
}

#[test]
fn pack_mmx_com_saturacao() {
    // packsswb mm0,mm1 (0F 63): words [300, -300, 100, -100] x [200, -200, 50, -50]
    // -> bytes [127, -128, 100, -100, 127, -128, 50, -50]
    let a = {
        let w = [300i16, -300i16, 100i16, -100i16];
        let mut b = [0u8; 8];
        for i in 0..4 {
            b[2 * i..2 * i + 2].copy_from_slice(&w[i].to_le_bytes());
        }
        u64::from_le_bytes(b)
    };
    let b = {
        let w = [200i16, -200i16, 50i16, -50i16];
        let mut by = [0u8; 8];
        for i in 0..4 {
            by[2 * i..2 * i + 2].copy_from_slice(&w[i].to_le_bytes());
        }
        u64::from_le_bytes(by)
    };
    let regs = run1(&[0x0f, 0x63, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [127, 0x80, 100, 0x9C, 127, 0x80, 50, 0xCE]
    );
    // packuswb mm0,mm1 (0F 67): words [300, -5, 100, 0] x [200, 255, 50, 256]
    // -> bytes [255, 0, 100, 0, 200, 255, 50, 255]
    let a2 = {
        let w = [300i16, -5i16, 100i16, 0i16];
        let mut by = [0u8; 8];
        for i in 0..4 {
            by[2 * i..2 * i + 2].copy_from_slice(&w[i].to_le_bytes());
        }
        u64::from_le_bytes(by)
    };
    let b2 = {
        let w = [200i16, 255i16, 50i16, 256i16];
        let mut by = [0u8; 8];
        for i in 0..4 {
            by[2 * i..2 * i + 2].copy_from_slice(&w[i].to_le_bytes());
        }
        u64::from_le_bytes(by)
    };
    let regs = run1(&[0x0f, 0x67, modrm(0, 1)], &[(0, a2), (1, b2)], &[]);
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [255, 0, 100, 0, 200, 255, 50, 255]
    );
    // packssdw mm0,mm1 (0F 6B): dwords [70000, -70000] x [40000, -40000]
    // -> words [32767, -32768, 32767, -32768]
    let regs = run1(
        &[0x0f, 0x6b, modrm(0, 1)],
        &[(0, 0xFFFEEE90_00011170), (1, 0xFFFF63C0_00009C40)],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0xFF, 0x7F, 0x00, 0x80, 0xFF, 0x7F, 0x00, 0x80]
    );
}

#[test]
fn psat_mmx_satura() {
    // paddusb mm0,mm1 (0F DC): bytes [200, 100, 0, 255] + [100, 200, 0, 1] -> [255, 255, 0, 255]
    let regs = run1(
        &[0x0f, 0xdc, modrm(0, 1)],
        &[
            (0, b64([200, 100, 0, 255, 0, 0, 0, 0])),
            (1, b64([100, 200, 0, 1, 0, 0, 0, 0])),
        ],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [255, 255, 0, 255, 0, 0, 0, 0]
    );
    // psubusb mm0,mm1 (0F D8): [100, 0, 50, 0] - [200, 10, 60, 0] -> [0, 0, 0, 0]
    let regs = run1(
        &[0x0f, 0xd8, modrm(0, 1)],
        &[
            (0, b64([100, 0, 50, 0, 0, 0, 0, 0])),
            (1, b64([200, 10, 60, 0, 0, 0, 0, 0])),
        ],
        &[],
    );
    assert_eq!(regs.mm[0].to_le_bytes(), [0, 0, 0, 0, 0, 0, 0, 0]);
    // paddsb mm0,mm1 (0F EC): [100, -100, 127, -128] + [50, -50, 1, -1] -> [127, -128, 127, -128]
    // (O teste anterior usava 0F E0 — que é `pavgb` — e passava só
    // porque o decoder também estava errado.)
    let regs = run1(
        &[0x0f, 0xec, modrm(0, 1)],
        &[
            (0, b64([100, 0x9C, 127, 0x80, 0, 0, 0, 0])),
            (1, b64([50, 0xCE, 1, 0xFF, 0, 0, 0, 0])),
        ],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [127, 0x80, 127, 0x80, 0, 0, 0, 0]
    );
    // paddsw mm0,mm1 (0F ED): words [1000, -1000, 32767, -32768] +
    // [1000, -1000, 1, -1] -> [2000, -2000, 32767, -32768] (satura).
    let regs = run1(
        &[0x0f, 0xed, modrm(0, 1)],
        &[
            (0, b64([0xE8, 0x03, 0x18, 0xFC, 0xFF, 0x7F, 0x00, 0x80])),
            (1, b64([0xE8, 0x03, 0x18, 0xFC, 0x01, 0x00, 0xFF, 0xFF])),
        ],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0xD0, 0x07, 0x30, 0xF8, 0xFF, 0x7F, 0x00, 0x80]
    );
    // psubsb mm0,mm1 (0F E8): [100, -100, 127, -128] - [50, -50, 1, -1]
    // -> [50, -50, 126, -127].
    let regs = run1(
        &[0x0f, 0xe8, modrm(0, 1)],
        &[
            (0, b64([100, 0x9C, 127, 0x80, 0, 0, 0, 0])),
            (1, b64([50, 0xCE, 1, 0xFF, 0, 0, 0, 0])),
        ],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [50, 0xCE, 126, 0x81, 0, 0, 0, 0]
    );
    // psubsw mm0,mm1 (0F E9): words [1000, -1000, 32767, -32768] -
    // [2000, -2000, 1, -1] -> [-1000, 1000, 32766, -32767].
    let regs = run1(
        &[0x0f, 0xe9, modrm(0, 1)],
        &[
            (0, b64([0xE8, 0x03, 0x18, 0xFC, 0xFF, 0x7F, 0x00, 0x80])),
            (1, b64([0xD0, 0x07, 0x30, 0xF8, 0x01, 0x00, 0xFF, 0xFF])),
        ],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0x18, 0xFC, 0xE8, 0x03, 0xFE, 0x7F, 0x01, 0x80]
    );
}

#[test]
fn pmul_mmx() {
    // pmullw mm0,mm1 (0F D5): words [3, -2, 1000, 0] * [4, 5, 1000, 7]
    // -> low16 [12, -10, 1000000&0xFFFF=16960, 0]
    let a = {
        let w = [3i16, -2i16, 1000i16, 0i16];
        let mut by = [0u8; 8];
        for i in 0..4 {
            by[2 * i..2 * i + 2].copy_from_slice(&w[i].to_le_bytes());
        }
        u64::from_le_bytes(by)
    };
    let b = {
        let w = [4i16, 5i16, 1000i16, 7i16];
        let mut by = [0u8; 8];
        for i in 0..4 {
            by[2 * i..2 * i + 2].copy_from_slice(&w[i].to_le_bytes());
        }
        u64::from_le_bytes(by)
    };
    let regs = run1(&[0x0f, 0xd5, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    let got = regs.mm[0].to_le_bytes();
    let w0 = u16::from_le_bytes([got[0], got[1]]) as i16;
    let w1 = u16::from_le_bytes([got[2], got[3]]) as i16;
    let w2 = u16::from_le_bytes([got[4], got[5]]) as i16;
    assert_eq!((w0, w1, w2), (12, -10, 16960));
    // pmulhw mm0,mm1 (0F E5): high16 de 1000*1000=1000000 -> 1000000>>16=15
    let regs = run1(&[0x0f, 0xe5, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    let got = regs.mm[0].to_le_bytes();
    let w2 = u16::from_le_bytes([got[4], got[5]]) as i16;
    assert_eq!(w2, 15);
    // pmaddwd mm0,mm1 (0F F5): [3*4 + (-2)*5, 1000*1000 + 0*7] = [2, 1000000]
    let regs = run1(&[0x0f, 0xf5, modrm(0, 1)], &[(0, a), (1, b)], &[]);
    assert_eq!(regs.mm[0], 0x000F_4240_0000_0002);
}

#[test]
fn pminmax_e_psadbw_mmx() {
    // pminub mm0,mm1 (0F DA)
    let regs = run1(
        &[0x0f, 0xda, modrm(0, 1)],
        &[
            (0, b64([10, 200, 30, 40, 0, 0, 0, 0])),
            (1, b64([20, 100, 30, 10, 0, 0, 0, 0])),
        ],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [10, 100, 30, 10, 0, 0, 0, 0]
    );
    // pmaxub mm0,mm1 (0F DE)
    let regs = run1(
        &[0x0f, 0xde, modrm(0, 1)],
        &[
            (0, b64([10, 200, 30, 40, 0, 0, 0, 0])),
            (1, b64([20, 100, 30, 10, 0, 0, 0, 0])),
        ],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [20, 200, 30, 40, 0, 0, 0, 0]
    );
    // psadbw mm0,mm1 (0F F6): |10-20|+|200-100|+|30-30|+|40-10| = 10+100+0+30 = 140
    let regs = run1(
        &[0x0f, 0xf6, modrm(0, 1)],
        &[
            (0, b64([10, 200, 30, 40, 0, 0, 0, 0])),
            (1, b64([20, 100, 30, 10, 0, 0, 0, 0])),
        ],
        &[],
    );
    assert_eq!(regs.mm[0], 140);
}

#[test]
fn pshift_mmx_imediato() {
    // psrlw mm0,4 (0F 71 /2, imm=4): words [0x1234, 0x00F0] >> 4 = [0x0123, 0x000F]
    let regs = run1(
        &[0x0f, 0x71, 0xD0, 4],
        &[(0, b64([0x34, 0x12, 0xF0, 0x00, 0, 0, 0, 0]))],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0x23, 0x01, 0x0F, 0x00, 0, 0, 0, 0]
    );
    // psllw mm0,4 (0F 71 /6, imm=4): words [0x1234, 0x000F] << 4 = [0x2340, 0x00F0]
    let regs = run1(
        &[0x0f, 0x71, 0xF0, 4],
        &[(0, b64([0x34, 0x12, 0x0F, 0x00, 0, 0, 0, 0]))],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0x40, 0x23, 0xF0, 0x00, 0, 0, 0, 0]
    );
    // psraw mm0,4 (0F 71 /4, imm=4): words [0x8000, 0x7FFF] >> 4 aritmético = [0xF800, 0x07FF]
    let regs = run1(
        &[0x0f, 0x71, 0xE0, 4],
        &[(0, b64([0x00, 0x80, 0xFF, 0x7F, 0, 0, 0, 0]))],
        &[],
    );
    assert_eq!(
        regs.mm[0].to_le_bytes(),
        [0x00, 0xF8, 0xFF, 0x07, 0, 0, 0, 0]
    );
    // psrlq mm0,8 (0F 73 /2, imm=8): qword >> 8
    let regs = run1(&[0x0f, 0x73, 0xD0, 8], &[(0, 0x1122_3344_5566_7788)], &[]);
    assert_eq!(regs.mm[0], 0x0011_2233_4455_6677);
    // psllq mm0,8 (0F 73 /6, imm=8)
    let regs = run1(&[0x0f, 0x73, 0xF0, 8], &[(0, 0x1122_3344_5566_7788)], &[]);
    assert_eq!(regs.mm[0], 0x2233_4455_6677_8800);
    // psrlq com count >= 64 -> 0
    let regs = run1(&[0x0f, 0x73, 0xD0, 64], &[(0, 0x1122_3344_5566_7788)], &[]);
    assert_eq!(regs.mm[0], 0);
}
