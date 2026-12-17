//! ACHADO-001: NOP multi-byte (`0F 1F`, hint-NOPs `0F 19-1E`) e
//! `LOOP/LOOPE/LOOPNE` (E0-E2).
//!
//! Antes os três caíam em `DecodeError::Unknown` ->
//! `StepResult::Unimplemented` -> `exit(3)` da CLI: qualquer padding
//! de alinhamento de laço de binário MSVC 7+/ICL matava a emulação.

use emu_api::cpu::{CpuBackend, EFlags, Registers, StepResult};
use emu_api::memory::GuestMemory;

fn run(bytes: &[u8], ecx: u32, zf: bool) -> (StepResult, Registers) {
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
        ecx,
        eip: 0x1000,
        ..Registers::default()
    };
    if zf {
        regs.eflags |= EFlags::ZF.bits();
    }
    let mut it = emu_cpu::Interpreter::new();
    let r = it.step(&mut regs, &mut arena).unwrap();
    (r, regs)
}

#[test]
fn nop_longo_0f1f_consome_modrm_e_avanca() {
    // 0F 1F 00 = nop dword [eax]; 0F 1F 44 00 00 = nop [eax+eax+0];
    // 0F 1F 84 00 00 00 00 00 = nop [eax+eax+disp32] (8 bytes).
    for (bytes, len) in [
        (&[0x0F, 0x1F, 0x00][..], 3u32),
        (&[0x0F, 0x1F, 0x44, 0x00, 0x00][..], 5),
        (&[0x0F, 0x1F, 0x84, 0x00, 0, 0, 0, 0][..], 8),
        (&[0x0F, 0x1F, 0xC0][..], 3), // mod=3 (reg)
    ] {
        let (r, regs) = run(bytes, 0, false);
        assert!(matches!(r, StepResult::Continue), "{bytes:02x?}");
        assert_eq!(regs.eip, 0x1000 + len, "{bytes:02x?}");
    }
}

#[test]
fn hint_nops_0f19_a_0f1e_sao_nop() {
    for op in 0x19..=0x1Eu8 {
        let (r, regs) = run(&[0x0F, op, 0x00], 0, false);
        assert!(matches!(r, StepResult::Continue), "0F {op:02x}");
        assert_eq!(regs.eip, 0x1003, "0F {op:02x}");
    }
}

#[test]
fn loop_decrementa_e_salta_ate_zero() {
    // loop -2 (E2 FE): ECX 3 -> 2 e salta de volta p/ 0x1000.
    let (r, regs) = run(&[0xE2, 0xFE], 3, false);
    assert!(matches!(r, StepResult::Continue));
    assert_eq!(regs.ecx, 2);
    assert_eq!(regs.eip, 0x1000);
    // ECX 1 -> 0: não salta.
    let (_, regs) = run(&[0xE2, 0xFE], 1, false);
    assert_eq!(regs.ecx, 0);
    assert_eq!(regs.eip, 0x1002);
    // ECX 0 -> 0xFFFFFFFF: salta (wrap, como no hardware).
    let (_, regs) = run(&[0xE2, 0xFE], 0, false);
    assert_eq!(regs.ecx, 0xFFFF_FFFF);
    assert_eq!(regs.eip, 0x1000);
}

#[test]
fn loope_e_loopne_consultam_zf_sem_tocar_flags() {
    // loope (E1): salta só com ZF=1.
    let (_, regs) = run(&[0xE1, 0xFE], 5, true);
    assert_eq!((regs.ecx, regs.eip), (4, 0x1000));
    let (_, regs) = run(&[0xE1, 0xFE], 5, false);
    assert_eq!((regs.ecx, regs.eip), (4, 0x1002));
    // loopne (E0): salta só com ZF=0.
    let (_, regs) = run(&[0xE0, 0xFE], 5, false);
    assert_eq!((regs.ecx, regs.eip), (4, 0x1000));
    let (_, regs) = run(&[0xE0, 0xFE], 5, true);
    assert_eq!((regs.ecx, regs.eip), (4, 0x1002));
    // Flags intactas.
    assert_ne!(regs.eflags & EFlags::ZF.bits(), 0);
}

#[test]
fn loop_com_prefixo_67_usa_cx_e_preserva_bits_altos() {
    // 67 E2 FE: CX 1 -> 0, sem salto; bits altos de ECX intactos.
    let (_, regs) = run(&[0x67, 0xE2, 0xFE], 0xABCD_0001, false);
    assert_eq!(regs.ecx, 0xABCD_0000);
    assert_eq!(regs.eip, 0x1003);
    // CX 0 -> 0xFFFF: salta.
    let (_, regs) = run(&[0x67, 0xE2, 0xFD], 0xABCD_0000, false);
    assert_eq!(regs.ecx, 0xABCD_FFFF);
    assert_eq!(regs.eip, 0x1000);
}

#[test]
fn jecxz_com_prefixo_67_testa_cx() {
    // 67 E3 10: CX=0 (ECX alto != 0) salta p/ 0x1013; sem 67, ECX!=0
    // e cai p/ 0x1002.
    let (_, regs) = run(&[0x67, 0xE3, 0x10], 0x0001_0000, false);
    assert_eq!(regs.eip, 0x1013);
    let (_, regs) = run(&[0xE3, 0x10], 0x0001_0000, false);
    assert_eq!(regs.eip, 0x1002);
}
