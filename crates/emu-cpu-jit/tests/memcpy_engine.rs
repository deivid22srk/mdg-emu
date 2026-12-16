//! Regressão: `memcpy` da engine do Nightfire (0x430c8340) com tabelas de
//! salto — o JIT saltava para dado (0xec8f4489) no load da missão.

use emu_api::cpu::{CpuBackend, Registers, StepResult};
use emu_api::memory::GuestMemory;

const MEMCPY: &[u8] = &[85, 139, 236, 87, 86, 139, 117, 12, 139, 77, 16, 139, 125, 8, 139, 193, 139, 209, 3, 198, 59, 254, 118, 8, 59, 248, 15, 130, 124, 1, 0, 0, 247, 199, 3, 0, 0, 0, 117, 20, 193, 233, 2, 131, 226, 3, 131, 249, 8, 114, 41, 243, 165, 255, 36, 149, 140, 132, 12, 67, 139, 199, 186, 3, 0, 0, 0, 131, 233, 4, 114, 12, 131, 224, 3, 3, 200, 255, 36, 133, 160, 131, 12, 67, 255, 36, 141, 156, 132, 12, 67, 144, 255, 36, 141, 32, 132, 12, 67, 144, 176, 131, 12, 67, 220, 131, 12, 67, 0, 132, 12, 67, 35, 209, 138, 6, 136, 7, 138, 70, 1, 136, 71, 1, 138, 70, 2, 193, 233, 2, 136, 71, 2, 131, 198, 3, 131, 199, 3, 131, 249, 8, 114, 204, 243, 165, 255, 36, 149, 140, 132, 12, 67, 141, 73, 0, 35, 209, 138, 6, 136, 7, 138, 70, 1, 193, 233, 2, 136, 71, 1, 131, 198, 2, 131, 199, 2, 131, 249, 8, 114, 166, 243, 165, 255, 36, 149, 140, 132, 12, 67, 144, 35, 209, 138, 6, 136, 7, 131, 198, 1, 193, 233, 2, 131, 199, 1, 131, 249, 8, 114, 136, 243, 165, 255, 36, 149, 140, 132, 12, 67, 141, 73, 0, 131, 132, 12, 67, 112, 132, 12, 67, 104, 132, 12, 67, 96, 132, 12, 67, 88, 132, 12, 67, 80, 132, 12, 67, 72, 132, 12, 67, 64, 132, 12, 67, 139, 68, 142, 228, 137, 68, 143, 228, 139, 68, 142, 232, 137, 68, 143, 232, 139, 68, 142, 236, 137, 68, 143, 236, 139, 68, 142, 240, 137, 68, 143, 240, 139, 68, 142, 244, 137, 68, 143, 244, 139, 68, 142, 248, 137, 68, 143, 248, 139, 68, 142, 252, 137, 68, 143, 252, 141, 4, 141, 0, 0, 0, 0, 3, 240, 3, 248, 255, 36, 149, 140, 132, 12, 67, 139, 255, 156, 132, 12, 67, 164, 132, 12, 67, 176, 132, 12, 67, 196, 132, 12, 67, 139, 69, 8, 94, 95, 201, 195, 144, 138, 6, 136, 7, 139, 69, 8, 94, 95, 201, 195, 144, 138, 6, 136, 7, 138, 70, 1, 136, 71, 1, 139, 69, 8, 94, 95, 201, 195, 141, 73, 0, 138, 6, 136, 7, 138, 70, 1, 136, 71, 1, 138, 70, 2, 136, 71, 2, 139, 69, 8, 94, 95, 201, 195];
const CODE_VA: u32 = 0x430c_8340;
const SENTINEL: u32 = 0xDEAD_0000;

fn setup(arena: &mut emu_mem::GuestArena, dst: u32, src: u32, len: u32) -> Registers {
    arena
        .map_region(
            0x430c_8000,
            0x2000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        )
        .unwrap();
    arena
        .map_region(
            0x10000,
            0x8000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        )
        .unwrap();
    arena.write(CODE_VA, MEMCPY).unwrap();
    let mut data = vec![0u8; len as usize];
    for (i, b) in data.iter_mut().enumerate() {
        *b = ((i * 37 + 11) & 0xff) as u8;
    }
    if len > 0 {
        data[0] = 0xff;
    }
    arena.write(src, &data).unwrap();
    arena.write(dst, &vec![0xAAu8; len as usize + 16]).unwrap();
    let mut regs = Registers::default();
    let esp = 0x17FF0u32;
    arena.write_u32(esp, SENTINEL).unwrap();
    arena.write_u32(esp + 4, dst).unwrap();
    arena.write_u32(esp + 8, src).unwrap();
    arena.write_u32(esp + 12, len).unwrap();
    regs.esp = esp;
    regs.eip = CODE_VA;
    regs.eflags = 0x202;
    regs
}

fn run_interp(dst: u32, src: u32, len: u32) -> (Registers, Vec<u8>) {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    let mut regs = setup(&mut arena, dst, src, len);
    let mut interp = emu_cpu::Interpreter::new();
    for _ in 0..200_000 {
        if regs.eip == SENTINEL {
            break;
        }
        match interp.step(&mut regs, &mut arena).unwrap() {
            StepResult::Continue => {}
            other => panic!("interp parou em {:#x}: {:?}", regs.eip, other),
        }
    }
    assert_eq!(regs.eip, SENTINEL, "interp nao terminou (eip={:#x})", regs.eip);
    let mut out = vec![0u8; len as usize + 16];
    arena.read(dst, &mut out).unwrap();
    (regs, out)
}

