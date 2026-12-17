//! Teste de integração: DirectInput state stores — `IDirectInput8`:
//! `GetDeviceStatus`, `FindDevice`, `EnumDevicesBySemantics`; e
//! `IDirectInputDevice8`: `SetCooperativeLevel`/`SetDataFormat` guardam,
//! `EnumObjects` enumera os objetos reais (eixos/botões/teclas) com o
//! filtro `DIDFT_*`, `GetProperty`/`SetProperty` fazem round-trip com
//! validação, `GetObjectInfo`/`GetDeviceInfo` escrevem os structs reais.
//!
//! Segue o padrão de `directinput.rs`: o callback do guest é um trechinho
//! de x86 escrito na memória do guest (o interpretador o executa via
//! `call_guest`).

/// Os testes compartilham statics globais do HLE (DI_PROPS_*,
/// DI_DATA_FORMATS, ACQUIRED_DEVS) keyeadas por endereços de guest que
/// COLIDEM entre testes (todo teste monta a mesma máquina) — sem
/// serializar, um teste vê props/fila de outro (corrida que quebrou o CI
/// 50010038799). Guard adquirido em cada teste.
static DI_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;


const SCRATCH: u32 = 0x1000_0000;
const STACK_TOP: u32 = 0x0020_0000;
const CB_ADDR: u32 = SCRATCH;
const CB_STOP_ADDR: u32 = SCRATCH + 0x40;
const LAST_ADDR: u32 = SCRATCH + 0x100; // último lpddi/lpddoi visto pelo callback
const COUNT_ADDR: u32 = SCRATCH + 0x104; // nº de chamadas ao callback
const GUID_ADDR: u32 = SCRATCH + 0x200; // GUID de 16 bytes p/ CreateDevice
const DEV_OUT_ADDR: u32 = SCRATCH + 0x210; // `this` devolvido
const OUT_ADDR: u32 = SCRATCH + 0x300; // buffer de saída (instância/objeto/prop)
const NAME_ADDR: u32 = SCRATCH + 0x600; // string p/ FindDevice
const FMT_ADDR: u32 = SCRATCH + 0x700; // `DIDATAFORMAT` fake p/ SetDataFormat

