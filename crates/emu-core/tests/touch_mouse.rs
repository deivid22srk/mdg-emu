//! Testes de integração: mouse real do host (toque no Android) → guest,
//! via poll de mensagens do `Machine` e HLE do user32.
//!
//! Caminho coberto: `emu_input::set_mouse_pos`/`set_mouse_button`/
//! `mouse_wheel` (o mesmo estado que o JNI `nativeMouse*` alimenta) →
//! `Machine::poll_mouse_messages` (throttle de 65536 insn) → fila de
//! mensagens do `PeekMessageA`/`GetMessageA`. Prova, sem telefone:
//! - movimento vira `WM_MOUSEMOVE` com `lParam = (y<<16)|x`;
//! - toque rápido (down+up ANTES de qualquer poll) entrega DOWN **e** UP
//!   — é a prova de que a fila de bordas não perde clique;
//! - dois downs rápidos viram `WM_LBUTTONDBLCLK` (janela de 500 ms);
//! - roda vira `WM_MOUSEWHEEL` com delta ±120 no alto do `wParam`;
//! - `ClipCursor` prende o cursor do host;
//! - `GetCursorPos` devolve a posição do host e `GetKeyState(VK_LBUTTON)`
//!   segue o botão.
//!
//! O estado do `emu-input` é global do processo e os testes de um mesmo
//! binário rodam em paralelo — por isso TODAS as asserções estão numa só
//! função, sequencial, com `reset_all()` no início e no fim (mesmo padrão
//! do `dinput_buffered.rs`).

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;
use emu_input::{mouse_wheel, reset_all, set_display_size, set_mouse_button, set_mouse_pos};

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000; // MSG (28 bytes) e RECT (16 bytes)

/// `WM_MOUSEMOVE`, `WM_LBUTTONDOWN`, `WM_LBUTTONUP`, `WM_LBUTTONDBLCLK`,
/// `WM_MOUSEWHEEL` (`winuser.h`).
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_MOUSEWHEEL: u32 = 0x020A;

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
    // Código de teste: `jmp $` em 0x1000 — o run precisa de instruções
    // executáveis para chegar ao poll (o throttle conta instruções).
    m.mem
        .map_region(
            0x1000,
            0x1000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        )
        .unwrap();
    m.mem.write(0x1000, &[0xEB, 0xFE]).unwrap();
    // Display do guest: o poll usa para o clamp e para o cursor inicial.
    m.display = (800, 600);
    m.start(0x1000, STACK);
    m.main_hwnd = 0x0001_0000;
    // O poll roda só depois do 1º frame (mesmo gate dos timers/DSound).
    m.frames = 1;
    m
}

/// Consome a fila de mensagens do Machine como `(msg, wParam, lParam)`.
fn drain_msgs(m: &mut emu_core::Machine) -> Vec<(u32, u32, u32)> {
    let msgs: Vec<(u32, u32, u32)> = m
        .msg_queue
        .iter()
        .filter(|(h, ..)| *h == m.main_hwnd)
        .map(|&(_, msg, wp, lp)| (msg, wp, lp))
        .collect();
    m.msg_queue.clear();
    msgs
}

fn lp(x: i32, y: i32) -> u32 {
    ((y as u32 & 0xFFFF) << 16) | (x as u32 & 0xFFFF)
}