#[test]
fn memcpy_engine_jit_igual_interp() {
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    use emu_cpu_jit::Jit;
    for len in [0u32, 1, 2, 3, 4, 5, 7, 8, 13, 14, 15, 16, 31, 32, 33, 64, 100, 256, 1000] {
        for align in 0..4u32 {
            let src = 0x11000;
            let dst = 0x12000 + align;
            let (exp_regs, exp_mem) = run_interp(dst, src, len);
            let mut arena = emu_mem::GuestArena::reserve().unwrap();
            let mut regs = setup(&mut arena, dst, src, len);
            let mut jit = Jit::new();
            jit.set_enabled_raw(true);
            let mut steps = 0;
            while regs.eip != SENTINEL && steps < 1000 {
                let mut buf = [0u8; 64];
                let _ = arena.read(regs.eip, &mut buf);
                let mut covered = 0u32;
                let base = arena.base() as *mut u8;
                let mut bo = false;
                // SAFETY: base e a memoria do guest; JIT habilitado.
                let ran = unsafe {
                    jit.try_run(&mut regs, base, &buf, &mut covered, &mut bo, 0)
                }
                .unwrap();
                assert!(ran, "JIT recusou em eip={:#x} len={} align={}", regs.eip, len, align);
                assert!(covered > 0, "covered=0 em {:#x}", regs.eip);
                steps += 1;
            }
            assert_eq!(
                regs.eip, SENTINEL,
                "JIT nao terminou len={} align={} eip={:#x}",
                len, align, regs.eip
            );
            assert_eq!(
                (regs.eax, regs.ebx, regs.ecx, regs.edx, regs.esi, regs.edi),
                (exp_regs.eax, exp_regs.ebx, exp_regs.ecx, exp_regs.edx, exp_regs.esi, exp_regs.edi),
                "regs divergiram len={} align={}",
                len, align
            );
            let mut out = vec![0u8; len as usize + 16];
            arena.read(dst, &mut out).unwrap();
            assert_eq!(out, exp_mem, "memoria divergiu len={} align={}", len, align);
        }
    }
}

#[test]
fn shr_imm_ecx_minimo() {
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    use emu_cpu_jit::Jit;
    // shrl $2, %ecx ; cmp $8, %ecx ; jb +3 ; movl $-1, %ecx ; ret
    //                (pulando o mov se ecx<8)
    let code: &[u8] = &[
        0xC1, 0xE9, 0x02, // shrl $2, %ecx
        0x83, 0xF9, 0x08, // cmp $8, %ecx
        0x72, 0x05, // jb +5 (para o ret)
        0xB9, 0x01, 0x00, 0x00, 0x00, // movl $1, %ecx
        0xC3, // ret
    ];
    for ecx0 in [3u32, 13, 100] {
        // Interpretador esperado.
        let mut arena = emu_mem::GuestArena::reserve().unwrap();
        arena
            .map_region(
                0x10000,
                0x4000,
                emu_api::memory::perms::READ
                    | emu_api::memory::perms::WRITE
                    | emu_api::memory::perms::EXEC,
            )
            .unwrap();
        arena.write(0x10010, code).unwrap();
        let esp = 0x12000u32;
        arena.write_u32(esp, SENTINEL).unwrap();
        let mut regs = Registers::default();
        regs.ecx = ecx0;
        regs.esp = esp;
        regs.eip = 0x10010;
        regs.eflags = 0x202;
        let mut interp = emu_cpu::Interpreter::new();
        for _ in 0..100 {
            if regs.eip == SENTINEL { break; }
            match interp.step(&mut regs, &mut arena).unwrap() {
                StepResult::Continue => {}
                other => panic!("interp parou: {:?}", other),
            }
        }
        let exp_ecx = regs.ecx;
        // JIT bloco a bloco.
        let mut arena2 = emu_mem::GuestArena::reserve().unwrap();
        arena2
            .map_region(
                0x10000,
                0x4000,
                emu_api::memory::perms::READ
                    | emu_api::memory::perms::WRITE
                    | emu_api::memory::perms::EXEC,
            )
            .unwrap();
        arena2.write(0x10010, code).unwrap();
        arena2.write_u32(esp, SENTINEL).unwrap();
        let mut jregs = Registers::default();
        jregs.ecx = ecx0;
        jregs.esp = esp;
        jregs.eip = 0x10010;
        jregs.eflags = 0x202;
        let mut jit = Jit::new();
        jit.set_enabled_raw(true);
        let mut steps = 0;
        while jregs.eip != SENTINEL && steps < 100 {
            let mut buf = [0u8; 64];
            let _ = arena2.read(jregs.eip, &mut buf);
            let mut covered = 0u32;
            let base = arena2.base() as *mut u8;
            let mut bo = false;
            let ran = unsafe { jit.try_run(&mut jregs, base, &buf, &mut covered, &mut bo, 0) }.unwrap();
            assert!(ran, "JIT recusou eip={:#x}", jregs.eip);
            steps += 1;
        }
        assert_eq!(jregs.ecx, exp_ecx, "ecx divergiu para ecx0={ecx0}: jit={} interp={}", jregs.ecx, exp_ecx);
    }
}
