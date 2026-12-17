//! Fase 4 (performance): traduções novas (bswap/bt*/bsf/bsr/rol/ror/
//! pop r/m), SMC por bump de época e revalidação multi-página.
//! Execução nativa só com `MDG_JIT_EXEC=1` (qemu-aarch64), como o
//! diferencial principal; a tradução é sempre validada.

use emu_api::cpu::{CpuBackend, Registers, StepResult};
use emu_api::memory::{perms, GuestMemory};

fn arena_with(code: &[u8], at: u32) -> emu_mem::GuestArena {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(0x1000, 0x10000, perms::READ | perms::WRITE | perms::EXEC)
        .unwrap();
    arena.write(at, code).unwrap();
    arena
}

fn compare(code: &[u8], n: usize, mut regs: Registers) {
    // Esperado: interpretador.
    let mut arena = arena_with(code, 0x1000);
    arena.write_u32(0x2000, 0x8000_0040).unwrap();
    arena.write_u32(0x8FFC, 0xCAFE_F00D).unwrap();
    regs.eip = 0x1000;
    regs.esp = 0x9000;
    let mut expected = regs;
    let mut interp = emu_cpu::Interpreter::new();
    for _ in 0..n {
        match interp.step(&mut expected, &mut arena).unwrap() {
            StepResult::Continue => {}
            _ => break,
        }
    }
    // Tradução sempre validada.
    let blk = emu_cpu_jit::block::translate(code, 0x1000, &regs, true).unwrap();
    assert!(blk.insn_count > 0);

    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1")
        || !emu_cpu_jit::jit::probe_exec_support()
    {
        return;
    }
    let mut arena = arena_with(code, 0x1000);
    arena.write_u32(0x2000, 0x8000_0040).unwrap();
    arena.write_u32(0x8FFC, 0xCAFE_F00D).unwrap();
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    let (eptr, elen) = arena.write_epoch_table();
    #[cfg(target_arch = "aarch64")]
    jit.set_epoch_table(eptr, elen);
    let mut steps = 0;
    while regs.eip != expected.eip && steps < 100 {
        let mut buf = [0u8; 128];
        let _ = arena.read(regs.eip, &mut buf);
        let page_epoch = arena.page_write_epoch(regs.eip);
        let mut covered = 0u32;
        let mut bo = false;
        let base = arena.base() as *mut u8;
        // Fatia só o código restante (rodada 2): passar o buffer de
        // 128 B inteiro fazia o tradutor seguir pelos zeros
        // (`add [eax],al`) além do fim do teste — 8/11 segfault sob
        // QEMU. Mesmo padrão do differential.rs.
        let off = (regs.eip - 0x1000) as usize;
        assert!(off < code.len(), "eip fora do código: {:#x}", regs.eip);
        // SAFETY: base é a memória do guest; JIT habilitado.
        let ran = unsafe {
            jit.try_run(
                &mut regs,
                base,
                &buf[..code.len() - off],
                &mut covered,
                &mut bo,
                page_epoch,
            )
        }
        .unwrap();
        assert!(ran, "JIT recusou o bloco em {:#x}", regs.eip);
        assert!(covered > 0);
        steps += 1;
    }
    assert_eq!(regs.eax, expected.eax, "eax");
    assert_eq!(regs.ecx, expected.ecx, "ecx");
    assert_eq!(regs.edx, expected.edx, "edx");
    assert_eq!(regs.ebx, expected.ebx, "ebx");
    assert_eq!(regs.esp, expected.esp, "esp");
    assert_eq!(regs.eflags & 0x8D5, expected.eflags & 0x8D5, "flags");
}

#[test]
fn diferencial_bswap() {
    // bswap eax ; bswap ecx
    let code = [0x0Fu8, 0xC8, 0x0F, 0xC9];
    compare(
        &code,
        2,
        Registers {
            eax: 0x1122_3344,
            ecx: 0xAABB_CCDD,
            eflags: 0x8D5,
            ..Registers::default()
        },
    );
}

#[test]
fn diferencial_bit_test() {
    // bt eax,ecx ; setb dl ; bts eax,5 ; btr eax,ecx ; btc eax,31
    let code = [
        0x0Fu8, 0xA3, 0xC8, // bt eax,ecx
        0x0F, 0x92, 0xC2, // setb dl
        0x0F, 0xBA, 0xE8, 0x05, // bts eax,5
        0x0F, 0xB3, 0xC8, // btr eax,ecx
        0x0F, 0xBA, 0xF8, 0x1F, // btc eax,31
    ];
    compare(
        &code,
        5,
        Registers {
            eax: 0x0000_0010,
            ecx: 4,
            eflags: 0x84, // ZF+PF preservados pelo bt
            ..Registers::default()
        },
    );
}

