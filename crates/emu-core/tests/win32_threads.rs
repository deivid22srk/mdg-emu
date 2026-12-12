//! Testes de integração: SuspendThread/ResumeThread reais (round 7).
//!
//! `SuspendThread` incrementa o contador de suspensão da thread e devolve
//! o valor anterior (0xFFFFFFFF se o handle é inválido); `ResumeThread`
//! decrementa e devolve o anterior (0 se já era 0). O escalonador não
//! roda uma thread com o contador > 0. O pseudo-handle -2
//! (`GetCurrentThread()`) é a thread atual.

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000;
const CNT_A: u32 = SCRATCH;
const CNT_B: u32 = SCRATCH + 4;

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
    // stack_top = STACK (como win32_heap_free): o start() mapeia
    // stack_top-0x10000..stack_top, sem sobrepor a região STACK.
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

/// Mapeia a região de código (0x1000..0x3000, sem sobreposição) e escreve
/// os três trechos: main (`jmp $`), worker A e worker B.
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
    // Main em 0x1000: `jmp $` (EB FE).
    m.mem.write(0x1000, &[0xEB, 0xFE]).unwrap();
    // Worker A em 0x1100: inc dword [CNT_A]; jmp 0x1100.
    m.mem
        .write(0x1100, &[0xFF, 0x05, 0x00, 0x00, 0x31, 0x00, 0xEB, 0xF8])
        .unwrap();
    // Worker B em 0x1110: inc dword [CNT_B]; jmp 0x1110.
    m.mem
        .write(0x1110, &[0xFF, 0x05, 0x04, 0x00, 0x31, 0x00, 0xEB, 0xF8])
        .unwrap();
}

#[test]
fn suspend_unknown_handle_returns_minus_one() {
    let mut m = new_machine();
    let r = call(&mut m, "kernel32.dll", "SuspendThread", &[0x9999]);
    assert_eq!(r, 0xFFFF_FFFF);
    assert_eq!(m.last_error(), 6); // ERROR_INVALID_HANDLE
}

#[test]
fn resume_unknown_handle_returns_minus_one() {
    let mut m = new_machine();
    let r = call(&mut m, "kernel32.dll", "ResumeThread", &[0x9999]);
    assert_eq!(r, 0xFFFF_FFFF);
    assert_eq!(m.last_error(), 6); // ERROR_INVALID_HANDLE
}

#[test]
fn suspend_resume_counts() {
    let mut m = new_machine();
    // Cria uma worker (não roda — só existe no escalonador).
    let h = m.spawn_thread(0x1100, 0);
    assert_ne!(h, 0);
    assert_ne!(h, 0xFFFF_FFFF);
    // Suspende 2×: devolve 0, depois 1.
    assert_eq!(call(&mut m, "kernel32.dll", "SuspendThread", &[h]), 0);
    assert_eq!(call(&mut m, "kernel32.dll", "SuspendThread", &[h]), 1);
    assert_eq!(m.threads[1].suspend_count, 2);
    // Retoma 3×: devolve 2, 1, 0; a 4ª devolve 0 sem mudar nada.
    assert_eq!(call(&mut m, "kernel32.dll", "ResumeThread", &[h]), 2);
    assert_eq!(call(&mut m, "kernel32.dll", "ResumeThread", &[h]), 1);
    assert_eq!(call(&mut m, "kernel32.dll", "ResumeThread", &[h]), 0);
    assert_eq!(call(&mut m, "kernel32.dll", "ResumeThread", &[h]), 0);
    assert_eq!(m.threads[1].suspend_count, 0);
}

#[test]
fn suspend_current_thread_pseudo_handle() {
    let mut m = new_machine();
    // GetCurrentThread() = -2: suspende a própria main.
    assert_eq!(
        call(&mut m, "kernel32.dll", "SuspendThread", &[0xFFFF_FFFE]),
        0
    );
    assert_eq!(m.threads[0].suspend_count, 1);
    assert_eq!(
        call(&mut m, "kernel32.dll", "ResumeThread", &[0xFFFF_FFFE]),
        1
    );
    assert_eq!(m.threads[0].suspend_count, 0);
}

#[test]
fn suspended_thread_is_skipped_by_scheduler() {
    let mut m = new_machine();
    write_code(&mut m);
    // A main já está em 0x1000 (start); cria as workers.
    let _ha = m.spawn_thread(0x1100, 0);
    let hb = m.spawn_thread(0x1110, 0);
    // Suspende B antes de rodar.
    assert_eq!(call(&mut m, "kernel32.dll", "SuspendThread", &[hb]), 0);
    // O helper de call mexeu no esp; restaura o da main antes do run.
    m.regs.esp = STACK;
    // 200k instruções = 10 fatias de 20k; A e a main se alternam.
    let res = m.run(200_000);
    assert!(res.is_err(), "o budget devia esgotar (loop infinito)");
    let ca = m.mem.read_u32(CNT_A).unwrap();
    let cb = m.mem.read_u32(CNT_B).unwrap();
    assert!(ca > 1000, "A devia ter contado muito: ca={ca}");
    assert_eq!(cb, 0, "B suspensa não devia ter rodado: cb={cb}");
    assert_eq!(m.threads[2].suspend_count, 1);
}

/// Regressão (sb4.exe): thread que retorna na primeira fatia — ao cair
/// na sentinela o escalonador tem que trocar para a main na mesma
/// iteração, sem buscar instrução em 0xDEAD_1000. Worker: `inc [CNT_A];
/// ret` (conta exatamente 1 vez e termina); main: `jmp $`.
#[test]
fn terminated_thread_switches_back_without_executing_sentinel() {
    let mut m = new_machine();
    m.mem
        .map_region(
            0x1000,
            0x2000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        )
        .unwrap();
    m.mem.write(0x1000, &[0xEB, 0xFE]).unwrap(); // main: jmp $
    // Worker em 0x1100: inc dword [CNT_A] ; ret
    m.mem
        .write(0x1100, &[0xFF, 0x05, 0x00, 0x00, 0x31, 0x00, 0xC3])
        .unwrap();
    let _h = m.spawn_thread(0x1100, 0);
    m.regs.esp = STACK;
    let res = m.run(200_000);
    let err = res.unwrap_err().to_string();
    assert!(
        err.contains("orçamento"),
        "devia esgotar o orçamento na main, não faltar na sentinela: {err}"
    );
    assert_eq!(m.mem.read_u32(CNT_A).unwrap(), 1);
    assert_eq!(m.threads[1].state, 2, "worker devia constar terminada");
}
