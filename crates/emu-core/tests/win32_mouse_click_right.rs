//! Teste de integração: botão do clique de mouse de teste
//! (`EMU_MOUSE_CLICK=x,y,n,after,button`).
//!
//! O inventário do Bob Esponja (sb4.exe) abre com o botão DIREITO
//! (readme do jogo: "Right Button: Inventory"; a tecla I também, mas
//! o `EMU_FAKE_KEYS` não abriu a barra no run real). Sem um alvo de
//! botão direito a cadeia do capítulo 1 não seleciona a espátula e o
//! baú recusa — o roteiro até Conch Street fica trancado. O 5º
//! componente do alvo é o botão: 0 = esquerdo (padrão, formato
//! antigo intacto), 1 = direito, 2 = meio.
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
fn right_and_middle_click_targets_fire() {
    std::env::remove_var("EMU_AUTOENTER");
    // Esquerdo no formato antigo (sem button), direito e meio no novo.
    std::env::set_var(
        "EMU_MOUSE_CLICK",
        "100,200,1;300,200,1,0,1;500,200,1,0,2",
    );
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
    // Coleta (mensagem, wParam, x) dos DOWN/UP de botão entregues.
    let mut events = Vec::new();
    for _ in 0..200 {
        let ret = call(&mut m, "USER32.dll", "PeekMessageA", &[SCRATCH, 0, 0, 0, 1]);
        if ret == 0 {
            continue;
        }
        let message = m.mem.read_u32(SCRATCH + 4).unwrap();
        let wparam = m.mem.read_u32(SCRATCH + 8).unwrap();
        let lparam = m.mem.read_u32(SCRATCH + 12).unwrap();
        if (0x0201..=0x0208).contains(&message) {
            events.push((message, wparam, lparam & 0xFFFF));
        }
    }
    // Esquerdo: WM_LBUTTONDOWN (MK_LBUTTON) + UP em x=100.
    assert!(
        events.contains(&(0x0201, 0x0001, 100)) && events.contains(&(0x0202, 0, 100)),
        "clique esquerdo (formato antigo) quebrou: {events:?}"
    );
    // Direito: WM_RBUTTONDOWN (MK_RBUTTON) + WM_RBUTTONUP em x=300.
    assert!(
        events.contains(&(0x0204, 0x0002, 300)) && events.contains(&(0x0205, 0, 300)),
        "clique direito não disparou: {events:?}"
    );
    // Meio: WM_MBUTTONDOWN (MK_MBUTTON) + WM_MBUTTONUP em x=500.
    assert!(
        events.contains(&(0x0207, 0x0010, 500)) && events.contains(&(0x0208, 0, 500)),
        "clique do meio não disparou: {events:?}"
    );
}