const GUID_SYS_KEYBOARD: [u8; 16] = [
    0x61, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_SYS_MOUSE: [u8; 16] = [
    0x60, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_EMU_GAMEPAD: [u8; 16] = [
    0x62, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_UNKNOWN: [u8; 16] = [
    0x99, 0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0x00, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
];

const DIERR_NOTFOUND: u32 = 0x8007_0000;
const DIERR_OBJECTNOTFOUND: u32 = 0x8007_0001;
const DIERR_INVALIDPARAM: u32 = 0x8007_0057;
const DIERR_UNSUPPORTED: u32 = 0x8000_4001;

/// Callback do guest (x86, stdcall, 2 args), devolve `DIENUM_CONTINUE` (1):
/// guarda o 1º arg em LAST_ADDR e incrementa COUNT_ADDR.
fn callback_code() -> Vec<u8> {
    let mut code = vec![0x8b, 0x44, 0x24, 0x04];
    code.push(0xa3);
    code.extend_from_slice(&LAST_ADDR.to_le_bytes());
    code.push(0xa1);
    code.extend_from_slice(&COUNT_ADDR.to_le_bytes());
    code.push(0x40);
    code.push(0xa3);
    code.extend_from_slice(&COUNT_ADDR.to_le_bytes());
    code.extend_from_slice(&[0xb8, 0x01, 0x00, 0x00, 0x00]);
    code.extend_from_slice(&[0xc2, 0x08, 0x00]);
    code
}

/// Callback do guest que devolve `DIENUM_STOP` (0).
fn callback_stop_code() -> Vec<u8> {
    let mut code = vec![0x8b, 0x44, 0x24, 0x04];
    code.push(0xa3);
    code.extend_from_slice(&LAST_ADDR.to_le_bytes());
    code.push(0xa1);
    code.extend_from_slice(&COUNT_ADDR.to_le_bytes());
    code.push(0x40);
    code.push(0xa3);
    code.extend_from_slice(&COUNT_ADDR.to_le_bytes());
    code.extend_from_slice(&[0x31, 0xc0, 0xc2, 0x08, 0x00]);
    code
}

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
    m.memory_write_buf(CB_ADDR, &callback_code()).unwrap();
    m.memory_write_buf(CB_STOP_ADDR, &callback_stop_code())
        .unwrap();
    m.memory_write_u32(LAST_ADDR, 0).unwrap();
    m.memory_write_u32(COUNT_ADDR, 0).unwrap();
    m
}

/// Cria um dispositivo pelo GUID e devolve o `this`.
fn create_device(m: &mut emu_core::Machine, guid: &[u8; 16]) -> u32 {
    m.memory_write_buf(GUID_ADDR, guid).unwrap();
    let args: [u32; 8] = [GUID_ADDR, DEV_OUT_ADDR, 0, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(m, "IDirectInput8", 3, 0, &args).unwrap();
    assert_eq!(ret, 0); // DI_OK
    m.mem.read_u32(DEV_OUT_ADDR).unwrap()
}

fn count(m: &emu_core::Machine) -> u32 {
    m.mem.read_u32(COUNT_ADDR).unwrap()
}

fn last(m: &emu_core::Machine) -> u32 {
    m.mem.read_u32(LAST_ADDR).unwrap()
}

/// Lê `buf.len()` bytes da memória do guest em `addr`.
fn read_bytes(m: &emu_core::Machine, addr: u32, buf: &mut [u8]) {
    for (i, b) in buf.iter_mut().enumerate() {
        *b = m.mem.read_u8(addr + i as u32).unwrap();
    }
}

/// Lê o `DIDEVICEOBJECTINSTANCEA` apontado por `addr`: (dwSize, guidType,
/// dwOfs, dwType, tszName).
fn read_object(m: &emu_core::Machine, addr: u32) -> (u32, [u8; 16], u32, u32, String) {
    let dw_size = m.mem.read_u32(addr).unwrap();
    let mut guid = [0u8; 16];
    for (i, b) in guid.iter_mut().enumerate() {
        *b = m.mem.read_u8(addr + 4 + i as u32).unwrap();
    }
    let dw_ofs = m.mem.read_u32(addr + 20).unwrap();
    let dw_type = m.mem.read_u32(addr + 24).unwrap();
    let mut name = Vec::new();
    for i in 0..260 {
        let b = m.mem.read_u8(addr + 32 + i).unwrap();
        if b == 0 {
            break;
        }
        name.push(b);
    }
    (
        dw_size,
        guid,
        dw_ofs,
        dw_type,
        String::from_utf8(name).unwrap(),
    )
}

/// "GUID" de uma propriedade (`MAKEDIPROP(n)`): inteiro `n` nos primeiros
/// 4 bytes, resto zero.
fn diprop_guid(id: u32) -> [u8; 16] {
    let mut g = [0u8; 16];
    g[0..4].copy_from_slice(&id.to_le_bytes());
    g
}

/// Escreve um `DIPROPDWORD` (20 bytes) em OUT_ADDR: header (dwSize=20,
/// dwHeaderSize=16, dwObj, dwHow) + dwData. Devolve o endereço do GUID.
fn write_diprop_dword(
    m: &mut emu_core::Machine,
    id: u32,
    dw_obj: u32,
    dw_how: u32,
    data: u32,
) -> u32 {
    m.memory_write_buf(GUID_ADDR, &diprop_guid(id)).unwrap();
    m.memory_write_u32(OUT_ADDR, 20).unwrap();
    m.memory_write_u32(OUT_ADDR + 4, 16).unwrap();
    m.memory_write_u32(OUT_ADDR + 8, dw_obj).unwrap();
    m.memory_write_u32(OUT_ADDR + 12, dw_how).unwrap();
    m.memory_write_u32(OUT_ADDR + 16, data).unwrap();
    GUID_ADDR
}

/// Escreve um `DIPROPRANGE` (24 bytes) em OUT_ADDR. Devolve o endereço do GUID.
fn write_diprop_range(
    m: &mut emu_core::Machine,
    dw_obj: u32,
    dw_how: u32,
    lmin: i32,
    lmax: i32,
) -> u32 {
    // `DIPROP_RANGE` é `MAKEDIPROP(4)` no header real (`dinput.h` do Wine;
    // a numeração antiga do código usava 7 — corrigido no round 4).
    m.memory_write_buf(GUID_ADDR, &diprop_guid(4)).unwrap();
    m.memory_write_u32(OUT_ADDR, 24).unwrap();
    m.memory_write_u32(OUT_ADDR + 4, 16).unwrap();
    m.memory_write_u32(OUT_ADDR + 8, dw_obj).unwrap();
    m.memory_write_u32(OUT_ADDR + 12, dw_how).unwrap();
    m.memory_write_u32(OUT_ADDR + 16, lmin as u32).unwrap();
    m.memory_write_u32(OUT_ADDR + 20, lmax as u32).unwrap();
    GUID_ADDR
}

fn get_property(m: &mut emu_core::Machine, this: u32, guid: u32) -> (u32, u32) {
    let args: [u32; 8] = [guid, OUT_ADDR, 0, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(m, "IDirectInputDevice8", 5, this, &args).unwrap()
}

fn set_property(m: &mut emu_core::Machine, this: u32, guid: u32) -> (u32, u32) {
    let args: [u32; 8] = [guid, OUT_ADDR, 0, 0, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(m, "IDirectInputDevice8", 6, this, &args).unwrap()
}

#[test]
fn get_device_status_known_guid_ok_unknown_not_found() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    for (guid, want) in [
        (&GUID_SYS_KEYBOARD, 0u32),
        (&GUID_SYS_MOUSE, 0u32),
        (&GUID_EMU_GAMEPAD, 0u32),
        (&GUID_UNKNOWN, DIERR_NOTFOUND),
    ] {
        m.memory_write_buf(GUID_ADDR, guid).unwrap();
        let args: [u32; 8] = [GUID_ADDR, 0, 0, 0, 0, 0, 0, 0];
        let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirectInput8", 5, 0, &args).unwrap();
        assert_eq!((ret, n), (want, 1));
    }
}

#[test]
fn find_device_by_guid_and_by_name() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    // Por GUID.
    m.memory_write_buf(GUID_ADDR, &GUID_SYS_KEYBOARD).unwrap();
    let args: [u32; 8] = [GUID_ADDR, 0, OUT_ADDR, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirectInput8", 8, 0, &args).unwrap();
    assert_eq!((ret, n), (0, 3));
    let mut out = [0u8; 16];
    read_bytes(&m, OUT_ADDR, &mut out);
    assert_eq!(out, GUID_SYS_KEYBOARD);
    // Por nome (case-insensitive).
    m.memory_write_buf(NAME_ADDR, b"mOuSe\0").unwrap();
    let args: [u32; 8] = [0, NAME_ADDR, OUT_ADDR, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(&mut m, "IDirectInput8", 8, 0, &args).unwrap();
    assert_eq!(ret, 0);
    read_bytes(&m, OUT_ADDR, &mut out);
    assert_eq!(out, GUID_SYS_MOUSE);
    // Desconhecido.
    m.memory_write_buf(GUID_ADDR, &GUID_UNKNOWN).unwrap();
    let args: [u32; 8] = [GUID_ADDR, 0, OUT_ADDR, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(&mut m, "IDirectInput8", 8, 0, &args).unwrap();
    assert_eq!(ret, DIERR_NOTFOUND);
}

#[test]
fn enum_devices_by_semantics_enumerates_three() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let args: [u32; 8] = [0x1234, CB_ADDR, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirectInput8", 9, 0, &args).unwrap();
    assert_eq!((ret, n), (0, 5));
    assert_eq!(count(&m), 3);
}

#[test]
fn enum_objects_mouse_all_axes_and_buttons() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let dev = create_device(&mut m, &GUID_SYS_MOUSE);
    let args: [u32; 8] = [CB_ADDR, 0x1234, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 4, dev, &args).unwrap();
    assert_eq!((ret, n), (0, 3));
    assert_eq!(count(&m), 11); // 3 eixos + 8 botões
    // O último enumerado é o botão 7: ofs 19, tipo botão instância 7.
    let (dw_size, _guid, dw_ofs, dw_type, name) = read_object(&m, last(&m));
    assert_eq!(dw_size, 316);
    assert_eq!(dw_ofs, 19);
    assert_eq!(dw_type, 0x0000_0704);
    assert_eq!(name, "Button 7");
}

#[test]
fn enum_objects_filter_axis_only_and_button_only() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let dev = create_device(&mut m, &GUID_SYS_MOUSE);
    // DIDFT_AXIS (0x3): só os 3 eixos.
    let args: [u32; 8] = [CB_ADDR, 0x1234, 0x3, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 4, dev, &args).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(count(&m), 3);
    let (_dw_size, guid, dw_ofs, dw_type, name) = read_object(&m, last(&m));
    assert_eq!(dw_ofs, 8); // Z
    assert_eq!(dw_type, 0x0000_0201); // DIDFT_RELAXIS | instância 2
    assert_eq!(name, "Z-Axis");
    assert_eq!(guid[0], 0xe2); // GUID_ZAxis
    // Gamepad, DIDFT_BUTTON (0xC): os 32 botões (A2, missão DirectInput).
    let mut m = setup();
    let dev = create_device(&mut m, &GUID_EMU_GAMEPAD);
    let args: [u32; 8] = [CB_ADDR, 0x1234, 0x0c, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 4, dev, &args).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(count(&m), 32);
    let (_dw_size, _guid, dw_ofs, dw_type, _name) = read_object(&m, last(&m));
    assert_eq!(dw_ofs, 79); // botão 31
    assert_eq!(dw_type, 0x0000_1f04);
}

#[test]
fn enum_objects_keyboard_256_keys_with_names() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let dev = create_device(&mut m, &GUID_SYS_KEYBOARD);
    let args: [u32; 8] = [CB_ADDR, 0x1234, 0, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 4, dev, &args).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(count(&m), 256);
    // O último enumerado é o DIK 0xFF: ofs 0xFF, tipo botão instância 0xFF.
    let (dw_size, _guid, dw_ofs, dw_type, name) = read_object(&m, last(&m));
    assert_eq!(dw_size, 316);
    assert_eq!(dw_ofs, 0xff);
    assert_eq!(dw_type, 0x0000_ff04);
    assert_eq!(name, "");
}

#[test]
fn enum_objects_stop_halts_enumeration() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let dev = create_device(&mut m, &GUID_SYS_MOUSE);
    let args: [u32; 8] = [CB_STOP_ADDR, 0x1234, 0, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 4, dev, &args).unwrap();
    assert_eq!(ret, 0);
    assert_eq!(count(&m), 1);
}

#[test]
fn set_cooperative_level_stores_and_validates() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let dev = create_device(&mut m, &GUID_SYS_KEYBOARD);
    // DISCL_NONEXCLUSIVE (2) | DISCL_FOREGROUND (4) = 0x6: OK.
    let args: [u32; 8] = [0x10000, 0x6, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 13, dev, &args).unwrap();
    assert_eq!((ret, n), (0, 2));
    assert_eq!(m.com_data(dev, 1), 0x10000); // hwnd guardado
    assert_eq!(m.com_data(dev, 2), 0x6); // flags guardados
    // Sem modo (0) e com os dois modos (0x3): DIERR_INVALIDPARAM.
    for flags in [0u32, 0x3] {
        let args: [u32; 8] = [0x10000, flags, 0, 0, 0, 0, 0, 0];
        let (ret, _n) =
            emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 13, dev, &args).unwrap();
        assert_eq!(ret, DIERR_INVALIDPARAM);
    }
    // O valor guardado não mudou após as tentativas inválidas.
    assert_eq!(m.com_data(dev, 2), 0x6);
}

