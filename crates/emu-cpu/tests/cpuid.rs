//! CPUID: folha 1 deve anunciar MMX (EDX bit 23).
//!
//! O Batman: Vengeance testa MMX via CPUID em SNDDsoundDLL (0x10037a50:
//! `cpuid` com eax=1, `test $0x800000,%edx`) e recusa iniciar o som sem
//! ele — sem o bit, `SND_fn_iInitSound` retorna 2 antes de resolver os
//! ponteiros `_dbgSND_fn_*` e o jogo depois pula para um ponteiro NULL.
//! Um CPU real com SSE sempre tem MMX; o emulador anunciava SSE/SSE2
//! sem MMX.

use emu_api::cpu::{CpuBackend, Registers};
use emu_api::memory::GuestMemory;

fn run_cpuid(leaf: u32) -> Registers {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    // cpuid = 0F A2
    arena.write(0x1000, &[0x0f, 0xa2]).unwrap();
    let mut it = emu_cpu::Interpreter::new();
    let mut regs = Registers {
        eip: 0x1000,
        eax: leaf,
        ..Registers::default()
    };
    it.step(&mut regs, &mut arena).unwrap();
    regs
}

#[test]
fn cpuid_folha1_anuncia_mmx() {
    let regs = run_cpuid(1);
    // EDX bit 23 = MMX; bits 25/26 = SSE/SSE2; bit 15 = CMOV; bit 4 = TSC.
    assert_ne!(
        regs.edx & (1 << 23),
        0,
        "MMX (EDX bit 23) deve estar setado"
    );
    assert_ne!(
        regs.edx & (1 << 25),
        0,
        "SSE (EDX bit 25) deve estar setado"
    );
    assert_ne!(
        regs.edx & (1 << 26),
        0,
        "SSE2 (EDX bit 26) deve estar setado"
    );
    assert_ne!(
        regs.edx & (1 << 15),
        0,
        "CMOV (EDX bit 15) deve estar setado"
    );
    assert_ne!(regs.edx & (1 << 4), 0, "TSC (EDX bit 4) deve estar setado");
}

#[test]
fn cpuid_folha0_devolve_genuineintel() {
    let regs = run_cpuid(0);
    assert_eq!(regs.eax, 1);
    assert_eq!(regs.ebx, u32::from_le_bytes(*b"Genu"));
    assert_eq!(regs.ecx, u32::from_le_bytes(*b"ineI"));
    assert_eq!(regs.edx, u32::from_le_bytes(*b"ntel"));
}
