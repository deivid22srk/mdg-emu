//! `MUL`/`IMUL` de 1 operando com tamanho 8/16 bits contra o x86 real.
//!
//! Regressão do Antz Extreme Racing: `imul %dl` (F6 EA) zerava EDX porque
//! o interpretador sempre executava a forma 32 bits (EDX:EAX = EAX * src).
//! No x86, a forma 8 bits só escreve AX (AL * r/m8, com sinal) e deixa EDX
//! intocado; a forma 16 bits escreve DX:AX. O libpng do jogo depende disso
//! para calcular `bits_per_pixel` no parse do IHDR — com EDX zerado, a
//! profundidade de bits chegava 0 em `png_set_IHDR` e o jogo abortava o
//! carregamento da fonte ("Invalid bit depth in IHDR").

use emu_api::cpu::{CpuBackend, EFlags, Registers};
use emu_api::memory::GuestMemory;

/// Executa uma instrução e devolve `(eax, edx, CF, OF)`.
fn run(bytes: &[u8], eax: u32, edx: u32) -> (u32, u32, bool, bool) {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena.write(0x1000, bytes).unwrap();
    let mut regs = Registers {
        eax,
        edx,
        eip: 0x1000,
        ..Registers::default()
    };
    regs.eflags = 0;
    let mut it = emu_cpu::Interpreter::new();
    it.step(&mut regs, &mut arena).unwrap();
    (
        regs.eax,
        regs.edx,
        regs.eflags & EFlags::CF.bits() != 0,
        regs.eflags & EFlags::OF.bits() != 0,
    )
}

#[test]
fn imul_r8_nao_toca_edx() {
    // imul %dl (F6 EA): o caso do Antz (AL=4 canais, DL=8 bit depth).
    // AX = 4*8 = 32; EDX intocado; bits altos de EAX preservados.
    assert_eq!(
        run(&[0xF6, 0xEA], 0xABCD_0004, 0x1234_5608),
        (0xABCD_0020, 0x1234_5608, false, false)
    );
    // Produto negativo que cabe em 8 bits: AL=-2, DL=3 -> AX=-6.
    assert_eq!(
        run(&[0xF6, 0xEA], 0xFFFF_FFFE, 0x0000_0003),
        (0xFFFF_FFFA, 0x0000_0003, false, false)
    );
    // Produto que não cabe em 8 bits: AL=100, DL=2 -> AX=200, CF=OF=1.
    assert_eq!(
        run(&[0xF6, 0xEA], 0x0000_0064, 0x0000_0002),
        (0x0000_00C8, 0x0000_0002, true, true)
    );
}

#[test]
fn imul_r16_escreve_dx_ax() {
    // imul %dx (66 F7 EA): DX:AX = AX * DX; bits altos de EDX preservados.
    // AX=0x1234, DX=2 -> 0x2468, DX=0.
    assert_eq!(
        run(&[0x66, 0xF7, 0xEA], 0x0000_1234, 0xABCD_0002),
        (0x0000_2468, 0xABCD_0000, false, false)
    );
    // Produto que não cabe em 16 bits: AX=0x4000, DX=4 -> 0x10000, CF=OF=1.
    assert_eq!(
        run(&[0x66, 0xF7, 0xEA], 0x0000_4000, 0x0000_0004),
        (0x0000_0000, 0x0000_0001, true, true)
    );
}

#[test]
fn imul_r32_forma_32_bits_intacta() {
    // imul %edx (F7 EA): EDX:EAX = EAX * EDX (forma 32 bits, como antes).
    assert_eq!(
        run(&[0xF7, 0xEA], 0x0000_0003, 0x0000_0004),
        (0x0000_000C, 0x0000_0000, false, false)
    );
    // 0x10000 * 0x10000 = 0x1_0000_0000 -> EAX=0, EDX=1, CF=OF=1.
    assert_eq!(
        run(&[0xF7, 0xEA], 0x0001_0000, 0x0001_0000),
        (0x0000_0000, 0x0000_0001, true, true)
    );
}

#[test]
fn mul_r8_escreve_ax_inteiro() {
    // mul %dl (F6 E2): AX = AL * DL (sem sinal); AH recebe o byte alto.
    // AL=0xFF, DL=0xFF -> AX=0xFE01, CF=OF=1.
    assert_eq!(
        run(&[0xF6, 0xE2], 0xABCD_00FF, 0x0000_00FF),
        (0xABCD_FE01, 0x0000_00FF, true, true)
    );
    // AL=4, DL=8 -> AX=32, CF=OF=0.
    assert_eq!(
        run(&[0xF6, 0xE2], 0x0000_0004, 0x0000_0008),
        (0x0000_0020, 0x0000_0008, false, false)
    );
}

#[test]
fn mul_r16_escreve_dx_ax() {
    // mul %dx (66 F7 E2): DX:AX = AX * DX (sem sinal).
    // AX=0xFFFF, DX=2 -> 0x1FFFE, DX=1.
    assert_eq!(
        run(&[0x66, 0xF7, 0xE2], 0x0000_FFFF, 0x0000_0002),
        (0x0000_FFFE, 0x0000_0001, true, true)
    );
}
