//! Teste de integração: o terceiro componente de `EMU_MOUSE_CLICK`
//! (`x,y,n`) limita o nº de sequências MOVE→DOWN→UP.
//!
//! Arquivo separado de `win32_mouse_click.rs` de propósito: o alvo é
//! parseado uma vez por processo (`OnceLock`) — os dois arquivos são
//! binários de teste distintos, então cada um vê só o seu valor de env.
//! Aqui `600,310,1`: exatamente UMA sequência em 100 Peeks (o ciclo 0,
//! em n=16/17/18); os ciclos 1..3 (n=48/49/50, 80/81/82) já não disparam.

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

#[test]
fn mouse_click_count_limits_sequences_to_one() {
    std::env::remove_var("EMU_AUTOENTER");
    std::env::set_var("EMU_MOUSE_CLICK", "600,310,1");
    let mut m = new_machine();
    let mut msgs = Vec::new();
    for _ in 0..100 {
        if let Some(msg) = peek(&mut m) {
            msgs.push(msg);
        }
    }
    // 100 Peeks cobrem os ciclos 0..3; com limite 1 só o ciclo 0 dispara.
    assert_eq!(
        msgs.iter().filter(|m| m.0 == 0x0200).count(),
        1,
        "MOVE deveria aparecer 1×: {msgs:?}"
    );
    assert_eq!(
        msgs.iter().filter(|m| m.0 == 0x0201).count(),
        1,
        "DOWN deveria aparecer 1×: {msgs:?}"
    );
    assert_eq!(
        msgs.iter().filter(|m| m.0 == 0x0202).count(),
        1,
        "UP deveria aparecer 1×: {msgs:?}"
    );
    let lp = (310u32 << 16) | 600u32;
    assert!(msgs.iter().all(|m| m.2 == lp), "lParam errado: {msgs:?}");
}
