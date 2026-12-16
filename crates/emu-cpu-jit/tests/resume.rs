//! Verdade de base do interpretador para o precise resume.
//!
//! O JIT nunca executa estes casos em x86_64 (o código AArch64 gerado só
//! roda em ARM), mas o design do precise resume depende da semântica exata
//! do interpretador quando uma instrução falta no meio da execução — estes
//! testes a fixam com a arena real (`GuestArena` + `mprotect`).
//!
//! Em particular:
//! * `push`/`call` decrementam `esp` ANTES de escrever: se a escrita faltar,
//!   o estado do fault tem `esp` já decrementado.
//! * `pop`/`ret` leem ANTES de avançar `esp`: se a leitura faltar, `esp`
//!   fica inalterado.
//! * `leave` faz `esp = ebp` antes da leitura (idempotente na reexecução).
//! * ALU com destino em memória (`add [mem],reg`) calcula as flags ANTES da
//!   escrita: se a escrita faltar (região só de leitura), as flags já são as
//!   novas. O JIT nunca traduz ALU com operando de memória (`supported`
//!   exige reg/imm nos dois operandos), por isso os metadados de flags no
//!   array estão sempre completos em qualquer ponto de fault — é o que torna
//!   o precise resume correto sem reordenar os metadados.

use emu_api::cpu::{CpuBackend, Registers};
use emu_api::memory::perms;
use emu_api::memory::GuestMemory;

const CODE: u32 = 0x1000;
const STACK: u32 = 0x10000;

/// Arena com o código em 0x1000 e uma pilha mapeada em 0x10000.
fn arena_with(code: &[u8]) -> emu_mem::GuestArena {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(CODE, 0x2000, perms::READ | perms::WRITE | perms::EXEC)
        .unwrap();
    arena
        .map_region(STACK, 0x1000, perms::READ | perms::WRITE)
        .unwrap();
    arena.write(CODE, code).unwrap();
    arena
}

/// Executa 1 passo e devolve (regs após, faltou?).
fn step_once(code: &[u8], regs: Registers) -> (Registers, bool) {
    let mut arena = arena_with(code);
    let mut regs = regs;
    regs.eip = CODE;
    let mut interp = emu_cpu::Interpreter::new();
    let err = interp.step(&mut regs, &mut arena).is_err();
    (regs, err)
}

#[test]
fn resume_push_com_pilha_invalida_decrementa_esp() {
    // push eax com esp não mapeado: o fault acontece na escrita, com esp
    // já decrementado de 4.
    let code = [0x50u8]; // push eax
    let regs = Registers {
        eax: 0xDEAD_BEEF,
        esp: 0x20000, // não mapeado
        ..Registers::default()
    };
    let (after, err) = step_once(&code, regs);
    assert!(err, "o push numa pilha inválida deve faltar");
    assert_eq!(after.esp, 0x20000 - 4, "o esp já foi decrementado no fault");
    assert_eq!(
        after.eip, 0x1001,
        "o eip já avançou para a próxima instrução"
    );
}

#[test]
fn resume_call_com_pilha_invalida_decrementa_esp() {
    // call rel32 com esp não mapeado: o push do retorno falta, esp decrementado.
    let code = [0xE8u8, 0x00, 0x00, 0x00, 0x00]; // call +0
    let regs = Registers {
        esp: 0x20000,
        ..Registers::default()
    };
    let (after, err) = step_once(&code, regs);
    assert!(err);
    assert_eq!(after.esp, 0x20000 - 4);
    assert_eq!(
        after.eip, 0x1005,
        "o call não desviou (o push faltou antes)"
    );
}

#[test]
fn resume_pop_com_pilha_invalida_mantem_esp() {
    // pop eax com esp não mapeado: a leitura falta antes de avançar o esp.
    let code = [0x58u8]; // pop eax
    let regs = Registers {
        esp: 0x20000,
        ..Registers::default()
    };
    let (after, err) = step_once(&code, regs);
    assert!(err);
    assert_eq!(after.esp, 0x20000, "o esp não avança se a leitura faltar");
    assert_eq!(after.eip, 0x1001);
}

#[test]
fn resume_ret_com_pilha_invalida_mantem_esp() {
    // ret com esp não mapeado: a leitura do retorno falta, esp inalterado.
    let code = [0xC3u8]; // ret
    let regs = Registers {
        esp: 0x20000,
        ..Registers::default()
    };
    let (after, err) = step_once(&code, regs);
    assert!(err);
    assert_eq!(after.esp, 0x20000);
    assert_eq!(after.eip, 0x1001);
}

