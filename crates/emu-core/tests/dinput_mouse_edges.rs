//! Teste de integração: DirectInput mouse buffered — a fila de bordas do
//! `emu-input` alimenta o `GetDeviceData` (`DIDEVICEOBJECTDATA`) na ordem.
//!
//! É a prova da parte DirectInput do mouse por toque: um toque rápido
//! (down+up entre duas leituras do jogo) NÃO deixa rastro no estado de
//! 20 bytes, mas os DOIS eventos chegam pelo `GetDeviceData` — sem a
//! fila, o clique desapareceria (o diff de estado só vê o estado atual).
//! Botões de mouse ficam de fora do diff de estado de propósito (a fila
//! é a fonte); o delta relativo continua pelo diff (eixo relativo).
//!
//! Mesmo padrão do `dinput_buffered.rs`: o estado do `emu-input` é global
//! do processo, então TODAS as asserções numa função sequencial, com
//! `reset_all()` no início e no fim.

/// Os testes compartilham statics globais do HLE (DI_PROPS_*,
/// DI_DATA_FORMATS, ACQUIRED_DEVS) keyeadas por endereços de guest que
/// COLIDEM entre testes (todo teste monta a mesma máquina) — sem
/// serializar, um teste vê props/fila de outro (corrida que quebrou o CI
/// 50010038799). Guard adquirido em cada teste.
static DI_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;
use emu_input::{mouse_wheel, move_mouse, reset_all, set_mouse_button};


const SCRATCH: u32 = 0x1000_0000;
const STACK_TOP: u32 = 0x0020_0000;
const GUID_ADDR: u32 = SCRATCH + 0x200;
const DEV_OUT_ADDR: u32 = SCRATCH + 0x210;
const STATE_ADDR: u32 = SCRATCH + 0x300;
const FMT_ADDR: u32 = SCRATCH + 0x700;
const OBJ_ADDR: u32 = SCRATCH + 0x800;
const DATA_ADDR: u32 = SCRATCH + 0x900;
const COUNT_ADDR: u32 = SCRATCH + 0xA00;

const GUID_SYS_MOUSE: [u8; 16] = [
    0x60, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];

/// Offset do botão 0/1 no `DIMOUSESTATE2` e do eixo Z (roda).
const DIMOFS_BUTTON0: u32 = 12;
const DIMOFS_BUTTON1: u32 = 13;
const DIMOFS_Z: u32 = 8;