#[test]
fn set_data_format_stores_pointer_and_rejects_null() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let dev = create_device(&mut m, &GUID_SYS_MOUSE);
    // Formato válido (`SetDataFormat` valida o `DIDATAFORMAT` desde o
    // round 4): 1 objeto (lX, RELAXIS), estado de 20 bytes.
    m.memory_write_u32(FMT_ADDR, 24).unwrap();
    m.memory_write_u32(FMT_ADDR + 4, 16).unwrap();
    m.memory_write_u32(FMT_ADDR + 8, 0).unwrap();
    m.memory_write_u32(FMT_ADDR + 12, 20).unwrap();
    m.memory_write_u32(FMT_ADDR + 16, 1).unwrap();
    m.memory_write_u32(FMT_ADDR + 20, FMT_ADDR + 24).unwrap();
    m.memory_write_u32(FMT_ADDR + 24, 0).unwrap();
    m.memory_write_u32(FMT_ADDR + 28, 0).unwrap();
    m.memory_write_u32(FMT_ADDR + 32, 0x01).unwrap();
    m.memory_write_u32(FMT_ADDR + 36, 0).unwrap();
    let args: [u32; 8] = [FMT_ADDR, 0, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 11, dev, &args).unwrap();
    assert_eq!((ret, n), (0, 1));
    assert_eq!(m.com_data(dev, 3), FMT_ADDR);
    let args: [u32; 8] = [0, 0, 0, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 11, dev, &args).unwrap();
    assert_eq!(ret, DIERR_INVALIDPARAM);
    // Formato inválido (dwSize = 0) também é INVALIDPARAM.
    m.memory_write_u32(FMT_ADDR, 0).unwrap();
    let args: [u32; 8] = [FMT_ADDR, 0, 0, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 11, dev, &args).unwrap();
    assert_eq!(ret, DIERR_INVALIDPARAM);
}

