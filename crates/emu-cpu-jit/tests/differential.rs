//! Teste diferencial do JIT contra o interpretador.
//!
//! A tradução é sempre validada. A **execução** do código nativo só roda se
//! `MDG_JIT_EXEC=1`, porque muitos aparelhos Android bloqueiam executar
//! memória gerada (JIT) e isso derrubaria o processo de teste.

use emu_api::cpu::{CpuBackend, Registers, StepResult};
use emu_api::memory::GuestMemory;

/// Roda um bloco x86 no interpretador e devolve os registradores.
fn run_interp(code: &[u8], n: usize, mut regs: Registers) -> Registers {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x1000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        )
        .unwrap();
    arena.write(0x1000, code).unwrap();
    regs.eip = 0x1000;
    let mut interp = emu_cpu::Interpreter::new();
    for _ in 0..n {
        match interp.step(&mut regs, &mut arena).unwrap() {
            StepResult::Continue => {}
            _ => break,
        }
    }
    regs
}

#[test]
fn tradutor_cobre_e_termina_com_ret() {
    use emu_cpu_jit::block::translate;
    // mov eax,5 ; add eax,3 ; mov ecx,eax ; inc ecx
    let code = [
        0xB8u8, 0x05, 0x00, 0x00, 0x00, 0x83, 0xC0, 0x03, 0x89, 0xC1, 0x41,
    ];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs).unwrap();
    assert_eq!(blk.x86_len, code.len() as u32);
    assert_eq!(*blk.code.last().unwrap(), 0xD65F_03C0); // termina em `ret` (X30)
}

#[test]
fn diferencial_mov_add() {
    let code = [
        0xB8u8, 0x05, 0x00, 0x00, 0x00, // mov eax,5
        0x83, 0xC0, 0x03, // add eax,3
        0x89, 0xC1, // mov ecx,eax
        0x41, // inc ecx
    ];
    let expected = run_interp(&code, 4, Registers::default());

    // Só executa o JIT se pedido e o dispositivo permitir.
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        eprintln!("MDG_JIT_EXEC!=1; validando só o interpretador");
        assert_eq!(expected.eax, 8);
        assert_eq!(expected.ecx, 9);
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        eprintln!("JIT indisponível neste dispositivo; pulando execução");
        return;
    }

    use emu_cpu_jit::Jit;
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x1000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        )
        .unwrap();
    arena.write(0x1000, &code).unwrap();
    let mut jit = Jit::new();
    jit.set_enabled_raw(true);
    let mut regs = Registers {
        eip: 0x1000,
        ..Default::default()
    };
    let mut buf = [0u8; 64];
    arena.read(0x1000, &mut buf).unwrap();
    let mut covered = 0u32;
    // SAFETY: `arena.base()` é a base da memória do guest; a execução só chega
    // aqui depois de `probe_exec_support` confirmar suporte.
    let ran =
        unsafe { jit.try_run(&mut regs, arena.base() as *mut u8, &buf, &mut covered) }.unwrap();
    assert!(ran, "o JIT deveria ter executado o bloco");
    assert_eq!(regs.eax, expected.eax);
    assert_eq!(regs.ecx, expected.ecx);
}
