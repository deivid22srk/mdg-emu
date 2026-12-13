//! Testes de integração: `ClipCursor` (USER32).
//!
//! O Bob Esponja (sb4.exe) chama `ClipCursor` ao entrar no loop
//! principal (helper 0x421590, slot IAT [0x4681b0], retorno 0x4215b7):
//! monta o RECT {left=2, top=2, right=798, bottom=598} — a janela
//! 800×600 do jogo — via `SetRect` (slot [0x4681bc]) e o passa ao
//! `ClipCursor`. O retorno é IGNORADO: a instrução após o `call`
//! (0x4215b7) é `add $0x10,%esp; ret`, e o chamador (0x421574)
//! sobrescreve `%eax` com `mov $0x1,%eax` antes de retornar.
//! `BOOL ClipCursor(const RECT *lpRect)`, stdcall, 1 arg; NULL libera
//! o clip. O HLE devolve TRUE (1) sempre e guarda o retângulo em
//! `CLIP_RECT` — sem cursor real headless, é só estado.

use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000;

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

/// Escreve um RECT {left, top, right, bottom} no scratch e devolve o
/// endereço.
fn write_rect(m: &mut emu_core::Machine, left: u32, top: u32, right: u32, bottom: u32) -> u32 {
    m.mem.write_u32(SCRATCH, left).unwrap();
    m.mem.write_u32(SCRATCH + 4, top).unwrap();
    m.mem.write_u32(SCRATCH + 8, right).unwrap();
    m.mem.write_u32(SCRATCH + 12, bottom).unwrap();
    SCRATCH
}

#[test]
fn clip_cursor_com_rect_devolve_true() {
    let mut m = new_machine();
    // A chamada exata do jogo: RECT {2, 2, 798, 598}.
    let rect = write_rect(&mut m, 2, 2, 798, 598);
    assert_eq!(call(&mut m, "user32.dll", "ClipCursor", &[rect]), 1);
    // Outro retângulo também devolve TRUE (o estado é sobrescrito).
    let rect2 = write_rect(&mut m, 0, 0, 1024, 768);
    assert_eq!(call(&mut m, "user32.dll", "ClipCursor", &[rect2]), 1);
}

#[test]
fn clip_cursor_null_libera_e_devolve_true() {
    let mut m = new_machine();
    // Primeiro confina, depois libera com NULL — ambos devolvem TRUE.
    let rect = write_rect(&mut m, 2, 2, 798, 598);
    assert_eq!(call(&mut m, "user32.dll", "ClipCursor", &[rect]), 1);
    assert_eq!(call(&mut m, "user32.dll", "ClipCursor", &[0]), 1);
}