#[test]
fn set_get_property_dword_roundtrip_and_defaults() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let dev = create_device(&mut m, &GUID_EMU_GAMEPAD);
    // Defaults sem SetProperty: DEADZONE 0, SATURATION 10000, AXISMODE 0.
    // Ids reais do `dinput.h`: DEADZONE=5, SATURATION=6, AXISMODE=2.
    for (id, want) in [(5u32, 0u32), (6, 10000), (2, 0)] {
        let guid = write_diprop_dword(&mut m, id, 0, 0, 0);
        let (ret, n) = get_property(&mut m, dev, guid);
        assert_eq!((ret, n), (0, 2)); // GetProperty limpa 2 args
        assert_eq!(m.mem.read_u32(OUT_ADDR + 16).unwrap(), want);
    }
    // Round-trip: BUFFERSIZE = 128.
    let guid = write_diprop_dword(&mut m, 1, 0, 0, 128);
    let (ret, n) = set_property(&mut m, dev, guid);
    assert_eq!((ret, n), (0, 2));
    let guid = write_diprop_dword(&mut m, 1, 0, 0, 0);
    let (ret, _n) = get_property(&mut m, dev, guid);
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(OUT_ADDR + 16).unwrap(), 128);
}

#[test]
fn set_property_validates_axis_mode_and_ffgain() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let dev = create_device(&mut m, &GUID_EMU_GAMEPAD);
    // AXISMODE = 2: inválido.
    let guid = write_diprop_dword(&mut m, 2, 0, 0, 2);
    let (ret, _n) = set_property(&mut m, dev, guid);
    assert_eq!(ret, DIERR_INVALIDPARAM);
    // AXISMODE = 1 (REL): OK.
    let guid = write_diprop_dword(&mut m, 2, 0, 0, 1);
    let (ret, _n) = set_property(&mut m, dev, guid);
    assert_eq!(ret, 0);
    // FFGAIN = 10001: inválido (`DIPROP_FFGAIN` é `MAKEDIPROP(7)`).
    let guid = write_diprop_dword(&mut m, 7, 0, 0, 10001);
    let (ret, _n) = set_property(&mut m, dev, guid);
    assert_eq!(ret, DIERR_INVALIDPARAM);
    // FFGAIN = 5000: OK.
    let guid = write_diprop_dword(&mut m, 7, 0, 0, 5000);
    let (ret, _n) = set_property(&mut m, dev, guid);
    assert_eq!(ret, 0);
}

