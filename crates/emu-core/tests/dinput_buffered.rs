//! Teste de integração: DirectInput com buffer — `GetDeviceData` +
//! `SetEventNotification` + `SetDataFormat` (parse do `DIDATAFORMAT`).
//!
//! O estado do `emu-input` é global do processo e os testes de um mesmo
//! binário rodam em paralelo — por isso TODAS as asserções estão numa só
//! função, sequencial, com `reset_all()` no início e no fim (mesmo padrão
//! do `dinput_delivery.rs`).

/// Os testes compartilham statics globais do HLE (DI_PROPS_*,
/// DI_DATA_FORMATS, ACQUIRED_DEVS) keyeadas por endereços de guest que
/// COLIDEM entre testes (todo teste monta a mesma máquina) — sem
/// serializar, um teste vê props/fila de outro (corrida que quebrou o CI
/// 50010038799). Guard adquirido em cada teste.
static DI_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;
use emu_input::{

    BUTTON_A, STICK_LEFT, move_mouse, reset_all, set_axis, set_button, set_key,
};

const SCRATCH: u32 = 0x1000_0000;
const STACK_TOP: u32 = 0x0020_0000;
const GUID_ADDR: u32 = SCRATCH + 0x200;
const DEV_OUT_ADDR: u32 = SCRATCH + 0x210;
const STATE_ADDR: u32 = SCRATCH + 0x300;
const FMT_ADDR: u32 = SCRATCH + 0x700;
const OBJ_ADDR: u32 = SCRATCH + 0x800;
const DATA_ADDR: u32 = SCRATCH + 0x900;
const COUNT_ADDR: u32 = SCRATCH + 0xA00;