fn setup() -> emu_core::Machine {
    let mut m = emu_core::Machine::new().unwrap();
    m.mem
        .map_region(
            SCRATCH,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.regs.esp = STACK_TOP;
    m
}

fn create_mouse_device(m: &mut emu_core::Machine) -> u32 {
    m.memory_write_buf(GUID_ADDR, &GUID_SYS_MOUSE).unwrap();
    let args: [u32; 8] = [GUID_ADDR, DEV_OUT_ADDR, 0, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(m, "IDirectInput8", 3, 0, &args).unwrap();
    assert_eq!(ret, 0);
    m.mem.read_u32(DEV_OUT_ADDR).unwrap()
}

/// Escreve o `DIDATAFORMAT` do mouse: X (ofs 0, RELAXIS), Z (ofs 8,
/// RELAXIS) e botões 0/1 (ofs 12/13, BUTTON).
fn write_mouse_format(m: &mut emu_core::Machine) -> u32 {
    m.memory_write_u32(FMT_ADDR, 24).unwrap();
    m.memory_write_u32(FMT_ADDR + 4, 16).unwrap();
    m.memory_write_u32(FMT_ADDR + 8, 0).unwrap();
    m.memory_write_u32(FMT_ADDR + 12, 20).unwrap(); // dwDataSize = DIMOUSESTATE2
    m.memory_write_u32(FMT_ADDR + 16, 4).unwrap();
    m.memory_write_u32(FMT_ADDR + 20, OBJ_ADDR).unwrap();
    let objects = [
        (0u32, 0x01u32),            // DIMOFS_X, DIDFT_RELAXIS
        (DIMOFS_Z, 0x01),           // DIMOFS_Z, DIDFT_RELAXIS
        (DIMOFS_BUTTON0, 0x0C),     // DIDFT_BUTTON
        (DIMOFS_BUTTON1, 0x0C),
    ];
    for (i, (ofs, ty)) in objects.iter().enumerate() {
        let base = OBJ_ADDR + (i as u32) * 16;
        m.memory_write_u32(base, 0).unwrap();
        m.memory_write_u32(base + 4, *ofs).unwrap();
        m.memory_write_u32(base + 8, *ty).unwrap();
        m.memory_write_u32(base + 12, 0).unwrap();
    }
    FMT_ADDR
}

fn set_data_format(m: &mut emu_core::Machine, this: u32, fmt: u32) -> u32 {
    let args: [u32; 8] = [fmt, 0, 0, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(m, "IDirectInputDevice8", 11, this, &args).unwrap().0
}

/// `SetProperty(DIPROP_BUFFERSIZE)` (DIPH_DEVICE).
fn set_buffersize(m: &mut emu_core::Machine, this: u32, size: u32) -> u32 {
    let mut guid = [0u8; 16];
    guid[0] = 1; // MAKEDIPROP(DIPROP_BUFFERSIZE)
    m.memory_write_buf(GUID_ADDR, &guid).unwrap();
    m.memory_write_u32(STATE_ADDR, 20).unwrap();
    m.memory_write_u32(STATE_ADDR + 4, 16).unwrap();
    m.memory_write_u32(STATE_ADDR + 8, 0).unwrap();
    m.memory_write_u32(STATE_ADDR + 12, 0).unwrap();
    m.memory_write_u32(STATE_ADDR + 16, size).unwrap();
    let args: [u32; 8] = [GUID_ADDR, STATE_ADDR, 0, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(m, "IDirectInputDevice8", 6, this, &args).unwrap().0
}

fn get_device_data(m: &mut emu_core::Machine, this: u32, want: u32) -> (u32, u32) {
    m.memory_write_u32(COUNT_ADDR, want).unwrap();
    let args: [u32; 8] = [16, DATA_ADDR, COUNT_ADDR, 0, 0, 0, 0, 0];
    let (ret, _n) =
        emu_core::d3d8::dispatch(m, "IDirectInputDevice8", 10, this, &args).unwrap();
    // O segundo elemento do dispatch é o nº de args de pilha, não o nº de
    // eventos — a contagem real é escrita de volta em `pdwInOut`.
    (ret, count_out(m))
}

fn read_event(m: &emu_core::Machine, i: u32) -> (u32, u32) {
    let base = DATA_ADDR + i * 16;
    (
        m.mem.read_u32(base).unwrap(),
        m.mem.read_u32(base + 4).unwrap(),
    )
}

fn count_out(m: &emu_core::Machine) -> u32 {
    m.mem.read_u32(COUNT_ADDR).unwrap()
}

fn get_device_state(m: &mut emu_core::Machine, this: u32) -> [u8; 20] {
    let args: [u32; 8] = [20, STATE_ADDR, 0, 0, 0, 0, 0, 0];
    let (ret, _n) =
        emu_core::d3d8::dispatch(m, "IDirectInputDevice8", 9, this, &args).unwrap();
    assert_eq!(ret, 0);
    let mut buf = [0u8; 20];
    for (i, b) in buf.iter_mut().enumerate() {
        *b = m.mem.read_u8(STATE_ADDR + i as u32).unwrap();
    }
    buf
}

#[test]
fn mouse_buffered_entrega_botoes_roda_na_ordem() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    reset_all();
    let mut m = setup();
    let dev = create_mouse_device(&mut m);
    let fmt = write_mouse_format(&mut m);
    assert_eq!(set_data_format(&mut m, dev, fmt), 0);
    assert_eq!(set_buffersize(&mut m, dev, 16), 0);
    // Baseline: sem eventos.
    let (ret, n) = get_device_data(&mut m, dev, 4);
    assert_eq!((ret, n), (0, 0));

    // --- Toque rápido: down+up antes de qualquer leitura → 2 eventos. ---
    set_mouse_button(0, true);
    set_mouse_button(0, false);
    let (ret, n) = get_device_data(&mut m, dev, 4);
    assert_eq!(ret, 0);
    assert_eq!(n, 2, "DOWN e UP do toque rápido: nenhum dos dois se perde");
    assert_eq!(read_event(&m, 0), (DIMOFS_BUTTON0, 0x80));
    assert_eq!(read_event(&m, 1), (DIMOFS_BUTTON0, 0x00));
    // Consumido.
    let (ret, n) = get_device_data(&mut m, dev, 4);
    assert_eq!((ret, n), (0, 0));

    // --- Botão direito (toque com dois dedos): mesma coisa no ofs 13. ---
    set_mouse_button(1, true);
    set_mouse_button(1, false);
    let (ret, n) = get_device_data(&mut m, dev, 4);
    assert_eq!((ret, n), (0, 2));
    assert_eq!(read_event(&m, 0), (DIMOFS_BUTTON1, 0x80));
    assert_eq!(read_event(&m, 1), (DIMOFS_BUTTON1, 0x00));

    // --- Roda: delta ±120 por entalhe no DIMOFS_Z. ---
    mouse_wheel(1);
    let (ret, n) = get_device_data(&mut m, dev, 4);
    assert_eq!((ret, n), (0, 1));
    assert_eq!(read_event(&m, 0), (DIMOFS_Z, 120u32));
    mouse_wheel(-1);
    let (ret, n) = get_device_data(&mut m, dev, 4);
    assert_eq!((ret, n), (0, 1));
    assert_eq!(read_event(&m, 0), (DIMOFS_Z, (-120i32) as u32));

    // --- Botão segurado: o GetDeviceState (20B) segue o estado vivo. ---
    set_mouse_button(0, true);
    let state = get_device_state(&mut m, dev);
    assert_eq!(state[DIMOFS_BUTTON0 as usize], 0x80);
    // E as bordas DOWN+UP chegam no buffer mesmo com o estado já solto
    // (dados bufferizados são independentes da leitura de estado — as
    // bordas ficam na fila até o jogo drenar o buffer).
    set_mouse_button(0, false);
    let (ret, n) = get_device_data(&mut m, dev, 4);
    assert_eq!((ret, n), (0, 2));
    assert_eq!(read_event(&m, 0), (DIMOFS_BUTTON0, 0x80));
    assert_eq!(read_event(&m, 1), (DIMOFS_BUTTON0, 0x00));

    // --- Delta relativo continua pelo diff de eixo (não pela fila). ---
    move_mouse(7, -3, 0);
    let (ret, n) = get_device_data(&mut m, dev, 4);
    assert_eq!((ret, n), (0, 1));
    assert_eq!(read_event(&m, 0), (0, 7)); // X; Y não está no formato

    reset_all();
}