#[test]
fn set_get_property_range_roundtrip_and_invalid() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let dev = create_device(&mut m, &GUID_EMU_GAMEPAD);
    // Default sem SetProperty: -1000..1000.
    let guid = write_diprop_range(&mut m, 0, 1, 0, 0);
    let (ret, _n) = get_property(&mut m, dev, guid);
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(OUT_ADDR + 16).unwrap(), (-1000i32) as u32);
    assert_eq!(m.mem.read_u32(OUT_ADDR + 20).unwrap(), 1000);
    // Round-trip: -500..500 no eixo X (offset 0).
    let guid = write_diprop_range(&mut m, 0, 1, -500, 500);
    let (ret, _n) = set_property(&mut m, dev, guid);
    assert_eq!(ret, 0);
    let guid = write_diprop_range(&mut m, 0, 1, 0, 0);
    let (ret, _n) = get_property(&mut m, dev, guid);
    assert_eq!(ret, 0);
    assert_eq!(m.mem.read_u32(OUT_ADDR + 16).unwrap(), (-500i32) as u32);
    assert_eq!(m.mem.read_u32(OUT_ADDR + 20).unwrap(), 500);
    // lMin >= lMax: inválido.
    let guid = write_diprop_range(&mut m, 0, 1, 500, 500);
    let (ret, _n) = set_property(&mut m, dev, guid);
    assert_eq!(ret, DIERR_INVALIDPARAM);
}

