//! Teste de integração: entrega real do DirectInput (`GetDeviceState`
//! lendo o `emu-input`) + `Acquire` + `GetCapabilities` real.
//!
//! O estado do `emu-input` é global do processo e os testes de um mesmo
//! binário rodam em paralelo — por isso TODAS as asserções estão numa só
//! função, sequencial, com `reset_all()` no início e no fim (mesmo padrão
//! do teste `EMU_AUTOENTER` em `directinput.rs`, que vive noutro binário
//! e não interfere).

/// Os testes compartilham statics globais do HLE (DI_PROPS_*,
/// DI_DATA_FORMATS, ACQUIRED_DEVS) keyeadas por endereços de guest que
/// COLIDEM entre testes (todo teste monta a mesma máquina) — sem
/// serializar, um teste vê props/fila de outro (corrida que quebrou o CI
/// 50010038799). Guard adquirido em cada teste.
static DI_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;
use emu_input::{

    BUTTON_A, DPAD_UP, START, STICK_LEFT, STICK_RIGHT, reset_all, set_axis, set_button, set_key,
    set_mouse_button, move_mouse,
};

const SCRATCH: u32 = 0x1000_0000;
const STACK_TOP: u32 = 0x0020_0000;
const GUID_ADDR: u32 = SCRATCH + 0x200;
const DEV_OUT_ADDR: u32 = SCRATCH + 0x210;
const STATE_ADDR: u32 = SCRATCH + 0x300;