/// Chama um handler HLE com os argumentos na pilha; devolve o retorno.
fn call(m: &mut emu_core::Machine, name: &str, args: &[u32]) -> u32 {
    let mut sp = STACK;
    for &v in args.iter().rev() {
        sp -= 4;
        m.mem.write_u32(sp, v).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    let f = m.hle.resolve("user32.dll", name).unwrap().handler;
    f(m).unwrap()
}

#[test]
fn mouse_host_entrega_move_botoes_roda_clip_ordenado() {
    reset_all();
    let mut m = new_machine();

    // --- Movimento absoluto do host → WM_MOUSEMOVE. ---
    set_mouse_pos(120, 60);
    let _ = m.run(300_000);
    let msgs = drain_msgs(&mut m);
    assert!(
        msgs.contains(&(WM_MOUSEMOVE, 0, lp(120, 60))),
        "fila: {msgs:?}"
    );

    // --- Toque rápido: down+up entre dois polls não perde clique. ---
    set_mouse_button(0, true);
    set_mouse_button(0, false); // down e up ANTES do próximo poll
    let _ = m.run(300_000);
    let msgs = drain_msgs(&mut m);
    let down_i = msgs
        .iter()
        .position(|&(msg, wp, _)| msg == WM_LBUTTONDOWN && wp == 0x0001)
        .expect("DOWN do clique rápido: {msgs:?}");
    let up_i = msgs
        .iter()
        .position(|&(msg, _, _)| msg == WM_LBUTTONUP)
        .expect("UP do clique rápido: {msgs:?}");
    assert!(
        down_i < up_i,
        "DOWN deve vir antes do UP: {msgs:?}"
    );
    assert_eq!(msgs[down_i].2, lp(120, 60), "DOWN no lParam da posição");

    // --- Duplo clique: dois downs dentro da janela de 500 ms virtual —
    // entre eles ~300k instruções (~100 ms no relógio virtual de 3
    // insn/ns). Antes, expira a janela deixada pelo clique rápido da
    // seção anterior (500 ms virtual ≈ 1.5M instruções), senão o 1º down
    // desta seção conta como 2ª batida do clique de cima. ---
    let _ = m.run(1_600_000);
    drain_msgs(&mut m);
    set_mouse_button(0, true);
    let _ = m.run(300_000);
    drain_msgs(&mut m);
    set_mouse_button(0, false);
    let _ = m.run(300_000);
    drain_msgs(&mut m);
    set_mouse_button(0, true);
    let _ = m.run(300_000);
    let msgs = drain_msgs(&mut m);
    assert!(
        msgs.contains(&(WM_LBUTTONDBLCLK, 0x0001, lp(120, 60))),
        "segundo down rápido vira DBLCLK: {msgs:?}"
    );
    assert!(
        !msgs.contains(&(WM_LBUTTONDOWN, 0x0001, lp(120, 60))),
        "DBLCLK substitui o DOWN: {msgs:?}"
    );
    // Solta o botão (o segundo down do duplo clique ficou pressionado):
    // sem isto o wParam da roda levaria MK_LBUTTON.
    set_mouse_button(0, false);
    let _ = m.run(300_000);
    drain_msgs(&mut m);

    // --- Roda: WM_MOUSEWHEEL com ±120 no alto do wParam. ---
    mouse_wheel(1);
    mouse_wheel(-1);
    let _ = m.run(300_000);
    let msgs = drain_msgs(&mut m);
    assert!(
        msgs.contains(&(WM_MOUSEWHEEL, 120 << 16, lp(120, 60))),
        "roda +1 → delta +120: {msgs:?}"
    );
    assert!(
        msgs.contains(&(WM_MOUSEWHEEL, (-120i32 as u32) << 16, lp(120, 60))),
        "roda -1 → delta -120: {msgs:?}"
    );

    // --- ClipCursor prende o cursor do host (toque fora do confinamento). ---
    m.mem.write_u32(SCRATCH, 100).unwrap(); // left
    m.mem.write_u32(SCRATCH + 4, 80).unwrap(); // top
    m.mem.write_u32(SCRATCH + 8, 400).unwrap(); // right
    m.mem.write_u32(SCRATCH + 12, 300).unwrap(); // bottom
    assert_eq!(call(&mut m, "ClipCursor", &[SCRATCH]), 1);
    set_mouse_pos(50, 40); // fora do retângulo (esquerda/acima)
    let _ = m.run(300_000);
    let msgs = drain_msgs(&mut m);
    assert!(
        msgs.contains(&(WM_MOUSEMOVE, 0, lp(100, 80))),
        "cursor preso ao canto do clip: {msgs:?}"
    );
    // GetCursorPos segue o MESMO estado (host vence SetCursorPos).
    call(&mut m, "SetCursorPos", &[700, 500]); // guest reposiciona
    m.mem.write_u32(SCRATCH + 0x100, 0).unwrap();
    call(&mut m, "GetCursorPos", &[SCRATCH + 0x100]);
    let x = m.mem.read_u32(SCRATCH + 0x100).unwrap();
    let y = m.mem.read_u32(SCRATCH + 0x104).unwrap();
    assert_eq!((x, y), (700, 500), "SetCursorPos do guest define a posição");

    // --- GetKeyState/GetAsyncKeyState seguem o botão do host. ---
    set_mouse_button(1, true); // botão direito
    assert_eq!(call(&mut m, "GetKeyState", &[0x02]), 0x8000);
    assert_eq!(call(&mut m, "GetAsyncKeyState", &[0x02]), 0x8000);
    assert_eq!(call(&mut m, "GetKeyState", &[0x01]), 0x0000);
    set_mouse_button(1, false);
    assert_eq!(call(&mut m, "GetKeyState", &[0x02]), 0x0000);

    // --- Botão preso não sobrevive a reset_all (pause/soltura tardia). ---
    set_mouse_button(0, true);
    reset_all();
    assert!(!emu_input::mouse_button_pressed(0));
    assert!(emu_input::drain_mouse_edges().is_empty());
    set_display_size(0, 0); // não vaza display para outros binários
    reset_all();
}
