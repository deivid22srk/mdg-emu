//! Teste de integração: arrasto do clique de mouse de teste
//! (`EMU_MOUSE_CLICK=x,y,n,after,button,destx,desty`).
//!
//! Usar item no Bob Esponja (sb4.exe) é ARRASTO, não clique: o
//! WM_LBUTTONDOWN no slot do inventário marca o item como segurado
//! (tipo 4, função 0x4101d0) e o WM_LBUTTONUP fora do inventário
//! dispara o `use` (0x40fef0 devolve o item, 0x40e2a0 enfileira o
//! comando no hotspot). Soltar no próprio slot cancela (tipo 3,
//! 0x410170) e o hover fora do slot limpa a seleção (0x410360) —
//! por isso clique no slot + clique no baú sempre recusava
//! (`sbbedroomyaa`) nas chains F18. Com destino, a sequência é
//! MOVE origem → DOWN origem → MOVE destino (MK_LBUTTON) → UP
//! destino.
//!
//! Arquivo separado dos outros `win32_mouse_click*.rs`: o alvo
//! parseado é um `OnceLock` por processo e a env difere.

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

#[test]
fn drag_target_moves_with_button_down_and_releases_at_dest() {
    std::env::remove_var("EMU_AUTOENTER");
    // Arrasta do slot do inventário (400,58) até o baú (665,430).
    std::env::set_var("EMU_MOUSE_CLICK", "400,58,1,0,0,665,430");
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
    // Coleta (mensagem, wParam, x, y) dos eventos de mouse entregues.
    let mut events = Vec::new();
    for _ in 0..200 {
        let ret = call(&mut m, "USER32.dll", "PeekMessageA", &[SCRATCH, 0, 0, 0, 1]);
        if ret == 0 {
            continue;
        }
        let message = m.mem.read_u32(SCRATCH + 4).unwrap();
        let wparam = m.mem.read_u32(SCRATCH + 8).unwrap();
        let lparam = m.mem.read_u32(SCRATCH + 12).unwrap();
        if (0x0200..=0x0208).contains(&message) {
            events.push((message, wparam, lparam & 0xFFFF, lparam >> 16));
        }
    }
    // Sequência completa do arrasto, nesta ordem.
    let expected = [
        (0x0200, 0, 400, 58),       // MOVE origem
        (0x0201, 0x0001, 400, 58),  // DOWN origem (MK_LBUTTON)
        (0x0200, 0x0001, 665, 430), // MOVE destino, botão pressionado
        (0x0202, 0, 665, 430),      // UP destino
    ];
    assert_eq!(events, expected, "arrasto não disparou como esperado");
}
