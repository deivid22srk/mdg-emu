//! Testes de integração: teclado do host (toque no Android) → Win32 do
//! guest — o caminho que FALTAVA para jogos que não leem por DirectInput.
//!
//! Rodada 2 do DirectInput (Madagascar): o jogo consulta
//! `GetAsyncKeyState`/`GetKeyState` e/ou a fila de mensagens. Antes do
//! fix, o estado de 256 B do `emu-input` só chegava ao `GetDeviceState`
//! do DirectInput — o Win32 devolvia 0 para TODA tecla (só o mouse tinha
//! estado real), e o input virtual era invisível ao jogo.
//!
//! Caminho coberto: `emu_input::set_key` (o mesmo do JNI `nativeKey`) e
//! a ponte do gamepad (`PAD_TO_KEY`, modo KeyboardMouse — o mesmo do JNI
//! `nativeInput`) → HLE do user32 (`GetKeyState`/`GetAsyncKeyState`) e →
//! diff do teclado real no poll de 65536 instruções (`real_keys_prev`) →
//! fila `WM_KEYDOWN`/`WM_KEYUP` com `lParam` set 1.
//!
//! O estado do `emu-input` é global do processo: TODAS as asserções
//! estão numa só função, sequencial, com `reset_all()` no início e no
//! fim (mesmo padrão do `touch_mouse.rs`).

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;
use emu_input::{reset_all, set_button, set_key, set_pad_output_mode, PadOutputMode, BUTTON_A};

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000; // MSG (28 bytes) e RECT (16 bytes)

/// `WM_KEYDOWN`, `WM_KEYUP`, `WM_CHAR` (`winuser.h`).
const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_CHAR: u32 = 0x0102;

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
    // Código de teste: `jmp $` — o run precisa de instruções para chegar
    // ao poll (o throttle conta instruções).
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

/// Chama um handler HLE com os argumentos na pilha; devolve o retorno.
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
fn teclado_host_alcanca_winst32_keystate_e_mensagens() {
    reset_all();
    let mut m = new_machine();

    // --- 1. GetAsyncKeyState/GetKeyState seguem o teclado virtual. ---
    // DIK_W (0x11, o exemplo do contrato do `nativeKey`) → VK_W (0x57).
    set_key(0x11, true);
    assert_eq!(call(&mut m, "user32.dll", "GetAsyncKeyState", &[0x57]), 0x8000);
    assert_eq!(call(&mut m, "user32.dll", "GetKeyState", &[0x57]), 0x8000);
    // Tecla sem input continua 0 (não vaza estado).
    assert_eq!(call(&mut m, "user32.dll", "GetAsyncKeyState", &[0x51]), 0x0000); // VK_Q

    // --- 2. Setas reais do D-pad (DIK set 2) também chegam ao Win32. ---
    set_key(0xC8, true); // DIK_UP
    assert_eq!(call(&mut m, "user32.dll", "GetAsyncKeyState", &[0x26]), 0x8000); // VK_UP
    assert_eq!(call(&mut m, "user32.dll", "GetAsyncKeyState", &[0x28]), 0x0000); // VK_DOWN

    // --- 3. Fila de mensagens: WM_KEYDOWN com lParam set 1. ---
    // O diff posta na transição: um run cruza o throttle de 65536 insn
    // e entrega DOWN (W) e UP (↑).
    let _ = m.run(300_000);
    let msgs = drain_msgs(&mut m);
    let lp_w = 1 | (0x11u32 << 16); // repeat=1, scancode set 1 de W
    let lp_up = 1 | (0xC8u32 << 16); // DIK do emu-input no lParam (padrão das fake keys)
    assert!(msgs.contains(&(WM_KEYDOWN, 0x57, lp_w)), "fila: {msgs:?}");
    assert!(msgs.contains(&(WM_KEYDOWN, 0x26, lp_up)), "fila: {msgs:?}");
    // W é imprimível: WM_CHAR vem junto (mesmo formato das fake keys —
    // telas de digitação de nome leem WM_CHAR, não o estado DI).
    assert!(msgs.contains(&(WM_CHAR, b'w' as u32, lp_w)), "fila: {msgs:?}");
    assert!(!msgs.contains(&(WM_CHAR, 0, lp_up)), "fila: {msgs:?}");

    // --- 4. Release posta WM_KEYUP com bits de transição. ---
    set_key(0x11, false);
    set_key(0xC8, false);
    let _ = m.run(300_000);
    let msgs = drain_msgs(&mut m);
    assert!(
        msgs.contains(&(WM_KEYUP, 0x57, lp_w | 0xC000_0000)),
        "fila: {msgs:?}"
    );
    assert!(
        msgs.contains(&(WM_KEYUP, 0x26, lp_up | 0xC000_0000)),
        "fila: {msgs:?}"
    );
    // Sem transição nova, nenhum post novo de teclado.
    let _ = m.run(300_000);
    let msgs = drain_msgs(&mut m);
    assert!(!msgs.iter().any(|&(msg, _, _)| msg == WM_KEYDOWN || msg == WM_KEYUP), "fila: {msgs:?}");

    // --- 5. Ponte do gamepad (modo KeyboardMouse): botão A → ENTER no
    // Win32 — o caminho do virtual gamepad num jogo que só lê teclado.
    set_pad_output_mode(PadOutputMode::KeyboardMouse);
    set_button(BUTTON_A, true);
    assert_eq!(call(&mut m, "user32.dll", "GetAsyncKeyState", &[0x0D]), 0x8000); // VK_RETURN
    let _ = m.run(300_000);
    let msgs = drain_msgs(&mut m);
    let lp_enter = 1 | (0x1Cu32 << 16); // DIK_RETURN
    assert!(msgs.contains(&(WM_KEYDOWN, 0x0D, lp_enter)), "fila: {msgs:?}");
    set_button(BUTTON_A, false);
    set_pad_output_mode(PadOutputMode::Gamepad);
    let _ = m.run(300_000);
    let msgs = drain_msgs(&mut m);
    assert!(
        msgs.contains(&(WM_KEYUP, 0x0D, lp_enter | 0xC000_0000)),
        "fila: {msgs:?}"
    );

    reset_all();
}
