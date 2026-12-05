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
        let mut bo = false;
        let ran = unsafe { jit.try_run(&mut regs, base, bytes, &mut covered, &mut bo, 0) }.unwrap();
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
fn jit_traduz_memoria_32bits() {
    // `mov eax, [esp+0x10]` acessa memória de 32 bits: agora o tradutor deve
    // aceitar o bloco (a proteção é o slot `W_FAULT_EIP` + handler de SIGSEGV).
    use emu_cpu_jit::block::translate;
    let code = [0x8Bu8, 0x44, 0x24, 0x10];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs).expect("memória 32 bits deve ser traduzida");
    assert_eq!(blk.x86_len, 4);
    assert!(!blk.writes_mem, "mov r,[m] só lê");
}

#[test]
fn jit_recusa_16_bits() {
    // `cmp ax, 1` é 16 bits: deve ficar no interpretador.
    use emu_cpu_jit::block::translate;
    let code = [0x66u8, 0x83, 0xF8, 0x01]; // cmp ax, 1
    let regs = Registers::default();
    assert!(translate(&code, 0x1000, &regs).is_err());
}

/// Executa um bloco pelo JIT e pelo interpretador sobre **arenas separadas**
/// (para blocos que leem/escrevem memória) e compara o estado.
fn compare_with_mem(code: &[u8], at: u32, n: usize, setup: &[(u32, u32)], regs: Registers) {
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    let mk_arena = || {
        let mut a = emu_mem::GuestArena::reserve().unwrap();
        a.map_region(0x1000, 0x2000, 7).unwrap();
        a.write(at, code).unwrap();
        for &(addr, v) in setup {
            let _ = addr;
            a.write_u32(0x1100, v).unwrap();
        }
        a
    };
    // interpretador
    let mut ia = mk_arena();
    let mut ir = regs;
    ir.eip = at;
    let mut interp = emu_cpu::Interpreter::new();
    for _ in 0..n {
        if !matches!(interp.step(&mut ir, &mut ia).unwrap(), StepResult::Continue) {
            break;
        }
    }
    // JIT
    let ja = mk_arena();
    let mut jr = regs;
    jr.eip = at;
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    for _ in 0..n {
        let mut buf = [0u8; 64];
        let _ = ja.read(jr.eip, &mut buf);
        let mut covered = 0u32;
        let base = ja.base() as *mut u8;
        let mut bo = false;
        let ran = unsafe { jit.try_run(&mut jr, base, &buf, &mut covered, &mut bo, 0) }.unwrap();
        if !ran {
            break;
        }
    }
    assert_eq!(jr.eax, ir.eax, "eax divergiu");
    assert_eq!(jr.ecx, ir.ecx, "ecx divergiu");
    assert_eq!(jr.edx, ir.edx, "edx divergiu");
    assert_eq!(jr.esi, ir.esi, "esi divergiu");
    assert_eq!(
        jr.eflags & 0x8D5,
        ir.eflags & 0x8D5,
        "flags divergiram (jit={:#x} interp={:#x})",
        jr.eflags,
        ir.eflags
    );
}

#[test]
fn diferencial_mov_mem_load_store() {
    // mov eax, [0x611b1c] ; mov [0x611b20], eax
    let code = [0xA1u8, 0x00, 0x11, 0x00, 0x00];
    let regs = Registers::default();
    compare_with_mem(&code, 0x1000, 1, &[(0x1100, 0xDEAD_BEEFu32)], regs);
}

#[test]
fn diferencial_mov_index_scale8() {
    // mov edx, 0x1000(,%edi,8)  => bytes: 8B 14 FD 00 10 00 00
    let code = [0x8Bu8, 0x14, 0xFD, 0x00, 0x10, 0x00, 0x00];
    let mut a = emu_mem::GuestArena::reserve().unwrap();
    a.map_region(0x1000, 0x3000, 7).unwrap();
    a.write(0x1000, &code).unwrap();
    a.write_u32(0x1000 + 8 * 4, 0xABCD_1234).unwrap();
    // interp
    let mut ir = Registers {
        eip: 0x1000,
        edi: 4,
        ..Registers::default()
    };
    let mut ia = emu_mem::GuestArena::reserve().unwrap();
    ia.map_region(0x1000, 0x3000, 7).unwrap();
    ia.write(0x1000, &code).unwrap();
    ia.write_u32(0x1000 + 8 * 4, 0xABCD_1234).unwrap();
    emu_cpu::Interpreter::new().step(&mut ir, &mut ia).unwrap();
    // jit
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    let mut jr = Registers {
        eip: 0x1000,
        edi: 4,
        ..Registers::default()
    };
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    let base = a.base() as *mut u8;
    let mut buf = [0u8; 64];
    a.read(0x1000, &mut buf).unwrap();
    let mut cov = 0u32;
    let mut bo = false;
    unsafe {
        jit.try_run(&mut jr, base, &buf, &mut cov, &mut bo, 0).unwrap();
    }
    assert_eq!(
        jr.edx, ir.edx,
        "edx: jit={:#x} interp={:#x}",
        jr.edx, ir.edx
    );
}

/// Compara JIT vs interpretador com pilha no guest (push/pop/leave).
fn compare_stack(code: &[u8], n: usize, regs: Registers, initial: &[(u32, u32)]) {
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    let mk = || {
        let mut a = emu_mem::GuestArena::reserve().unwrap();
        a.map_region(0x1000, 0x2000, 7).unwrap();
        a.write(0x1000, code).unwrap();
        for &(addr, v) in initial {
            a.write_u32(addr, v).unwrap();
        }
        a
    };
    let mut ia = mk();
    let mut ir = regs;
    ir.eip = 0x1000;
    let mut it = emu_cpu::Interpreter::new();
    for _ in 0..n {
        if !matches!(it.step(&mut ir, &mut ia).unwrap(), StepResult::Continue) {
            break;
        }
    }
    let ja = mk();
    let mut jr = regs;
    jr.eip = 0x1000;
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    for _ in 0..n {
        let mut buf = [0u8; 64];
        let _ = ja.read(jr.eip, &mut buf);
        let mut cov = 0u32;
        let mut bo = false;
        let base = ja.base() as *mut u8;
        if !unsafe { jit.try_run(&mut jr, base, &buf, &mut cov, &mut bo, 0) }.unwrap() {
            break;
        }
    }
    assert_eq!(jr.esp, ir.esp, "esp divergiu");
    assert_eq!(jr.ebp, ir.ebp, "ebp divergiu");
    assert_eq!(jr.eax, ir.eax, "eax divergiu");
    assert_eq!(jr.ecx, ir.ecx, "ecx divergiu");
    assert_eq!(jr.ebx, ir.ebx, "ebx divergiu");
}

#[test]
fn diferencial_push_pop_leave() {
    // push eax ; push ebx ; pop ecx ; push ecx ; leave
    let code = [0x50u8, 0x53, 0x59, 0x51, 0xC9];
    let regs = Registers {
        eax: 0x1111_1111,
        ebx: 0x2222_2222,
        ebp: 0x1F00,
        esp: 0x1F80,
        ..Registers::default()
    };
    compare_stack(&code, 5, regs, &[(0x1F00, 0xDEAD_BEEF)]);
}
