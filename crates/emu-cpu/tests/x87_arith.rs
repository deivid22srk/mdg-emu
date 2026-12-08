//! x87: formas de memória e registrador de `fdiv`/`fsub` e variantes
//! reversas (`fdivr`/`fsubr`) e com pop (`fdivp`/`fsubp`).
//!
//! O decodificador tratava `D8 /6` (`fdivs`) como subtração: `1.0 / 60.0`
//! virava `1.0 - 60.0 = -59.0`. Isso quebrava o temporizador de quadro do
//! Madagascar (o passo mínimo/máximo ficava negativo e a lógica de jogo nunca
//! rodava).

use emu_api::cpu::{CpuBackend, Registers};
use emu_api::memory::GuestMemory;

fn run(bytes: &[u8], stack: &[f64]) -> (emu_cpu::Interpreter, Registers) {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena
        .map_region(
            0x2000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena.write(0x1000, bytes).unwrap();
    let mut it = emu_cpu::Interpreter::new();
    for v in stack {
        it.fpu.push(*v);
    }
    let mut regs = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    it.step(&mut regs, &mut arena).unwrap();
    (it, regs)
}

fn run_mem32(reg: u8, memval: f32, st0: f64) -> f64 {
    // `D8 /reg dword [0x2000]` (mod=00, rm=101 => disp32).
    let modrm = (reg << 3) | 0x05;
    let bytes = [0xD8, modrm, 0x00, 0x20, 0x00, 0x00];
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena
        .map_region(
            0x2000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena.write(0x1000, &bytes).unwrap();
    arena.write(0x2000, &memval.to_le_bytes()).unwrap();
    let mut it = emu_cpu::Interpreter::new();
    it.fpu.push(st0);
    let mut regs = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    it.step(&mut regs, &mut arena).unwrap();
    it.fpu.st(0)
}

#[test]
fn fdivs_m32_divide_st0_pela_memoria() {
    // D8 /6 -> `fdivs dword [0x2000]`.
    let r = run_mem32(6, 60.0, 1.0);
    assert!((r - (1.0 / 60.0)).abs() < 1e-9, "fdivs => {r}");
}

#[test]
fn fsubrs_m32_faz_memoria_menos_st0() {
    // D8 /5 -> `fsubrs dword [0x2000]`.
    let r = run_mem32(5, 60.0, 1.0);
    assert!((r - 59.0).abs() < 1e-9, "fsubrs => {r}");
}

#[test]
fn fdivrs_m32_faz_memoria_dividido_por_st0() {
    // D8 /7 -> `fdivrs dword [0x2000]`.
    let r = run_mem32(7, 60.0, 1.0);
    assert!((r - 60.0).abs() < 1e-9, "fdivrs => {r}");
}

#[test]
fn fdivr_st_registrador_grava_em_st0() {
    // D8 /7 mod=11 rm=001 -> `fdivr st(0), st(1)`: st0 = st1 / st0.
    let (it, _) = run(&[0xD8, 0xF9], &[10.0, 2.0]);
    assert!((it.fpu.st(0) - 5.0).abs() < 1e-9, "st0={}", it.fpu.st(0));
}

#[test]
fn fsubr_st_registrador_grava_em_st0() {
    // D8 /5 mod=11 rm=001 -> `fsubr st(0), st(1)`: st0 = st1 - st0.
    let (it, _) = run(&[0xD8, 0xE9], &[10.0, 2.0]);
    assert!((it.fpu.st(0) - 8.0).abs() < 1e-9, "st0={}", it.fpu.st(0));
}

#[test]
fn fsubr_dc_grava_em_sti() {
    // DC /4 mod=11 rm=001 -> `fsubr st(1), st(0)`: st1 = st0 - st1.
    let (it, _) = run(&[0xDC, 0xE1], &[10.0, 2.0]);
    assert!((it.fpu.st(1) - (-8.0)).abs() < 1e-9, "st1={}", it.fpu.st(1));
    assert!((it.fpu.st(0) - 2.0).abs() < 1e-9, "st0 mudou");
}

#[test]
fn fsubp_em_registrador_desempilha_com_ordem_certa() {
    // DE /5 mod=11 rm=001 -> `fsubp st(1), st(0)`: st1 = st1 - st0; pop.
    let (it, _) = run(&[0xDE, 0xE9], &[10.0, 2.0]);
    assert!((it.fpu.st(0) - 8.0).abs() < 1e-9, "st0={}", it.fpu.st(0));
}

#[test]
fn fdivrp_em_registrador_desempilha_com_ordem_certa() {
    // DE /6 mod=11 rm=001 -> `fdivrp st(1), st(0)`: st1 = st0 / st1; pop.
    let (it, _) = run(&[0xDE, 0xF1], &[10.0, 2.0]);
    assert!((it.fpu.st(0) - 0.2).abs() < 1e-9, "st0={}", it.fpu.st(0));
}

/// Roda `fild qword [0x2000]` (DF /5) e devolve st(0).
fn fild_m64(memval: i64) -> f64 {
    // `DF /5 qword [0x2000]` (mod=00, rm=101 => disp32).
    let bytes = [0xDFu8, 0x2D, 0x00, 0x20, 0x00, 0x00];
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena
        .map_region(
            0x2000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena.write(0x1000, &bytes).unwrap();
    arena.write(0x2000, &memval.to_le_bytes()).unwrap();
    let mut it = emu_cpu::Interpreter::new();
    let mut regs = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    it.step(&mut regs, &mut arena).unwrap();
    it.fpu.st(0)
}

#[test]
fn fild_m64_carrega_inteiro_64_bits() {
    // Regressão (Antz, 2026-12-08): DF /5 era decodificado como FLD m64
    // (F64) em vez de FILD m64 (I64). O inteiro 46.000.000 lido como float
    // virava um denormal ~0, zerando o delta de tempo do jogo e travando o
    // título no loop de fade para sempre.
    assert_eq!(fild_m64(46_000_000), 46_000_000.0);
    assert_eq!(fild_m64(1_234_567_890_123), 1_234_567_890_123.0);
    assert_eq!(fild_m64(-9_876_543_210), -9_876_543_210.0);
    assert_eq!(fild_m64(0), 0.0);
}
