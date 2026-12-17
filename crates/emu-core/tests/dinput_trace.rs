//! Teste de integração: o trace de diagnóstico das chamadas DirectInput
//! do jogo (`di_trace_push`/`di_trace_drain` em `d3d8.rs`).
//!
//! Rodada 3 (Madagascar): o logcat do aparelho não produzia evidência
//! nenhuma do emulador — o lado Android drena este anel no
//! `nativeFrameTick`/`nativeStats` para a tag `emu-di`. Aqui a prova é
//! headless: CreateDevice/Acquire/GetDeviceState aparecem no anel, o
//! drain consome, e o throttle de `GetDeviceState` mantém o anel vivo
//! sem afogar de polls.
//!
//! Segue o padrão dos testes dinput: statics globais + paralelismo →
//! uma função sequencial com lock.

static DI_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

const SCRATCH: u32 = 0x1000_0000;
const GUID_ADDR: u32 = SCRATCH + 0x200;
const DEV_OUT_ADDR: u32 = SCRATCH + 0x210;
const OUT_ADDR: u32 = SCRATCH + 0x300;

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
    m
}

#[test]
fn trace_dinput_captura_create_acquire_state_e_drena() {
    let _g = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();

    // CreateDevice do gamepad (DI8 idx 3) entra no anel.
    m.memory_write_buf(GUID_ADDR, &GUID_EMU_GAMEPAD).unwrap();
    let args: [u32; 8] = [GUID_ADDR, DEV_OUT_ADDR, 0, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(&mut m, "IDirectInput8", 3, 0, &args).unwrap();
    assert_eq!(ret, 0);
    let dev = m.mem.read_u32(DEV_OUT_ADDR).unwrap();

    // Acquire + GetDeviceState (272 = DIJOYSTATE2) entram no anel.
    let args: [u32; 8] = [0, 0, 0, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 7, dev, &args).unwrap();
    assert_eq!(ret, 0);
    let args: [u32; 8] = [272, OUT_ADDR, 0, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 9, dev, &args).unwrap();
    assert_eq!(ret, 0);

    let lines = emu_core::d3d8::di_trace_drain();
    assert!(
        lines.iter().any(|l| l.contains("CreateDevice") && l.starts_with("DI8")),
        "anel: {lines:?}"
    );
    assert!(lines.iter().any(|l| l.contains(" Acquire")), "anel: {lines:?}");
    assert!(
        lines
            .iter()
            .any(|l| l.contains("GetDeviceState") && l.contains("a0=272")),
        "anel: {lines:?}"
    );

    // O drain consome: segunda drenagem vazia.
    assert!(emu_core::d3d8::di_trace_drain().is_empty());

    // Throttle de GetDeviceState: os 8 primeiros passam, o 9º não.
    let args: [u32; 8] = [272, OUT_ADDR, 0, 0, 0, 0, 0, 0];
    for _ in 0..8 {
        let _ = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 9, dev, &args).unwrap();
    }
    let lines = emu_core::d3d8::di_trace_drain();
    let gds: Vec<&String> = lines
        .iter()
        .filter(|l| l.contains("GetDeviceState"))
        .collect();
    assert_eq!(gds.len(), 7, "8 primeiro polls menos o já contado: {gds:?}");
    let _ = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 9, dev, &args).unwrap();
    assert!(
        emu_core::d3d8::di_trace_drain()
            .iter()
            .all(|l| !l.contains("GetDeviceState")),
        "poll nº9 fora do throttle não deve ser logado"
    );
}