const GUID_SYS_KEYBOARD: [u8; 16] = [
    0x61, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_SYS_MOUSE: [u8; 16] = [
    0x60, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_EMU_GAMEPAD: [u8; 16] = [
    0x62, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];

const DIERR_INVALIDPARAM: u32 = 0x8007_0057;
const DIERR_NOTBUFFERED: u32 = 0x8004_0207;
const DI_BUFFEROVERFLOW: u32 = 1;
const DIGDD_PEEK: u32 = 0x0000_0001;

const DIK_X: u8 = 45;
const DIK_SPACE: u8 = 57;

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

/// Escreve um `DIDATAFORMAT` em `FMT_ADDR` com os objetos dados
/// (`(dwOfs, dwType)` — tipo com o byte baixo da família) e devolve o
/// endereço do formato. `dwDataSize` é o tamanho do estado.
fn write_data_format(
    m: &mut emu_core::Machine,
    data_size: u32,
    objects: &[(u32, u32)],
) -> u32 {
    m.memory_write_u32(FMT_ADDR, 24).unwrap(); // dwSize
    m.memory_write_u32(FMT_ADDR + 4, 16).unwrap(); // dwObjSize
    m.memory_write_u32(FMT_ADDR + 8, 0).unwrap(); // dwFlags
    m.memory_write_u32(FMT_ADDR + 12, data_size).unwrap();
    m.memory_write_u32(FMT_ADDR + 16, objects.len() as u32).unwrap();
    m.memory_write_u32(FMT_ADDR + 20, OBJ_ADDR).unwrap();
    for (i, (ofs, ty)) in objects.iter().enumerate() {
        let base = OBJ_ADDR + (i as u32) * 16;
        m.memory_write_u32(base, 0).unwrap(); // pguid (NULL — não usado)
        m.memory_write_u32(base + 4, *ofs).unwrap();
        m.memory_write_u32(base + 8, *ty).unwrap();
        m.memory_write_u32(base + 12, 0).unwrap();
    }
    FMT_ADDR
}

fn set_data_format(m: &mut emu_core::Machine, this: u32, fmt: u32) -> (u32, u32) {
    let args: [u32; 8] = [fmt, 0, 0, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(m, "IDirectInputDevice8", 11, this, &args).unwrap()
}

/// `SetProperty(DIPROP_BUFFERSIZE)` no device (DIPH_DEVICE).
fn set_buffersize(m: &mut emu_core::Machine, this: u32, size: u32) -> (u32, u32) {
    // GUID = MAKEDIPROP(1): inteiro 1 nos primeiros 4 bytes, resto zero.
    let mut guid = [0u8; 16];
    guid[0] = 1;
    m.memory_write_buf(GUID_ADDR, &guid).unwrap();
    // DIPROPDWORD: dwSize=20, dwHeaderSize=16, dwObj=0, dwHow=0, dwData.
    m.memory_write_u32(STATE_ADDR, 20).unwrap();
    m.memory_write_u32(STATE_ADDR + 4, 16).unwrap();
    m.memory_write_u32(STATE_ADDR + 8, 0).unwrap();
    m.memory_write_u32(STATE_ADDR + 12, 0).unwrap();
    m.memory_write_u32(STATE_ADDR + 16, size).unwrap();
    let args: [u32; 8] = [GUID_ADDR, STATE_ADDR, 0, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(m, "IDirectInputDevice8", 6, this, &args).unwrap()
}

/// `SetProperty(DIPROP_DEADZONE)` num objeto (DIPH_BYOFFSET, dwObj=ofs).
fn set_deadzone(m: &mut emu_core::Machine, this: u32, ofs: u32, value: u32) -> (u32, u32) {
    // GUID = MAKEDIPROP(5): DEADZONE no header real (`dinput.h`).
    let mut guid = [0u8; 16];
    guid[0] = 5;
    m.memory_write_buf(GUID_ADDR, &guid).unwrap();
    m.memory_write_u32(STATE_ADDR, 20).unwrap();
    m.memory_write_u32(STATE_ADDR + 4, 16).unwrap();
    m.memory_write_u32(STATE_ADDR + 8, ofs).unwrap();
    m.memory_write_u32(STATE_ADDR + 12, 1).unwrap(); // DIPH_BYOFFSET
    m.memory_write_u32(STATE_ADDR + 16, value).unwrap();
    let args: [u32; 8] = [GUID_ADDR, STATE_ADDR, 0, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(m, "IDirectInputDevice8", 6, this, &args).unwrap()
}

fn get_device_data(
    m: &mut emu_core::Machine,
    this: u32,
    rgdod: u32,
    want: u32,
    flags: u32,
) -> (u32, u32) {
    m.memory_write_u32(COUNT_ADDR, want).unwrap();
    let args: [u32; 8] = [16, rgdod, COUNT_ADDR, flags, 0, 0, 0, 0];
    let (ret, n) =
        emu_core::d3d8::dispatch(m, "IDirectInputDevice8", 10, this, &args).unwrap();
    (ret, n)
}

fn read_event(m: &emu_core::Machine, i: u32) -> (u32, u32, u32, u32) {
    let base = DATA_ADDR + i * 16;
    (
        m.mem.read_u32(base).unwrap(),
        m.mem.read_u32(base + 4).unwrap(),
        m.mem.read_u32(base + 8).unwrap(),
        m.mem.read_u32(base + 12).unwrap(),
    )
}

fn count_out(m: &emu_core::Machine) -> u32 {
    m.mem.read_u32(COUNT_ADDR).unwrap()
}

fn get_device_state(m: &mut emu_core::Machine, this: u32, size: u32) {
    let args: [u32; 8] = [size, STATE_ADDR, 0, 0, 0, 0, 0, 0];
    let (ret, _n) =
        emu_core::d3d8::dispatch(m, "IDirectInputDevice8", 9, this, &args).unwrap();
    assert_eq!(ret, 0);
}

#[test]
fn buffered_keyboard_peek_overflow_count_and_event() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    reset_all();
    let mut m = setup();

    // --- Teclado: formato com 2 teclas (X=45, SPACE=57, botões). ---
    let dev = create_device(&mut m, &GUID_SYS_KEYBOARD);
    // Sem formato: GetDeviceData é INVALIDPARAM.
    let (ret, n) = get_device_data(&mut m, dev, DATA_ADDR, 4, 0);
    assert_eq!((ret, n), (DIERR_INVALIDPARAM, 4));
    // Formato NULL / inválido: INVALIDPARAM.
    assert_eq!(set_data_format(&mut m, dev, 0).0, DIERR_INVALIDPARAM);
    m.memory_write_u32(FMT_ADDR, 0).unwrap(); // dwSize = 0
    assert_eq!(set_data_format(&mut m, dev, FMT_ADDR).0, DIERR_INVALIDPARAM);
    // Formato válido.
    let fmt = write_data_format(&mut m, 256, &[(DIK_X as u32, 0x0C), (DIK_SPACE as u32, 0x0C)]);
    assert_eq!(set_data_format(&mut m, dev, fmt), (0, 1));
    // Sem BUFFERSIZE: NOTBUFFERED.
    let (ret, n) = get_device_data(&mut m, dev, DATA_ADDR, 4, 0);
    assert_eq!((ret, n), (DIERR_NOTBUFFERED, 4));
    assert_eq!(set_buffersize(&mut m, dev, 16).0, 0);
    // Baseline: nada pressionado → 0 itens.
    let (ret, _n) = get_device_data(&mut m, dev, DATA_ADDR, 4, 0);
    assert_eq!(ret, 0);
    assert_eq!(count_out(&m), 0);

    // --- 1 evento: pressiona X. ---
    set_key(DIK_X, true);
    let (ret, _n) = get_device_data(&mut m, dev, DATA_ADDR, 4, 0);
    assert_eq!(ret, 0);
    assert_eq!(count_out(&m), 1);
    let (ofs, data, ts, seq) = read_event(&m, 0);
    assert_eq!(ofs, DIK_X as u32);
    assert_eq!(data, 0x80);
    // Timestamp é o `tick_count` (ms desde o boot); na máquina de teste
    // nenhuma instrução rodou, então é 0 — o que importa é ser o relógio
    // do emulador, não um valor inventado.
    assert_eq!(ts, m.tick_count());
    assert!(seq >= 1, "sequence começa em 1");
    // Consumido: segunda leitura dá 0.
    let (ret, _n) = get_device_data(&mut m, dev, DATA_ADDR, 4, 0);
    assert_eq!(ret, 0);
    assert_eq!(count_out(&m), 0);

    // --- PEEK não consome. ---
    set_key(DIK_SPACE, true);
    let (ret, _n) = get_device_data(&mut m, dev, DATA_ADDR, 4, DIGDD_PEEK);
    assert_eq!(ret, 0);
    assert_eq!(count_out(&m), 1);
    assert_eq!(read_event(&m, 0).0, DIK_SPACE as u32);
    let (ret, _n) = get_device_data(&mut m, dev, DATA_ADDR, 4, 0);
    assert_eq!(ret, 0);
    assert_eq!(count_out(&m), 1);
    assert_eq!(read_event(&m, 0).0, DIK_SPACE as u32);

    // --- Só conta (rgdod NULL) não consome. ---
    set_key(DIK_X, false); // solta X → +1 evento
    let (ret, _n) = get_device_data(&mut m, dev, 0, 4, 0);
    assert_eq!(ret, 0);
    assert_eq!(count_out(&m), 1);
    let (ret, _n) = get_device_data(&mut m, dev, DATA_ADDR, 4, 0);
    assert_eq!(ret, 0);
    assert_eq!(count_out(&m), 1);
    assert_eq!(read_event(&m, 0).0, DIK_X as u32);
    assert_eq!(read_event(&m, 0).1, 0x00); // solto

    // --- Transbordo: buffer 2, 3 eventos (coleta entre cada transição
    // via GetDeviceState, que alimenta o buffer sem drenar a fila). ---
    assert_eq!(set_buffersize(&mut m, dev, 2).0, 0);
    set_key(DIK_X, true);
    get_device_state(&mut m, dev, 256); // ev1: X pressionado
    set_key(DIK_X, false);
    get_device_state(&mut m, dev, 256); // ev2: X solto
    set_key(DIK_SPACE, false);
    get_device_state(&mut m, dev, 256); // ev3: SPACE solto → descarta ev1
    let (ret, _n) = get_device_data(&mut m, dev, DATA_ADDR, 4, 0);
    assert_eq!(ret, DI_BUFFEROVERFLOW);
    assert_eq!(count_out(&m), 2);
    // Os 2 restantes são os mais novos (solta X, solta SPACE).
    assert_eq!(read_event(&m, 0).0, DIK_X as u32);
    assert_eq!(read_event(&m, 1).0, DIK_SPACE as u32);
    // O transbordo é reportado uma só vez.
    let (ret, _n) = get_device_data(&mut m, dev, DATA_ADDR, 4, 0);
    assert_eq!(ret, 0);
    assert_eq!(count_out(&m), 0);
    assert_eq!(set_buffersize(&mut m, dev, 16).0, 0);

    // --- SetEventNotification: o evento é sinalizado com dados novos. ---
    let hevent = m.create_sync(1, 0, i32::MAX); // evento manual, não sinalizado
    assert_eq!(m.sync_count(hevent), Some(0));
    let args: [u32; 8] = [hevent, 0, 0, 0, 0, 0, 0, 0];
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 12, dev, &args).unwrap();
    assert_eq!((ret, n), (0, 1));
    set_key(DIK_X, true);
    get_device_state(&mut m, dev, 256); // coleta + sinaliza
    assert_eq!(m.sync_count(hevent), Some(1));
    // Limpa a notificação (NULL): o próximo evento não sinaliza.
    let args: [u32; 8] = [0, 0, 0, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 12, dev, &args).unwrap();
    set_key(DIK_X, false);
    get_device_state(&mut m, dev, 256);
    assert_eq!(m.sync_count(hevent), Some(1));

    // --- Mouse: delta relativo vira evento. ---
    let mouse = create_device(&mut m, &GUID_SYS_MOUSE);
    // lX (ofs 0, RELAXIS=0x01) + botão 0 (ofs 12, BUTTON=0x0C).
    let fmt = write_data_format(&mut m, 20, &[(0, 0x01), (12, 0x0C)]);
    assert_eq!(set_data_format(&mut m, mouse, fmt).0, 0);
    assert_eq!(set_buffersize(&mut m, mouse, 16).0, 0);
    let (ret, _n) = get_device_data(&mut m, mouse, DATA_ADDR, 4, 0); // baseline
    assert_eq!(ret, 0);
    assert_eq!(count_out(&m), 0);
    move_mouse(5, 0, 0);
    let (ret, _n) = get_device_data(&mut m, mouse, DATA_ADDR, 4, 0);
    assert_eq!(ret, 0);
    assert_eq!(count_out(&m), 1);
    assert_eq!(read_event(&m, 0).0, 0);
    assert_eq!(read_event(&m, 0).1, 5);
    // O delta foi consumido: sem movimento novo, 0 itens.
    let (ret, _n) = get_device_data(&mut m, mouse, DATA_ADDR, 4, 0);
    assert_eq!(ret, 0);
    assert_eq!(count_out(&m), 0);

    // --- Gamepad: botão + deadzone no eixo. ---
    let pad = create_device(&mut m, &GUID_EMU_GAMEPAD);
    // lX (ofs 0, ABSAXIS=0x02) + botão A (ofs 52, BUTTON=0x0C — A é o
    // índice 4 do `JOY_BUTTON_MAP`, ou seja, `rgbButtons[4]` = 48+4).
    let fmt = write_data_format(&mut m, 272, &[(0, 0x02), (52, 0x0C)]);
    assert_eq!(set_data_format(&mut m, pad, fmt).0, 0);
    assert_eq!(set_buffersize(&mut m, pad, 16).0, 0);
    // Deadzone 5000 no lX (MAKEDIPROP(5) — o id real do header).
    assert_eq!(set_deadzone(&mut m, pad, 0, 5000).0, 0);
    let (ret, _n) = get_device_data(&mut m, pad, DATA_ADDR, 4, 0); // baseline
    assert_eq!(ret, 0);
    // Eixo a 0.3 → 300, dentro da deadzone (limiar 500) → sem evento.
    set_axis(STICK_LEFT, 0.3, 0.0);
    let (ret, _n) = get_device_data(&mut m, pad, DATA_ADDR, 4, 0);
    assert_eq!(ret, 0);
    assert_eq!(count_out(&m), 0);
    // Eixo a 0.8 → 800, fora da deadzone → 1 evento com o valor.
    set_axis(STICK_LEFT, 0.8, 0.0);
    let (ret, _n) = get_device_data(&mut m, pad, DATA_ADDR, 4, 0);
    assert_eq!(ret, 0);
    assert_eq!(count_out(&m), 1);
    assert_eq!(read_event(&m, 0).0, 0);
    assert_eq!(read_event(&m, 0).1, 800);
    // Botão A → evento no offset 52.
    set_button(BUTTON_A, true);
    let (ret, _n) = get_device_data(&mut m, pad, DATA_ADDR, 4, 0);
    assert_eq!(ret, 0);
    assert_eq!(count_out(&m), 1);
    assert_eq!(read_event(&m, 0).0, 52);
    assert_eq!(read_event(&m, 0).1, 0x80);

    reset_all();
}