#[test]
fn get_set_property_unknown_is_unsupported() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let dev = create_device(&mut m, &GUID_SYS_KEYBOARD);
    // GUID que não é MAKEDIPROP (todos os bytes != 0 no fim).
    m.memory_write_buf(GUID_ADDR, &GUID_UNKNOWN).unwrap();
    m.memory_write_u32(OUT_ADDR, 20).unwrap();
    let (ret, _n) = get_property(&mut m, dev, GUID_ADDR);
    assert_eq!(ret, DIERR_UNSUPPORTED);
    let (ret, _n) = set_property(&mut m, dev, GUID_ADDR);
    assert_eq!(ret, DIERR_UNSUPPORTED);
    // DIPROP_KEYNAME (20) é string — não suportada (`MAKEDIPROP(20)` no
    // header real; a numeração antiga usava 9 — corrigido no round 4).
    let guid = write_diprop_dword(&mut m, 20, 0, 0, 0);
    let (ret, _n) = get_property(&mut m, dev, guid);
    assert_eq!(ret, DIERR_UNSUPPORTED);
}

#[test]
fn get_object_info_by_offset_and_by_id() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let dev = create_device(&mut m, &GUID_SYS_MOUSE);
    // X axis por offset (DIPH_BYOFFSET=1, dwObj=0).
    m.memory_write_u32(OUT_ADDR, 316).unwrap();
    let args: [u32; 8] = [OUT_ADDR, 0, 1, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 14, dev, &args).unwrap();
    assert_eq!((ret, n), (0, 3));
    let (dw_size, guid, dw_ofs, dw_type, name) = read_object(&m, OUT_ADDR);
    assert_eq!(dw_size, 316);
    assert_eq!(guid[0], 0xe0); // GUID_XAxis
    assert_eq!(dw_ofs, 0);
    assert_eq!(dw_type, 0x0000_0001);
    assert_eq!(name, "X-Axis");
    // Y axis por ID (DIPH_BYID=2, dwObj = dwType 0x0101).
    m.memory_write_u32(OUT_ADDR, 316).unwrap();
    let args: [u32; 8] = [OUT_ADDR, 0x0101, 2, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 14, dev, &args).unwrap();
    assert_eq!(ret, 0);
    let (_dw_size, _guid, dw_ofs, dw_type, name) = read_object(&m, OUT_ADDR);
    assert_eq!(dw_ofs, 4);
    assert_eq!(dw_type, 0x0000_0101);
    assert_eq!(name, "Y-Axis");
    // Tecla Return por offset (DIK 0x1C) no teclado.
    let dev = create_device(&mut m, &GUID_SYS_KEYBOARD);
    m.memory_write_u32(OUT_ADDR, 316).unwrap();
    let args: [u32; 8] = [OUT_ADDR, 0x1c, 1, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 14, dev, &args).unwrap();
    assert_eq!(ret, 0);
    let (_dw_size, _guid, dw_ofs, dw_type, name) = read_object(&m, OUT_ADDR);
    assert_eq!(dw_ofs, 0x1c);
    assert_eq!(dw_type, 0x0000_1c04);
    assert_eq!(name, "Return");
    // Objeto inexistente.
    m.memory_write_u32(OUT_ADDR, 316).unwrap();
    let args: [u32; 8] = [OUT_ADDR, 999, 1, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 14, dev, &args).unwrap();
    assert_eq!(ret, DIERR_OBJECTNOTFOUND);
}

#[test]
fn get_device_info_writes_instance() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let dev = create_device(&mut m, &GUID_SYS_KEYBOARD);
    m.memory_write_u32(OUT_ADDR, 580).unwrap();
    let args: [u32; 8] = [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 15, dev, &args).unwrap();
    assert_eq!((ret, n), (0, 1));
    assert_eq!(m.mem.read_u32(OUT_ADDR).unwrap(), 580);
    let mut guid = [0u8; 16];
    read_bytes(&m, OUT_ADDR + 4, &mut guid);
    assert_eq!(guid, GUID_SYS_KEYBOARD);
    // Layout REAL: dwDevType em +20 (o +36 era o layout invertido antigo).
    assert_eq!(m.mem.read_u32(OUT_ADDR + 20).unwrap(), 0x13);
    // dwSize pequeno demais: DIERR_INVALIDPARAM.
    m.memory_write_u32(OUT_ADDR, 100).unwrap();
    let args: [u32; 8] = [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 15, dev, &args).unwrap();
    assert_eq!(ret, DIERR_INVALIDPARAM);
}