#[test]
fn diferencial_bit_scan() {
    // bsf eax,ecx ; bsr edx,ecx ; bsf ebx,[0x2000]
    let code = [
        0x0Fu8, 0xBC, 0xC1, // bsf eax,ecx
        0x0F, 0xBD, 0xD1, // bsr edx,ecx
        0x0F, 0xBC, 0x1D, 0x00, 0x20, 0x00, 0x00, // bsf ebx,[0x2000]
    ];
    compare(
        &code,
        3,
        Registers {
            ecx: 0x0010_0400,
            eflags: 0x01, // CF preservado pelo bsf
            ..Registers::default()
        },
    );
}

#[test]
fn diferencial_bit_scan_zero_preserva_destino() {
    // mov eax,0x1234 ; xor ecx,ecx ; bsf eax,ecx (ZF=1, eax intacto)
    let code = [0xB8u8, 0x34, 0x12, 0x00, 0x00, 0x31, 0xC9, 0x0F, 0xBC, 0xC1];
    compare(&code, 3, Registers::default());
}

#[test]
fn diferencial_rol_ror() {
    // rol eax,5 ; ror eax,cl ; rol ebx,cl
    let code = [0xC1u8, 0xC0, 0x05, 0xD3, 0xC8, 0xD3, 0xC3];
    compare(
        &code,
        3,
        Registers {
            eax: 0x8000_0001,
            ebx: 0x1234_5678,
            ecx: 9,
            ..Registers::default()
        },
    );
}

#[test]
fn diferencial_rol_cl_32_preserva_flags() {
    // cmp eax,eax (ZF=1) ; rol eax,cl com cl=32 (n=0: nada muda)
    let code = [0x39u8, 0xC0, 0xD3, 0xC0];
    compare(
        &code,
        2,
        Registers {
            eax: 0xDEAD_BEEF,
            ecx: 32,
            ..Registers::default()
        },
    );
}

#[test]
fn diferencial_rol_memoria() {
    // rol dword [0x2000],5 ; mov eax,[0x2000]
    let code = [
        0xC1u8, 0x05, 0x00, 0x20, 0x00, 0x00, 0x05, 0xA1, 0x00, 0x20, 0x00, 0x00,
    ];
    compare(&code, 2, Registers::default());
}

#[test]
fn diferencial_pop_rm_reg() {
    // pop ecx (8F C1) — topo da pilha em 0x8FFC.
    let code = [0x8Fu8, 0xC1];
    let mut regs = Registers::default();
    regs.esp = 0x8FFC;
    compare(&code, 1, regs);
}

#[test]
fn diferencial_sahf_entre_setters() {
    // add eax,1 ; sahf ; jb +2 ; mov ecx,1 ; mov edx,2
    // (cadeia X; sahf; Y do ACHADO-016)
    let code = [
        0x83u8, 0xC0, 0x01, // add eax,1
        0x9E, // sahf
        0x72, 0x05, // jb +5
        0xB9, 0x01, 0x00, 0x00, 0x00, // mov ecx,1
        0xBA, 0x02, 0x00, 0x00, 0x00, // mov edx,2
    ];
    compare(
        &code,
        4,
        Registers {
            eax: 0x0000_FF00, // AH=0xFF -> sahf seta CF etc.
            ..Registers::default()
        },
    );
}

#[test]
fn smc_store_do_jit_bumpa_epoca() {
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1")
        || !emu_cpu_jit::jit::probe_exec_support()
    {
        return;
    }
    // mov ebx,0x2000 ; mov [ebx],eax ; mov eax,[ebx]
    let code = [0xBBu8, 0x00, 0x20, 0x00, 0x00, 0x89, 0x03, 0x8B, 0x03];
    let mut arena = arena_with(&code, 0x1000);
    let before = arena.page_write_epoch(0x2000);
    let mut regs = Registers {
        eax: 0x1122_3344,
        eip: 0x1000,
        esp: 0x9000,
        ..Registers::default()
    };
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    let (eptr, elen) = arena.write_epoch_table();
    #[cfg(target_arch = "aarch64")]
    jit.set_epoch_table(eptr, elen);
    let (mut covered, mut bo) = (0u32, false);
    let base = arena.base() as *mut u8;
    let epoch = arena.page_write_epoch(0x1000);
    // SAFETY: base é a memória do guest; JIT habilitado.
    let ran = unsafe { jit.try_run(&mut regs, base, &code, &mut covered, &mut bo, epoch) }.unwrap();
    assert!(ran);
    assert_eq!(regs.eax, 0x1122_3344);
    assert!(
        arena.page_write_epoch(0x2000) > before,
        "store indireto do JIT deve bumpar a época da página escrita"
    );
}