const GUID_SYS_KEYBOARD: [u8; 16] = [
    0x61, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_SYS_MOUSE: [u8; 16] = [
    0x60, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_EMU_GAMEPAD: [u8; 16] = [
    0x62, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];

fn setup() -> emu_core::Machine {
    let mut m = emu_core::Machine::new().unwrap();
    m.mem
        .map_region(
            SCRATCH,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.mem
        .map_region(
            0x0010_0000,
            0x10_0000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.regs.esp = STACK_TOP;
    m
}

fn create_device(m: &mut emu_core::Machine, guid: &[u8; 16]) -> u32 {
    m.memory_write_buf(GUID_ADDR, guid).unwrap();
    let args: [u32; 8] = [GUID_ADDR, DEV_OUT_ADDR, 0, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(m, "IDirectInput8", 3, 0, &args).unwrap();
    assert_eq!(ret, 0); // DI_OK
    m.mem.read_u32(DEV_OUT_ADDR).unwrap()
}

fn get_device_state(m: &mut emu_core::Machine, this: u32, size: u32) -> Vec<u8> {
    let args: [u32; 8] = [size, STATE_ADDR, 0, 0, 0, 0, 0, 0];
    let (ret, _n) =
        emu_core::d3d8::dispatch(m, "IDirectInputDevice8", 9, this, &args).unwrap();
    assert_eq!(ret, 0); // DI_OK
    let mut buf = vec![0u8; size as usize];
    for (i, b) in buf.iter_mut().enumerate() {
        *b = m.mem.read_u8(STATE_ADDR + i as u32).unwrap();
    }
    buf
}

fn get_capabilities(m: &mut emu_core::Machine, this: u32) -> Vec<u8> {
    let args: [u32; 8] = [STATE_ADDR, 0, 0, 0, 0, 0, 0, 0];
    let (ret, _n) =
        emu_core::d3d8::dispatch(m, "IDirectInputDevice8", 3, this, &args).unwrap();
    assert_eq!(ret, 0); // DI_OK
    let mut buf = vec![0u8; 44];
    for (i, b) in buf.iter_mut().enumerate() {
        *b = m.mem.read_u8(STATE_ADDR + i as u32).unwrap();
    }
    buf
}

fn u32le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(buf[off..off + 4].try_into().unwrap())
}

/// `DIJOYSTATE2` idle: tudo zero, EXCETO os 4 POVs (bytes 32..48), que
/// ficam `0xFFFFFFFF` (centrado = sem direção) mesmo sem input.
fn joy_is_idle(buf: &[u8]) -> bool {
    assert_eq!(buf.len(), 272);
    buf[..32].iter().all(|&b| b == 0)
        && buf[48..].iter().all(|&b| b == 0)
        && (0..4).all(|i| u32le(buf, 32 + i * 4) == 0xFFFF_FFFF)
}

fn i32le(buf: &[u8], off: usize) -> i32 {
    i32::from_le_bytes(buf[off..off + 4].try_into().unwrap())
}

#[test]
fn get_device_state_delivers_host_input() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    // Sem EMU_AUTOENTER neste teste (o pulso marcaria todas as teclas).
    assert!(std::env::var("EMU_AUTOENTER").is_err());
    reset_all();
    let mut m = setup();
    let kbd = create_device(&mut m, &GUID_SYS_KEYBOARD);
    let mouse = create_device(&mut m, &GUID_SYS_MOUSE);
    let pad = create_device(&mut m, &GUID_EMU_GAMEPAD);

    // Baseline: sem input, tudo zero (o gamepad idle tem só os POVs
    // centrados).
    assert!(get_device_state(&mut m, kbd, 256).iter().all(|&b| b == 0));
    assert!(get_device_state(&mut m, mouse, 20).iter().all(|&b| b == 0));
    assert!(joy_is_idle(&get_device_state(&mut m, pad, 272)));

    // Teclado: set_key aparece no estado de 256 bytes (0x80 no DIK).
    set_key(0x1C, true); // DIK_RETURN
    set_key(0x39, true); // DIK_SPACE
    let kb = get_device_state(&mut m, kbd, 256);
    assert_eq!(kb[0x1C], 0x80);
    assert_eq!(kb[0x39], 0x80);
    assert_eq!(kb[0x02], 0);
    // Slots cruzados: a leitura de 256 bytes no device do MOUSE vê o
    // mesmo teclado (a entrega é chaveada pelo TAMANHO, não pelo tipo).
    let kb_mouse = get_device_state(&mut m, mouse, 256);
    assert_eq!(kb_mouse[0x1C], 0x80);
    assert_eq!(kb_mouse[0x39], 0x80);
    // E não vaza para o mouse (20) nem para o gamepad (272).
    assert!(get_device_state(&mut m, kbd, 20).iter().all(|&b| b == 0));
    assert!(joy_is_idle(&get_device_state(&mut m, pad, 272)));
    set_key(0x1C, false);
    set_key(0x39, false);
    assert!(get_device_state(&mut m, kbd, 256).iter().all(|&b| b == 0));

    // Mouse: DIMOUSESTATE2 (lX/lY/lZ + botões); a 2ª leitura consome os
    // deltas (zero) e mantém os botões.
    move_mouse(10, -5, 1);
    set_mouse_button(0, true);
    let mo = get_device_state(&mut m, mouse, 20);
    assert_eq!(i32le(&mo, 0), 10);
    assert_eq!(i32le(&mo, 4), -5);
    assert_eq!(i32le(&mo, 8), 1);
    assert_eq!(mo[12], 0x80);
    assert_eq!(mo[13], 0);
    let mo2 = get_device_state(&mut m, mouse, 20);
    assert_eq!(i32le(&mo2, 0), 0);
    assert_eq!(mo2[12], 0x80);
    set_mouse_button(0, false);
    assert!(get_device_state(&mut m, mouse, 20).iter().all(|&b| b == 0));

    // Gamepad: DIJOYSTATE2 (analógicos em [-1000,1000], POV centrado,
    // botões em rgbButtons).
    set_axis(STICK_LEFT, 0.5, -1.0);
    set_axis(STICK_RIGHT, -0.25, 0.0);
    set_button(BUTTON_A, true);
    set_button(START, true);
    let joy = get_device_state(&mut m, pad, 272);
    assert_eq!(i32le(&joy, 0), 500); // lX
    assert_eq!(i32le(&joy, 4), -1000); // lY
    assert_eq!(i32le(&joy, 12), -250); // lRx
    for i in 0..4 {
        assert_eq!(u32le(&joy, 32 + i * 4), 0xFFFF_FFFF); // POV centrado
    }
    assert_eq!(joy[48 + 4], 0x80); // A -> rgbButtons[4]
    assert_eq!(joy[48 + 8], 0x80); // START -> rgbButtons[8]
    assert_eq!(joy[48], 0);
    // D-pad também chega: DPAD_UP -> rgbButtons[0].
    set_button(DPAD_UP, true);
    let joy2 = get_device_state(&mut m, pad, 272);
    assert_eq!(joy2[48], 0x80);

    // Acquire/Unacquire: devolvem DI_OK e não quebram o GetDeviceState
    // (a entrega é leniente — funciona mesmo sem Acquire).
    let args: [u32; 8] = [0; 8];
    let (ret, _n) =
        emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 7, pad, &args).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(get_device_state(&mut m, pad, 272)[48 + 4], 0x80);
    let (ret, _n) =
        emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 8, pad, &args).unwrap();
    assert_eq!(ret, 0);

    // GetCapabilities: DIDEVCAPS real por tipo de dispositivo.
    let caps_kbd = get_capabilities(&mut m, kbd);
    assert_eq!(u32le(&caps_kbd, 0), 44); // dwSize
    assert_eq!(u32le(&caps_kbd, 8), 0x13); // DI8DEVTYPE_KEYBOARD
    assert_eq!(u32le(&caps_kbd, 12), 0); // dwAxes
    let caps_mouse = get_capabilities(&mut m, mouse);
    assert_eq!(u32le(&caps_mouse, 8), 0x12); // DI8DEVTYPE_MOUSE
    assert_eq!(u32le(&caps_mouse, 12), 3); // dwAxes
    assert_eq!(u32le(&caps_mouse, 16), 8); // dwButtons
    let caps_pad = get_capabilities(&mut m, pad);
    assert_eq!(u32le(&caps_pad, 8), 0x15); // DI8DEVTYPE_GAMEPAD
    assert_eq!(u32le(&caps_pad, 12), 6); // dwAxes
    // A2 (missão DirectInput): ≥16 botões (alvo 32) e ≥1 POV — era
    // (6, 12, 0) antes do DirectInput real.
    assert_eq!(u32le(&caps_pad, 16), 32); // dwButtons
    assert_eq!(u32le(&caps_pad, 20), 1); // dwPOVs

    // EMU_PAD: o gamepad segurado por variável de ambiente chega ao guest
    // (o teste decisivo do menu do Madagascar — testf-findings.md §9).
    // Tudo nesta seção é sequencial e a variável é removida no fim.
    // (reset_all primeiro: A/START/DPAD_UP estavam pressionados nas seções
    // anteriores e contaminariam as asserções do env.)
    reset_all();
    assert!(std::env::var("EMU_PAD").is_err());
    std::env::set_var("EMU_PAD", "lx=1000,a");
    let joy_pad = get_device_state(&mut m, pad, 272);
    assert_eq!(i32le(&joy_pad, 0), 1000); // lX = stick todo para a direita
    assert_eq!(joy_pad[48 + 4], 0x80); // A pressionado
    assert_eq!(joy_pad[48 + 8], 0); // START solto
    // EMU_PAD sobrepõe o eixo do JNI e soma os botões.
    set_axis(STICK_LEFT, 0.5, 0.0);
    set_button(START, true);
    let joy_pad2 = get_device_state(&mut m, pad, 272);
    assert_eq!(i32le(&joy_pad2, 0), 1000); // env vence o JNI (0.5 -> 500)
    assert_eq!(joy_pad2[48 + 4], 0x80); // A (env)
    assert_eq!(joy_pad2[48 + 8], 0x80); // START (JNI)
    std::env::remove_var("EMU_PAD");
    let joy_no_pad = get_device_state(&mut m, pad, 272);
    assert_eq!(i32le(&joy_no_pad, 0), 500); // volta o JNI
    assert_eq!(joy_no_pad[48 + 4], 0); // A solto sem o env
    assert_eq!(joy_no_pad[48 + 8], 0x80); // START (JNI) continua

    // EMU_MOUSE: o mouse segurado por variável de ambiente chega ao guest
    // (o teste da hipótese do mouse no menu do Madagascar —
    // mdg-mouse-findings.md). Deltas em TODA leitura (o mouse é relativo)
    // e botões segurados (OR com o JNI). Tudo nesta seção é sequencial e
    // a variável é removida no fim.
    reset_all();
    assert!(std::env::var("EMU_MOUSE").is_err());
    std::env::set_var("EMU_MOUSE", "dx=5,dy=3,b0");
    let mo_env = get_device_state(&mut m, mouse, 20);
    assert_eq!(i32le(&mo_env, 0), 5);
    assert_eq!(i32le(&mo_env, 4), 3);
    assert_eq!(i32le(&mo_env, 8), 0);
    assert_eq!(mo_env[12], 0x80); // b0 (esquerdo) pressionado
    assert_eq!(mo_env[13], 0);
    // Segunda leitura: os deltas do env voltam (toda leitura entrega).
    let mo_env2 = get_device_state(&mut m, mouse, 20);
    assert_eq!(i32le(&mo_env2, 0), 5);
    assert_eq!(mo_env2[12], 0x80);
    // EMU_MOUSE soma com o JNI (move_mouse) e os botões (OR).
    move_mouse(10, -5, 1);
    set_mouse_button(1, true);
    let mo_both = get_device_state(&mut m, mouse, 20);
    assert_eq!(i32le(&mo_both, 0), 15); // 10 (JNI) + 5 (env)
    assert_eq!(i32le(&mo_both, 4), -2); // -5 (JNI) + 3 (env)
    assert_eq!(i32le(&mo_both, 8), 1);
    assert_eq!(mo_both[12], 0x80); // b0 (env)
    assert_eq!(mo_both[13], 0x80); // b1 (JNI)
    std::env::remove_var("EMU_MOUSE");
    let mo_no_env = get_device_state(&mut m, mouse, 20);
    assert_eq!(i32le(&mo_no_env, 0), 0); // deltas do JNI consumidos
    assert_eq!(mo_no_env[12], 0); // b0 solto sem o env
    assert_eq!(mo_no_env[13], 0x80); // b1 (JNI) continua

    reset_all();
}
