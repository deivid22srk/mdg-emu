//! `fcom`/`fcomp` com **memória**: a comparação é `cmp(ST0, mem)` — o `ST(0)`
//! é o primeiro termo. O código anterior computava `cmp(mem, ST0)`, invertendo
//! C0/C3, o que fazia o laço temporal do Madagascar (`0x57402d`) girar para
//! sempre.

use emu_api::cpu::{CpuBackend, Registers};
use emu_api::memory::GuestMemory;

/// Roda `fcomps dword [0x2000]` e devolve os bits C0/C2/C3 do status word.
fn cc(st0: f32, memval: f32) -> (bool, bool, bool) {
    // `fcomps dword [0x2000]` = D8 1D 00 20 00 00
    let bytes = [0xD8u8, 0x1D, 0x00, 0x20, 0x00, 0x00];
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena.write(0x1000, &bytes).unwrap();
    arena.write(0x2000, &memval.to_le_bytes()).unwrap();

    let mut it = emu_cpu::Interpreter::new();
    it.fpu.push(st0 as f64);
    let mut regs = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    it.step(&mut regs, &mut arena).unwrap();
    let s = it.fpu.status;
    (
        s & emu_cpu::x87::C0 != 0,
        s & emu_cpu::x87::C2 != 0,
        s & emu_cpu::x87::C3 != 0,
    )
}

#[test]
fn fcomps_m32_compara_st0_com_memoria() {
    // st0=3, mem=0: cmp(3, 0) => Greater => C0=0, C3=0.
    assert_eq!(cc(3.0, 0.0), (false, false, false), "st0>mem");
    // st0=3, mem=5: cmp(3, 5) => Less => C0=1, C3=0.
    assert_eq!(cc(3.0, 5.0), (true, false, false), "st0<mem");
    // st0=3, mem=3: Equal => C3=1, C0=0.
    assert_eq!(cc(3.0, 3.0), (false, false, true), "st0==mem");
}

/// `fnstsw ax` (`DF E0`) precisa gravar o status word em AH — o laço temporal
/// do Madagascar em `0x574039` depende disso (`testb $0x5, %ah`).
#[test]
fn fnstsw_ax_grava_status_em_ah() {
    let bytes = [0xDFu8, 0xE0]; // fnstsw ax
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena.write(0x1000, &bytes).unwrap();
    let mut it = emu_cpu::Interpreter::new();
    // Coloca um valor conhecido no status (C0=1, C3=0) via comparação.
    it.fpu.push(0.0);
    it.fpu.push(1.0);
    it.fpu.compare(1); // cmp(1, 0) => Greater => C0=0,C3=0 (só para ter status)
    let st = it.fpu.status;
    let mut regs = Registers {
        eax: 0x2220_f940,
        eip: 0x1000,
        ..Registers::default()
    };
    it.step(&mut regs, &mut arena).unwrap();
    assert_eq!(
        (regs.eax >> 8) & 0xFF,
        (st & 0xFF) as u32,
        "fnstsw deve gravar o status em AH"
    );
}

