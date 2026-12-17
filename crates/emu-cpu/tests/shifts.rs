//! Flags de `SHL`/`SHR`/`SAR` contra os valores definidos pelo x86.
//!
//! O host (aarch64) não tem oráculo x86 nativo, então estes casos cobrem as
//! regras documentadas: `SHL` usa o **último bit deslocado para fora**
//! (`bit (largura - n)`), `SHR`/`SAR` usam `bit (n-1)`, e a contagem é mascarada
//! em 5 bits pelo hardware.

use emu_api::cpu::{CpuBackend, EFlags, Registers};
use emu_api::memory::GuestMemory;

/// Executa uma instrução e devolve `(eax, CF, OF)`.
fn run(bytes: &[u8], eax: u32, ecx: u32) -> (u32, bool, bool) {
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
        ecx,
        eip: 0x1000,
        ..Registers::default()
    };
    regs.eflags = 0;
    let mut it = emu_cpu::Interpreter::new();
    it.step(&mut regs, &mut arena).unwrap();
    (
        regs.eax,
        regs.eflags & EFlags::CF.bits() != 0,
        regs.eflags & EFlags::OF.bits() != 0,
    )
}

#[test]
fn shl_carry_e_overflow() {
    // shl eax, 1 (D1 E0): 0x80000000 -> 0, CF=1, OF=1.
    assert_eq!(run(&[0xD1, 0xE0], 0x8000_0000, 0), (0, true, true));
    // 0x40000000 -> 0x80000000, CF=0, OF=1.
    assert_eq!(
        run(&[0xD1, 0xE0], 0x4000_0000, 0),
        (0x8000_0000, false, true)
    );
    // 0xC0000000 -> 0x80000000, CF=1, OF=0 (bit de sinal igual).
    assert_eq!(
        run(&[0xD1, 0xE0], 0xC000_0000, 0),
        (0x8000_0000, true, false)
    );
    // shl eax, 31 (C1 E0 1F): 1 -> 0x80000000, CF=0.
    assert_eq!(run(&[0xC1, 0xE0, 0x1F], 1, 0), (0x8000_0000, false, true));
}

#[test]
fn shr_carry() {
    // shr eax, 1 (D1 E8): 1 -> 0, CF=1.
    assert_eq!(run(&[0xD1, 0xE8], 1, 0), (0, true, false));
    // 2 -> 1, CF=0.
    assert_eq!(run(&[0xD1, 0xE8], 2, 0), (1, false, false));
}

#[test]
fn sar_carry() {
    // sar eax, 1 (D1 F8): 0x80000000 -> 0xC0000000, CF=0.
    assert_eq!(
        run(&[0xD1, 0xF8], 0x8000_0000, 0),
        (0xC000_0000, false, false)
    );
    // 0xFFFFFFFF -> 0xFFFFFFFF, CF=1.
    assert_eq!(run(&[0xD1, 0xF8], 0xFFFF_FFFF, 0), (0xFFFF_FFFF, true, false));
}

#[test]
fn shl_count_mascara_5_bits() {
    // shl eax, 32 (C1 E0 20): hardware mascara para 0 -> valor inalterado.
    assert_eq!(
        run(&[0xC1, 0xE0, 0x20], 0x1234_5678, 0),
        (0x1234_5678, false, false)
    );
    // shl eax, 33 == shl eax, 1.
    assert_eq!(run(&[0xC1, 0xE0, 0x21], 0x8000_0000, 0), (0, true, true));
}

#[test]
fn rol_ror_contagem_multiplo_da_largura() {
    // Regressão rodada 2 da Fase 4: cl=32 (cnt = 32 % 32 = 0 com
    // c != 0) panica em `a >> 32` (shift-overflow) e as flags têm
    // que ser preservadas (contagem efetiva 0). Idem cl=64 e imm=32.
    // rol eax,cl (D3 C0) / ror eax,cl (D3 C8) / rol eax,32 (C1 C0 20).
    assert_eq!(run(&[0xD3, 0xC0], 0xDEAD_BEEF, 32).0, 0xDEAD_BEEF);
    assert_eq!(run(&[0xD3, 0xC8], 0xDEAD_BEEF, 32).0, 0xDEAD_BEEF);
    assert_eq!(run(&[0xD3, 0xC0], 0xDEAD_BEEF, 64).0, 0xDEAD_BEEF);
    assert_eq!(run(&[0xC1, 0xC0, 0x20], 0xDEAD_BEEF, 0).0, 0xDEAD_BEEF);
    assert_eq!(run(&[0xC1, 0xC8, 0x20], 0xDEAD_BEEF, 0).0, 0xDEAD_BEEF);
    // Flags preservadas: run() zera eflags; CF/OF continuam 0.
    assert_eq!(run(&[0xD3, 0xC0], 0xDEAD_BEEF, 32), (0xDEAD_BEEF, false, false));
}