#[test]
fn resume_leave_com_ebp_invalido() {
    // leave com ebp não mapeado: esp = ebp acontece antes da leitura, e
    // ebp fica inalterado (a leitura falta).
    let code = [0xC9u8]; // leave
    let regs = Registers {
        ebp: 0x20000,
        esp: STACK + 0x100,
        ..Registers::default()
    };
    let (after, err) = step_once(&code, regs);
    assert!(err);
    assert_eq!(after.esp, 0x20000, "o esp já é o ebp no fault");
    assert_eq!(after.ebp, 0x20000, "o ebp não muda se a leitura faltar");
}

#[test]
fn resume_add_mem_somente_leitura_falta_com_flags_novas() {
    // add [0x20000],eax numa região só de leitura: a leitura do destino
    // funciona, as flags são calculadas, e a escrita falta — com as flags
    // JÁ atualizadas (o interpretador as grava antes de escrever).
    let code = [0x01u8, 0x05, 0x00, 0x00, 0x02, 0x00]; // add [0x20000],eax
    let mut arena = arena_with(&code);
    // Região só de leitura em 0x20000 (com o valor 0).
    arena.map_region(0x20000, 0x1000, perms::READ).unwrap();
    let mut regs = Registers {
        eax: 0,
        eflags: 0,
        ..Registers::default()
    };
    regs.eip = CODE;
    let mut interp = emu_cpu::Interpreter::new();
    let err = interp.step(&mut regs, &mut arena).is_err();
    assert!(err, "a escrita numa região só de leitura deve faltar");
    // add 0+0: ZF=1 (bit 6), CF=0 (bit 0), SF=0, OF=0.
    assert_ne!(regs.eflags & 0x40, 0, "ZF deve estar setada (0+0)");
    assert_eq!(regs.eflags & 0x1, 0, "CF deve estar limpo");
}

#[test]
fn resume_fld_mem_invalida_nao_empilha() {
    // fld qword [0x90000000] (não mapeado): a leitura falta ANTES do push.
    // O precise resume do JIT depende disso — se o interpretador empilhasse
    // antes de ler, a reexecução empilharia duas vezes.
    let code = [0xDDu8, 0x05, 0x00, 0x00, 0x00, 0x90];
    let mut arena = arena_with(&code);
    let mut regs = Registers {
        eip: CODE,
        ..Registers::default()
    };
    let mut interp = emu_cpu::Interpreter::new();
    let err = interp.step(&mut regs, &mut arena).is_err();
    assert!(err, "o fld de memória inválida deve faltar");
    assert_eq!(interp.fpu.top, 0, "o push não aconteceu no fault");
    assert!(interp.fpu.is_empty(0), "st(0) continua vazio");
}

#[test]
fn resume_fstp_mem_invalida_nao_desempilha() {
    // fld qword [0x4000] (=1.5) ; fstp qword [0x90000000] (não mapeado):
    // a escrita falta ANTES do pop — o valor continua na pilha para a
    // reexecução.
    let code = [
        0xDDu8, 0x05, 0x00, 0x40, 0x00, 0x00, // fld qword [0x4000]
        0xDD, 0x1D, 0x00, 0x00, 0x00, 0x90, // fstp qword [0x90000000]
    ];
    let mut arena = arena_with(&code);
    arena
        .map_region(0x4000, 0x1000, perms::READ | perms::WRITE)
        .unwrap();
    arena.write(0x4000, &1.5f64.to_le_bytes()).unwrap();
    let mut regs = Registers {
        eip: CODE,
        ..Registers::default()
    };
    let mut interp = emu_cpu::Interpreter::new();
    // Passo 1: fld (ok).
    assert!(interp.step(&mut regs, &mut arena).is_ok());
    assert_eq!(interp.fpu.top, 7, "um push: top 0 -> 7");
    assert_eq!(interp.fpu.st(0), 1.5);
    // Passo 2: fstp para memória inválida (falta).
    let err = interp.step(&mut regs, &mut arena).is_err();
    assert!(err, "o fstp para memória inválida deve faltar");
    assert_eq!(interp.fpu.top, 7, "o pop não aconteceu no fault");
    assert_eq!(interp.fpu.st(0), 1.5, "o valor continua na pilha");
}
