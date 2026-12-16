//! `rdtsc`: o contador de timestamp deve AVANÇAR com o tempo.
//!
//! Antes o `rdtsc` devolvia uma constante (0x10000000). O Batman:
//! Vengeance travava na logo porque a função de timing do engine
//! (0x1e3xx) mede `rdtsc_now - rdtsc_start` e o delta era sempre 0 —
//! o contador nunca alcançava o alvo e o jogo girava entre o timing e
//! o `__aulldiv` (0x595xx) por 2B de instruções sem desenhar um frame
//! novo. Agora o TSC avança com o relógio de parede a 3 GHz.

use emu_api::cpu::{CpuBackend, Registers};
use emu_api::memory::GuestMemory;

fn run_rdtsc(it: &mut emu_cpu::Interpreter) -> u64 {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    // rdtsc = 0F 31
    arena.write(0x1000, &[0x0f, 0x31]).unwrap();
    let mut regs = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    it.step(&mut regs, &mut arena).unwrap();
    ((regs.edx as u64) << 32) | (regs.eax as u64)
}

#[test]
fn rdtsc_avanca_com_o_tempo() {
    let mut it = emu_cpu::Interpreter::new();
    let t0 = run_rdtsc(&mut it);
    std::thread::sleep(std::time::Duration::from_millis(10));
    let t1 = run_rdtsc(&mut it);
    assert!(t1 > t0, "rdtsc deve avançar: t0={t0:#x} t1={t1:#x}");
    // 10 ms a 3 GHz = ~30M ticks (tolerância larga: > 1M).
    assert!(
        t1 - t0 > 1_000_000,
        "rdtsc deve avançar ~3 GHz: delta={} ticks em 10 ms",
        t1 - t0
    );
}

#[test]
fn rdtsc_e_monotonico() {
    let mut it = emu_cpu::Interpreter::new();
    let mut prev = run_rdtsc(&mut it);
    for _ in 0..10 {
        let t = run_rdtsc(&mut it);
        assert!(
            t >= prev,
            "rdtsc nunca deve voltar: prev={prev:#x} t={t:#x}"
        );
        prev = t;
    }
}