#[test]
fn bloco_cruzando_pagina_revalida_segunda() {
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1")
        || !emu_cpu_jit::jit::probe_exec_support()
    {
        return;
    }
    // mov eax,7 começando em 0x1FFE (cruza p/ 0x2000).
    let code = [0xB8u8, 0x07, 0x00, 0x00, 0x00];
    let mut arena = arena_with(&code, 0x1FFE);
    let mut regs = Registers {
        eip: 0x1FFE,
        esp: 0x9000,
        ..Registers::default()
    };
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    let (eptr, elen) = arena.write_epoch_table();
    #[cfg(target_arch = "aarch64")]
    jit.set_epoch_table(eptr, elen);
    let run = |jit: &mut emu_cpu_jit::Jit, arena: &emu_mem::GuestArena, regs: &mut Registers| {
        let mut buf = [0u8; 128];
        arena.read(regs.eip, &mut buf).unwrap();
        let (mut covered, mut bo) = (0u32, false);
        let base = arena.base() as *mut u8;
        let epoch = arena.page_write_epoch(regs.eip);
        // SAFETY: base é a memória do guest; JIT habilitado. Fatia
        // exata do código (5 B), sem os zeros do buffer (rodada 2).
        unsafe { jit.try_run(regs, base, &buf[..5], &mut covered, &mut bo, epoch) }.unwrap()
    };
    assert!(run(&mut jit, &arena, &mut regs));
    assert_eq!(regs.eax, 7);
    // Patch só na 2ª página: o byte em 0x2000 é o 2º do imediato
    // (B8 07 | 00 00 00), então mov eax,7 vira mov eax,0x907.
    arena.write(0x2000, &[0x09]).unwrap();
    regs.eip = 0x1FFE;
    assert!(
        !jit.is_cached(0x1FFE, arena.page_write_epoch(0x1FFE)),
        "patch na 2ª página deve invalidar o bloco"
    );
    assert!(run(&mut jit, &arena, &mut regs));
    assert_eq!(regs.eax, 0x907, "bloco retraduzido com o byte novo");
}

#[test]
fn diferencial_bt_rol_cl0_je() {
    // bt eax,ecx ; rol ebx,cl ; je +7 ; mov edx,1 ; jmp +5 ; mov edx,2
    // Com cl=0 o rol preserva as flags: o `je` decide pelo ZF de
    // entrada (o bt só mexe no CF). Regressão da rodada 2: o
    // tradutor trocava last_flag_kind p/ KIND_ROL e o jcc
    // materializava o W_RES obsoleto (o CF do bt) como resultado.
    let code = [
        0x0Fu8, 0xA3, 0xC8, // bt eax,ecx
        0xD3, 0xC3, // rol ebx,cl
        0x74, 0x07, // je +7
        0xBA, 0x01, 0x00, 0x00, 0x00, // mov edx,1
        0xEB, 0x05, // jmp +5
        0xBA, 0x02, 0x00, 0x00, 0x00, // mov edx,2
    ];
    // ZF=1 de entrada, CF=1 do bt (W_RES=1): je tomado -> edx=2.
    compare(
        &code,
        4,
        Registers {
            eax: 1,
            ebx: 0x1234_5678,
            ecx: 0,
            eflags: 0x40, // ZF
            ..Registers::default()
        },
    );
    // ZF=0, CF=0 do bt (W_RES=0): je não tomado -> edx=1.
    compare(
        &code,
        5,
        Registers {
            eax: 0,
            ebx: 0x1234_5678,
            ecx: 0,
            eflags: 0,
            ..Registers::default()
        },
    );
    // cl=1: rol de verdade (0x8000_0000 -> 1, ZF=0): je não tomado.
    compare(
        &code,
        5,
        Registers {
            eax: 2,
            ebx: 0x8000_0000,
            ecx: 1,
            eflags: 0x40,
            ..Registers::default()
        },
    );
}

#[test]
fn diferencial_bt_ror_cl0_je_e_rol_imm0_je() {
    // bt eax,ecx ; ror ebx,cl ; je +7 ; mov edx,1 ; jmp +5 ; mov edx,2
    let code = [
        0x0Fu8, 0xA3, 0xC8, 0xD3, 0xCB, 0x74, 0x07, 0xBA, 0x01, 0x00, 0x00, 0x00, 0xEB, 0x05,
        0xBA, 0x02, 0x00, 0x00, 0x00,
    ];
    compare(
        &code,
        4,
        Registers {
            eax: 1,
            ebx: 0x1234_5678,
            ecx: 0,
            eflags: 0x40,
            ..Registers::default()
        },
    );
    // bt eax,ecx ; rol ebx,0 ; je +7 ; mov edx,1 ; jmp +5 ; mov edx,2
    // (imediato 0: mesmo no-op de flags, conhecido em tradução).
    let code = [
        0x0Fu8, 0xA3, 0xC8, 0xC1, 0xC3, 0x00, 0x74, 0x07, 0xBA, 0x01, 0x00, 0x00, 0x00, 0xEB,
        0x05, 0xBA, 0x02, 0x00, 0x00, 0x00,
    ];
    compare(
        &code,
        4,
        Registers {
            eax: 1,
            ebx: 0x1234_5678,
            ecx: 0,
            eflags: 0x40,
            ..Registers::default()
        },
    );
}
