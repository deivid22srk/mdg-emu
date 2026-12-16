//! Testes de integração: SEH (`_XcptFilter` / `_except_handler3`, round 7).
//!
//! `_XcptFilter` devolve EXECUTE_HANDLER (1) para códigos de hardware e
//! CONTINUE_SEARCH (0) para os demais. `_except_handler3` percorre a
//! scope table MSVC (SEH3): avalia os filtros (constante ou função do
//! guest), roda os `__finally` na unwind, e transfere o controle para o
//! handler escrevendo Context.Eip/Ebp (o `dispatch_exception` aplica).

use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000;
const SCOPE: u32 = SCRATCH; // scope table (12 bytes/entrada)
const FRAME: u32 = SCRATCH + 0x100; // MSVCRT_EXCEPTION_FRAME
const REC: u32 = SCRATCH + 0x200; // EXCEPTION_RECORD
const CTX: u32 = SCRATCH + 0x300; // CONTEXT (0x2CC bytes)
const CNT: u32 = SCRATCH + 0x1000; // contador dos handlers do guest
const FRAME_EBP: u32 = 0x0030_0000;

fn new_machine() -> emu_core::Machine {
    let mut m = emu_core::Machine::new().unwrap();
    m.mem
        .map_region(
            STACK,
            0x3000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.mem
        .map_region(
            SCRATCH,
            0x3000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, STACK);
    m
}

/// Chama um handler HLE com os argumentos na pilha ([ret][args...]).
fn call(m: &mut emu_core::Machine, dll: &str, name: &str, args: &[u32]) -> u32 {
    let mut sp = STACK;
    for &v in args.iter().rev() {
        sp -= 4;
        m.mem.write_u32(sp, v).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    let f = m.hle.resolve(dll, name).unwrap().handler;
    f(m).unwrap()
}

/// Código do guest em 0x1000 (size 0x2000):
/// - 0x1100: filtro que devolve 0 (CONTINUE_SEARCH): `mov eax, 0; ret`.
/// - 0x1110: filtro que devolve -1 (CONTINUE_EXECUTION): `mov eax, -1; ret`.
/// - 0x1120: `__finally` que incrementa CNT: `inc dword [CNT]; ret`.
fn write_code(m: &mut emu_core::Machine) {
    m.mem
        .map_region(
            0x1000,
            0x2000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        )
        .unwrap();
    m.mem
        .write(0x1100, &[0xB8, 0x00, 0x00, 0x00, 0x00, 0xC3])
        .unwrap();
    m.mem
        .write(0x1110, &[0xB8, 0xFF, 0xFF, 0xFF, 0xFF, 0xC3])
        .unwrap();
    m.mem
        .write(0x1120, &[0xFF, 0x05, 0x00, 0x10, 0x31, 0x00, 0xC3])
        .unwrap();
}

/// Escreve uma entrada da scope table: {EnclosingLevel, Filter, Handler}.
fn write_entry(m: &mut emu_core::Machine, i: u32, enclosing: i32, filter: u32, handler: u32) {
    let e = SCOPE + i * 12;
    m.mem.write_u32(e, enclosing as u32).unwrap();
    m.mem.write_u32(e + 4, filter).unwrap();
    m.mem.write_u32(e + 8, handler).unwrap();
}

/// Escreve o frame SEH: {Next, Handler, ScopeTable, TryLevel, _ebp}.
fn write_frame(m: &mut emu_core::Machine, trylevel: i32) {
    m.mem.write_u32(FRAME, 0xFFFF_FFFF).unwrap();
    m.mem.write_u32(FRAME + 4, 0).unwrap();
    m.mem.write_u32(FRAME + 8, SCOPE).unwrap();
    m.mem.write_u32(FRAME + 12, trylevel as u32).unwrap();
    m.mem.write_u32(FRAME + 16, FRAME_EBP).unwrap();
}

/// Escreve o EXCEPTION_RECORD: {Code, Flags, ...}.
fn write_rec(m: &mut emu_core::Machine, code: u32, flags: u32) {
    m.mem.write_u32(REC, code).unwrap();
    m.mem.write_u32(REC + 4, flags).unwrap();
    m.mem.write_u32(REC + 8, 0).unwrap();
    m.mem.write_u32(REC + 12, 0).unwrap();
    m.mem.write_u32(REC + 16, 0).unwrap();
    // CONTEXT zerado (o handler escreve Eip/Ebp nele).
    for i in 0..(0x2CC / 4) {
        m.mem.write_u32(CTX + i as u32 * 4, 0).unwrap();
    }
}

fn except_handler3(m: &mut emu_core::Machine) -> u32 {
    call(m, "msvcrt.dll", "_except_handler3", &[REC, FRAME, CTX, 0])
}

#[test]
fn xcpt_filter_hardware_codes_execute_handler() {
    let mut m = new_machine();
    for code in [
        0xC000_0005, // ACCESS_VIOLATION
        0x8000_0003, // BREAKPOINT
        0xC000_00FD, // STACK_OVERFLOW
        0xC000_0094, // INT_DIVIDE_BY_ZERO
        0xC000_008E, // FLT_DIVIDE_BY_ZERO
        0xC000_001D, // ILLEGAL_INSTRUCTION
    ] {
        assert_eq!(
            call(&mut m, "msvcrt.dll", "_XcptFilter", &[code, 0]),
            1,
            "_XcptFilter({code:#x}) devia ser EXECUTE_HANDLER (1)"
        );
    }
}

#[test]
fn xcpt_filter_other_codes_continue_search() {
    let mut m = new_machine();
    for code in [
        0xE06D_7363, // exceção C++
        0x1234_5678, // código qualquer de RaiseException
        0x0000_0000,
    ] {
        assert_eq!(
            call(&mut m, "msvcrt.dll", "_XcptFilter", &[code, 0]),
            0,
            "_XcptFilter({code:#x}) devia ser CONTINUE_SEARCH (0)"
        );
    }
}

#[test]
fn except_handler3_constant_filter_transfers() {
    let mut m = new_machine();
    write_entry(&mut m, 0, -1, 1, 0x1200); // filter=1 (EXECUTE_HANDLER)
    write_frame(&mut m, 0);
    write_rec(&mut m, 0xC000_0005, 0);
    assert_eq!(except_handler3(&mut m), 1);
    assert_eq!(m.mem.read_u32(CTX + 0xB8).unwrap(), 0x1200);
    assert_eq!(m.mem.read_u32(CTX + 0xB4).unwrap(), FRAME_EBP);
    assert_eq!(m.mem.read_u32(FRAME + 12).unwrap(), 0xFFFF_FFFF); // trylevel = -1
}

#[test]
fn except_handler3_function_filter_continue_search_then_match() {
    let mut m = new_machine();
    write_code(&mut m);
    // Nível 0: filtro do guest (devolve 0 = CONTINUE_SEARCH).
    write_entry(&mut m, 0, 1, 0x1100, 0x1200);
    // Nível 1: constante EXECUTE_HANDLER.
    write_entry(&mut m, 1, -1, 1, 0x1300);
    write_frame(&mut m, 0);
    write_rec(&mut m, 0xC000_0005, 0);
    assert_eq!(except_handler3(&mut m), 1);
    assert_eq!(m.mem.read_u32(CTX + 0xB8).unwrap(), 0x1300);
    assert_eq!(m.mem.read_u32(FRAME + 12).unwrap(), 0xFFFF_FFFF);
}

#[test]
fn except_handler3_finally_runs_on_execute_handler() {
    let mut m = new_machine();
    write_code(&mut m);
    // Nível 0: __finally (filter=0) — roda na unwind do nível 1.
    write_entry(&mut m, 0, 1, 0, 0x1120);
    // Nível 1: constante EXECUTE_HANDLER.
    write_entry(&mut m, 1, -1, 1, 0x1300);
    write_frame(&mut m, 0);
    write_rec(&mut m, 0xC000_0005, 0);
    assert_eq!(except_handler3(&mut m), 1);
    assert_eq!(
        m.mem.read_u32(CNT).unwrap(),
        1,
        "o __finally devia ter rodado 1×"
    );
    assert_eq!(m.mem.read_u32(CTX + 0xB8).unwrap(), 0x1300);
}

#[test]
fn except_handler3_unwind_phase_runs_finally() {
    let mut m = new_machine();
    write_code(&mut m);
    write_entry(&mut m, 0, -1, 0, 0x1120); // __finally
    write_frame(&mut m, 0);
    write_rec(&mut m, 0xC000_0005, 2); // EXCEPTION_UNWINDING
    assert_eq!(except_handler3(&mut m), 1);
    assert_eq!(
        m.mem.read_u32(CNT).unwrap(),
        1,
        "o __finally devia ter rodado na unwind"
    );
}

#[test]
fn except_handler3_filter_continue_execution() {
    let mut m = new_machine();
    write_code(&mut m);
    // Filtro do guest que devolve -1 (CONTINUE_EXECUTION).
    write_entry(&mut m, 0, -1, 0x1110, 0x1200);
    write_frame(&mut m, 0);
    write_rec(&mut m, 0xC000_0005, 0);
    assert_eq!(
        except_handler3(&mut m),
        0,
        "devia ser CONTINUE_EXECUTION (0)"
    );
    // Sem transferência: o CONTEXT não foi tocado.
    assert_eq!(m.mem.read_u32(CTX + 0xB8).unwrap(), 0);
}

#[test]
fn raise_exception_dispatches_to_except_handler3() {
    let mut m = new_machine();
    write_entry(&mut m, 0, -1, 1, 0x1200);
    write_frame(&mut m, 0);
    // FS:[0] aponta para o frame, cujo Handler é o thunk de _except_handler3.
    // (Numa máquina de teste nenhum PE foi carregado, então o thunk ainda
    // não existe: registra um — o interpretador despacha o eip do thunk
    // para o handler HLE.)
    let thunk = m.thunks.register("msvcrt.dll", "_except_handler3");
    m.mem.write_u32(FRAME + 4, thunk).unwrap();
    m.mem.write_u32(m.teb_base, FRAME).unwrap();
    // RaiseException(0xC0000005, 0, 0, 0): o dispatch acha o handler e
    // transfere o controle (eip=0x1200, ebp=FRAME_EBP).
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "RaiseException",
            &[0xC000_0005, 0, 0, 0]
        ),
        0
    );
    assert_eq!(m.regs.eip, 0x1200);
    assert_eq!(m.regs.ebp, FRAME_EBP);
}
