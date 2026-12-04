//! Teste diferencial do JIT contra o interpretador.
//!
//! A tradução é sempre validada. A **execução** do código nativo só roda se
//! `MDG_JIT_EXEC=1`, porque muitos aparelhos Android bloqueiam executar
//! memória gerada (JIT) e isso derrubaria o processo de teste.

use emu_api::cpu::{CpuBackend, Registers, StepResult};
use emu_api::memory::GuestMemory;

/// Estado final esperado, rodando no interpretador.
fn run_interp_at(code: &[u8], at: u32, n: usize, mut regs: Registers) -> Registers {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x2000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        )
        .unwrap();
    arena.write(at, code).unwrap();
    regs.eip = at;
    let mut interp = emu_cpu::Interpreter::new();
    for _ in 0..n {
        match interp.step(&mut regs, &mut arena).unwrap() {
            StepResult::Continue => {}
            _ => break,
        }
    }
    regs
}

fn run_interp(code: &[u8], n: usize, regs: Registers) -> Registers {
    run_interp_at(code, 0x1000, n, regs)
}

/// Executa o mesmo código pelo JIT e compara com o interpretador.
fn compare(code: &[u8], n: usize, mut regs: Registers) {
    let expected = run_interp(code, n, regs);

    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }

    use emu_cpu_jit::Jit;
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x2000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        )
        .unwrap();
    arena.write(0x1000, code).unwrap();
    regs.eip = 0x1000;
    let mut jit = Jit::new();
    jit.set_enabled_raw(true);
    // Executa bloco a bloco, sincronizando `eip`.
    let mut steps = 0;
    while regs.eip != expected.eip && steps < 100 {
        let mut buf = [0u8; 64];
        let _ = arena.read(regs.eip, &mut buf);
        let mut covered = 0u32;
        let base = arena.base() as *mut u8;
        let bytes = &buf[..(expected.eip.wrapping_sub(regs.eip)).min(64) as usize];
        // SAFETY: base é a memória do guest; JIT habilitado.
        let ran = unsafe { jit.try_run(&mut regs, base, bytes, &mut covered) }.unwrap();
        if !ran {
            panic!("JIT recusou o bloco em {:#x}", regs.eip);
        }
        assert!(covered > 0);
        steps += 1;
    }
    assert_eq!(regs.eax, expected.eax, "eax divergiu");
    assert_eq!(regs.ecx, expected.ecx, "ecx divergiu");
    assert_eq!(regs.ebx, expected.ebx, "ebx divergiu");
    assert_eq!(
        regs.eflags & 0x8D5,
        expected.eflags & 0x8D5,
        "flags divergiram"
    );
}

#[test]
fn tradutor_cobre_e_termina_com_ret() {
    use emu_cpu_jit::block::translate;
    // mov eax,5 ; add eax,3 ; mov ecx,eax  (o `inc` seguinte termina o bloco,
    // pois preserva o CF e já houve flags no bloco).
    let code = [
        0xB8u8, 0x05, 0x00, 0x00, 0x00, 0x83, 0xC0, 0x03, 0x89, 0xC1, 0x41,
    ];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs).unwrap();
    assert_eq!(blk.x86_len, 10); // para antes do `inc`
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
    compare(&code, 4, Registers::default());
}

#[test]
fn diferencial_encadeado_reg_imm() {
    // mov eax,10 ; mov ecx,eax ; add ecx,5 ; sub eax,3 ; xor edx,edx ; or edx,ecx
    let code = [
        0xB8u8, 0x0A, 0x00, 0x00, 0x00, // mov eax,10
        0x89, 0xC1, // mov ecx,eax
        0x83, 0xC1, 0x05, // add ecx,5
        0x83, 0xE8, 0x03, // sub eax,3
        0x31, 0xD2, // xor edx,edx
        0x09, 0xCA, // or edx,ecx
    ];
    compare(&code, 6, Registers::default());
}

#[test]
fn jit_recusa_memoria_e_deixa_pro_interpretador() {
    // `mov eax, [esp+0x10]` acessa memória: o tradutor deve recusar o bloco
    // (retorna `Empty`), para o interpretador tratar o acesso.
    use emu_cpu_jit::block::translate;
    let code = [0x8Bu8, 0x44, 0x24, 0x10];
    let regs = Registers::default();
    assert!(
        translate(&code, 0x1000, &regs).is_err(),
        "o tradutor não deve traduzir acesso a memória"
    );
}

#[test]
fn jit_recusa_16_bits() {
    // `cmp ax, 1` é 16 bits: deve ficar no interpretador.
    use emu_cpu_jit::block::translate;
    let code = [0x66u8, 0x83, 0xF8, 0x01]; // cmp ax, 1
    let regs = Registers::default();
    assert!(translate(&code, 0x1000, &regs).is_err());
}
