//! Testes de integração: `GetKeyState(VK_LBUTTON)` segue o botão do
//! mouse injetado (`EMU_MOUSE_CLICK`).
//!
//! Follow-up da F11: `GetKeyState(VK_LBUTTON)` devolvia sempre 0 — o
//! handler existia (`auto_key_state`) e só faltava o estado do botão.
//! Agora o DOWN postado marca `MOUSE_LBUTTON_DOWN` e o UP o solta, e o
//! `GetKeyState(0x01)` devolve 0x8000 enquanto o botão está pressionado.
//!
//! Arquivo separado do `win32_mouse_click.rs` e do
//! `win32_mouse_click_late.rs`: o alvo parseado é um `OnceLock` por
//! processo e a env difere — no mesmo binário os testes repartiriam o
//! parse entre si.

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000; // struct MSG (28 bytes) em SCRATCH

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
    m.set_main_hwnd(0x10000);
    m
}

/// Um `PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE)`; devolve
/// `Some((message, wparam, lparam))` quando a fila entregou algo.
fn peek(m: &mut emu_core::Machine) -> Option<(u32, u32, u32)> {
    let ret = call(m, "USER32.dll", "PeekMessageA", &[SCRATCH, 0, 0, 0, 1]);
    if ret == 0 {
        return None;
    }
    let message = m.mem.read_u32(SCRATCH + 4).unwrap();
    let wparam = m.mem.read_u32(SCRATCH + 8).unwrap();
    let lparam = m.mem.read_u32(SCRATCH + 12).unwrap();
    Some((message, wparam, lparam))
}

fn get_key_state(m: &mut emu_core::Machine, vk: u32) -> u32 {
    call(m, "USER32.dll", "GetKeyState", &[vk])
}

#[test]
fn get_key_state_lbutton_follows_injected_click() {
    std::env::remove_var("EMU_AUTOENTER");
    std::env::set_var("EMU_MOUSE_CLICK", "600,310");
    let mut m = new_machine();
    // Antes de qualquer clique o botão está solto.
    assert_eq!(get_key_state(&mut m, 0x01), 0);
    // Espia até o DOWN (resto 17 do ciclo de 32 Peeks).
    let mut saw_down = false;
    for _ in 0..100 {
        if let Some(msg) = peek(&mut m) {
            if msg.0 == 0x0201 {
                saw_down = true;
                break;
            }
        }
    }
    assert!(saw_down, "WM_LBUTTONDOWN não apareceu em 100 Peeks");
    // O DOWN foi postado (e devolvido) por este Peek — o botão está
    // pressionado agora: GetKeyState(VK_LBUTTON) = 0x8000.
    assert_eq!(
        get_key_state(&mut m, 0x01),
        0x8000,
        "VK_LBUTTON não marcou pressionado após o DOWN"
    );
    // O próximo Peek posta (e devolve) o UP — o botão solta.
    let up = peek(&mut m).expect("sem mensagem no Peek após o DOWN");
    assert_eq!(up.0, 0x0202, "esperava WM_LBUTTONUP após o DOWN: {up:?}");
    assert_eq!(
        get_key_state(&mut m, 0x01),
        0,
        "VK_LBUTTON seguiu pressionado após o UP"
    );
    // O VK_RETURN continua 0 sem AUTOENTER (o fix não mudou o teclado).
    assert_eq!(get_key_state(&mut m, 0x0D), 0);
}
