//! Testes de integração: timeSetEvent com disparo real do callback
//! (round 7).
//!
//! `timeSetEvent` cria um timer multimídia e o callback (`TimeProc`)
//! dispara do loop principal quando o relógio virtual passa do período.
//! `TIME_ONESHOT` dispara 1×, `TIME_PERIODIC` repete,
//! `TIME_CALLBACK_EVENT_SET/PULSE` sinaliza/pulsa um evento em vez de
//! chamar uma função.

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000;
const CNT: u32 = SCRATCH;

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
    // Simula um jogo já rodando (após o 1º frame): o disparo do timer
    // só acontece depois do 1º frame (o SND do Batman não está pronto
    // durante o init — ver lib.rs `fire_due_timers`).
    m.frames = 1;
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

/// Main em 0x1000 (`jmp $`) + callback em 0x1100
/// (`inc dword [CNT]; ret`).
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
    m.mem.write(0x1000, &[0xEB, 0xFE]).unwrap();
    // inc dword [0x310000]; ret
    m.mem
        .write(0x1100, &[0xFF, 0x05, 0x00, 0x00, 0x31, 0x00, 0xC3])
        .unwrap();
}

fn time_set_event(m: &mut emu_core::Machine, delay: u32, cb: u32, user: u32, flags: u32) -> u32 {
    // timeSetEvent(uDelay, uResolution, lpTimeProc, dwUser, fuEvent)
    // é winmm.dll.
    call(m, "winmm.dll", "timeSetEvent", &[delay, 0, cb, user, flags])
}

fn time_kill_event(m: &mut emu_core::Machine, id: u32) -> u32 {
    call(m, "winmm.dll", "timeKillEvent", &[id])
}

#[test]
fn time_set_event_returns_id_and_kill_works() {
    let mut m = new_machine();
    let id = time_set_event(&mut m, 100, 0, 0x42, 0);
    assert_ne!(id, 0, "o id do timer não pode ser 0");
    // Cancela: TIMERR_NOERROR (0); de novo: TIMERR_NOCANDO (97).
    assert_eq!(time_kill_event(&mut m, id), 0);
    assert_eq!(time_kill_event(&mut m, id), 97);
    assert_eq!(time_kill_event(&mut m, 9999), 97);
}

#[test]
fn oneshot_timer_fires_callback_once() {
    let mut m = new_machine();
    write_code(&mut m);
    let id = time_set_event(&mut m, 1, 0x1100, 0, 0);
    assert_ne!(id, 0);
    m.regs.esp = STACK;
    // Gate por frames (Batman): o callback só dispara depois que o
    // jogo apresentou TIMER_MIN_FRAMES_AFTER_CREATION frames desde a
    // criação do timer. O teste simula um jogo já rodando avançando
    // os frames manualmente (o loop `jmp $` não apresenta frames).
    m.frames += 11;
    // 10k instruções ≈ 3,3 ms virtuais; o timer de 1 ms dispara 1×.
    let _ = m.run(10_000);
    assert_eq!(
        m.mem.read_u32(CNT).unwrap(),
        1,
        "o callback devia ter disparado 1×"
    );
    // E não dispara de novo (oneshot foi removido).
    let _ = m.run(10_000);
    assert_eq!(m.mem.read_u32(CNT).unwrap(), 1);
}

/// O gate por frames segura o 1º disparo: o timer não dispara
/// enquanto o jogo não apresentou frames suficientes desde a criação
/// (é o que protege o SND init do Batman), e dispara assim que o
/// gate abre.
#[test]
fn timer_gate_holds_first_fire_until_frames_advance() {
    let mut m = new_machine();
    // Fase 6 (ACHADO-042): o gate é do perfil de compatibilidade do
    // Batman, não de todo jogo.
    m.module_path = "C:\\Data\\Batman.exe".to_string();
    write_code(&mut m);
    let _id = time_set_event(&mut m, 1, 0x1100, 0, 0);
    m.regs.esp = STACK;
    // Tempo virtual suficiente para o timer vencer (10k insn ≈ 3,3 ms),
    // mas frames parado em 1: o callback NÃO pode disparar.
    let _ = m.run(10_000);
    assert_eq!(
        m.mem.read_u32(CNT).unwrap(),
        0,
        "o callback não devia disparar com o gate fechado"
    );
    // Avança os frames para além do gate: agora dispara.
    m.frames += 11;
    let _ = m.run(10_000);
    assert_eq!(
        m.mem.read_u32(CNT).unwrap(),
        1,
        "o callback devia disparar com o gate aberto"
    );
}

#[test]
fn periodic_timer_fires_multiple_times() {
    let mut m = new_machine();
    write_code(&mut m);
    let id = time_set_event(&mut m, 1, 0x1100, 0, 1); // TIME_PERIODIC
    assert_ne!(id, 0);
    m.regs.esp = STACK;
    // Gate por frames (ver oneshot): avança os frames para abrir o gate.
    m.frames += 11;
    // 30k instruções ≈ 10 ms virtuais; o timer de 1 ms dispara ~10×.
    let _ = m.run(30_000);
    let c = m.mem.read_u32(CNT).unwrap();
    assert!(
        (5..=15).contains(&c),
        "o callback periódico devia ter disparado ~10×, disparou {c}×"
    );
    // Cancela e confirma que para de disparar.
    assert_eq!(time_kill_event(&mut m, id), 0);
    m.regs.esp = STACK;
    let _ = m.run(30_000);
    assert_eq!(
        m.mem.read_u32(CNT).unwrap(),
        c,
        "após o kill não devia disparar mais"
    );
}

#[test]
fn event_set_timer_signals_event() {
    let mut m = new_machine();
    write_code(&mut m);
    // CreateEventA(attrs=0, manualReset=0, initialState=0, name=0).
    let ev = call(&mut m, "kernel32.dll", "CreateEventA", &[0, 0, 0, 0]);
    assert_ne!(ev, 0);
    // timeSetEvent(1ms, ..., lpTimeProc=ev, ..., TIME_CALLBACK_EVENT_SET=0x10).
    let id = time_set_event(&mut m, 1, ev, 0, 0x10);
    assert_ne!(id, 0);
    m.regs.esp = STACK;
    // Gate por frames (ver oneshot): avança os frames para abrir o gate.
    m.frames += 11;
    let _ = m.run(10_000);
    // O evento foi sinalizado: WaitForSingleObject(h, 0) = WAIT_OBJECT_0.
    assert_eq!(
        call(&mut m, "kernel32.dll", "WaitForSingleObject", &[ev, 0]),
        0
    );
}
