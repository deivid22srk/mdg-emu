//! Testes de integração: a injeção de clique de mouse (`EMU_MOUSE_CLICK`)
//! em `PeekMessageA`.
//!
//! O Bob Esponja (sb4.exe) NÃO usa DirectInput — não importa dinput8.dll
//! nem GetCursorPos/GetAsyncKeyState. O mouse chega por mensagens: o
//! WndProc (0x420160) trata WM_MOUSEMOVE (0x200) em 0x4204d7 (lParam →
//! globais [0x47003c]/[0x470040], a posição do cursor) e WM_LBUTTONDOWN
//! (0x201) em 0x420565 → 0x41c5e0(wParam, lParam), o hit-test do menu
//! (0x41db80) com as coordenadas do lParam. A injeção posta a sequência
//! MOVE → DOWN → UP em três Peeks consecutivos (resto 16/17/18 de um
//! ciclo de 32 Peeks — cadência medida: ~150 Peeks por 250M insn no
//! menu, então o ciclo de 256 do AUTOENTER só dispararia aos ~335M).
//! O lParam carrega (y << 16) | x, e o DOWN leva wParam=1 (MK_LBUTTON).
//!
//! O MOVE injetado também atualiza a posição do cursor do sistema
//! (`GetCursorPos`): um movimento real do mouse move os dois, e um
//! jogo que faz polling de `GetCursorPos` para o hover via o cursor
//! preso no centro do display depois de um clique injetado (F16; o
//! sb4.exe em si usa o lParam, mas o contrato é do Windows).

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

/// Coleta as mensagens entregues por até `n` Peeks.
fn collect(n: usize) -> Vec<(u32, u32, u32)> {
    std::env::remove_var("EMU_AUTOENTER");
    std::env::set_var("EMU_MOUSE_CLICK", "600,310");
    let mut m = new_machine();
    let mut out = Vec::new();
    for _ in 0..n {
        if let Some(msg) = peek(&mut m) {
            out.push(msg);
        }
    }
    out
}

#[test]
fn mouse_click_posts_move_down_up_in_order_with_right_lparam() {
    // Teste ÚNICO (não dois): o contador de Peeks e o alvo parseado são
    // estáticos do processo e os testes de um binário rodam em paralelo —
    // dois testes aqui repartiriam as fases do ciclo MOVE/DOWN/UP entre
    // si e a sequência nunca apareceria consecutiva numa coleta só
    // (visto na suíte cheia: DOWN, UP, DOWN, UP, MOVE, UP, ...).
    let msgs = collect(100);
    // A sequência MOVE → DOWN → UP aparece consecutiva ao menos uma vez
    // (o ciclo é de 32 Peeks; 100 chamadas cobrem 3 ciclos inteiros a
    // partir de qualquer deslocamento inicial do contador estático).
    let triple = msgs
        .windows(3)
        .any(|w| w[0].0 == 0x0200 && w[1].0 == 0x0201 && w[2].0 == 0x0202);
    assert!(triple, "sequência MOVE→DOWN→UP não apareceu em {msgs:?}");
    // lParam = (y << 16) | x: x=600=0x258, y=310=0x136 → 0x01360258.
    let lp = (310u32 << 16) | 600u32;
    assert_eq!(lp, 0x0136_0258);
    let mv = msgs
        .iter()
        .find(|m| m.0 == 0x0200)
        .expect("sem WM_MOUSEMOVE");
    assert_eq!(mv.1, 0, "MOVE com wParam != 0: {mv:?}");
    assert_eq!(mv.2, lp, "MOVE com lParam errado: {mv:?}");
    let down = msgs
        .iter()
        .find(|m| m.0 == 0x0201)
        .expect("sem WM_LBUTTONDOWN");
    assert_eq!(down.1, 1, "DOWN sem MK_LBUTTON: {down:?}");
    assert_eq!(down.2, lp, "DOWN com lParam errado: {down:?}");
    let up = msgs
        .iter()
        .find(|m| m.0 == 0x0202)
        .expect("sem WM_LBUTTONUP");
    assert_eq!(up.1, 0, "UP com wParam != 0: {up:?}");
    assert_eq!(up.2, lp, "UP com lParam errado: {up:?}");
    // O MOVE injetado moveu também a posição do cursor do sistema:
    // GetCursorPos devolve o ponto do clique, não o centro do display.
    let mut m = new_machine();
    assert_eq!(call(&mut m, "USER32.dll", "GetCursorPos", &[SCRATCH]), 1);
    assert_eq!(m.mem.read_u32(SCRATCH).unwrap(), 600);
    assert_eq!(m.mem.read_u32(SCRATCH + 4).unwrap(), 310);
}
