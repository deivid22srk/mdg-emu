//! Teste de integração: `IDirectInput8::EnumDevices` chama o callback do
//! guest com um `DIDEVICEINSTANCEA` por dispositivo, respeitando o filtro
//! `dwDevType` (`DI8DEVCLASS_*`), e para em `DIENUM_STOP`.
//!
//! O callback do guest é um trechinho de x86 escrito na memória do guest
//! (o interpretador o executa via `call_guest`, como faz com o wndproc).

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

const SCRATCH: u32 = 0x1000_0000;
const STACK_TOP: u32 = 0x0020_0000;
const CB_ADDR: u32 = SCRATCH;
const CB_STOP_ADDR: u32 = SCRATCH + 0x40;
const LAST_ADDR: u32 = SCRATCH + 0x100; // último lpddi visto pelo callback
const COUNT_ADDR: u32 = SCRATCH + 0x104; // nº de chamadas ao callback

/// Callback do guest (x86, stdcall, 2 args), devolve `DIENUM_CONTINUE` (1):
///   mov 0x4(%esp),%eax   ; eax = lpddi
///   mov %eax,[LAST_ADDR]  ; guarda lpddi
///   mov [COUNT_ADDR],%eax ; eax = count
///   inc %eax
///   mov %eax,[COUNT_ADDR] ; count++
///   mov $1,%eax
///   ret $8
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

/// Callback do guest que registra a chamada como o de contagem, mas devolve
/// `DIENUM_STOP` (0):
///   mov 0x4(%esp),%eax / mov %eax,[LAST_ADDR] / mov [COUNT_ADDR],%eax /
///   inc %eax / mov %eax,[COUNT_ADDR] / xor %eax,%eax / ret $8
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

fn enum_devices(m: &mut emu_core::Machine, dev_class: u32, callback: u32) -> (u32, u32) {
    let args: [u32; 8] = [dev_class, callback, 0x1234, 0x1, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(m, "IDirectInput8", 4, 0, &args).unwrap()
}

/// Lê o `DIDEVICEINSTANCEA` apontado por `addr` e devolve
/// `(dwSize, guidInstance, dwDevType, tszInstanceName)`.
fn read_instance(m: &emu_core::Machine, addr: u32) -> (u32, [u8; 16], u32, String) {
    let dw_size = m.mem.read_u32(addr).unwrap();
    let mut guid = [0u8; 16];
    for (i, b) in guid.iter_mut().enumerate() {
        *b = m.mem.read_u8(addr + 4 + i as u32).unwrap();
    }
    let dev_type = m.mem.read_u32(addr + 36).unwrap();
    let mut name = Vec::new();
    for i in 0..260 {
        let b = m.mem.read_u8(addr + 40 + i).unwrap();
        if b == 0 {
            break;
        }
        name.push(b);
    }
    (
        dw_size,
        guid,
        dev_type,
        String::from_utf8(name).unwrap(),
    )
}

fn count(m: &emu_core::Machine) -> u32 {
    m.mem.read_u32(COUNT_ADDR).unwrap()
}

fn last(m: &emu_core::Machine) -> u32 {
    m.mem.read_u32(LAST_ADDR).unwrap()
}

#[test]
fn enum_devices_gamectrl_enumerates_gamepad() {
    let mut m = setup();
    let (ret, n) = enum_devices(&mut m, 4, CB_ADDR);
    assert_eq!((ret, n), (0, 4)); // DI_OK, limpa 4 args
    assert_eq!(count(&m), 1);
    let (dw_size, guid, dev_type, name) = read_instance(&m, last(&m));
    assert_eq!(dw_size, 580);
    assert_eq!(guid[0], 0x62); // GUID sintético do gamepad do emulador
    assert_eq!(dev_type, 0x15); // DI8DEVTYPE_GAMEPAD
    assert_eq!(name, "Gamepad");
}

#[test]
fn enum_devices_keyboard_enumerates_keyboard() {
    let mut m = setup();
    let (ret, _n) = enum_devices(&mut m, 3, CB_ADDR);
    assert_eq!(ret, 0);
    assert_eq!(count(&m), 1);
    let (dw_size, guid, dev_type, name) = read_instance(&m, last(&m));
    assert_eq!(dw_size, 580);
    assert_eq!(
        guid,
        [
            0x60, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54,
            0x00, 0x00
        ]
    ); // GUID_SysKeyboard
    assert_eq!(dev_type, 0x13); // DI8DEVTYPE_KEYBOARD
    assert_eq!(name, "Keyboard");
}

#[test]
fn enum_devices_pointer_enumerates_mouse() {
    let mut m = setup();
    let (ret, _n) = enum_devices(&mut m, 2, CB_ADDR);
    assert_eq!(ret, 0);
    assert_eq!(count(&m), 1);
    let (dw_size, guid, dev_type, name) = read_instance(&m, last(&m));
    assert_eq!(dw_size, 580);
    assert_eq!(
        guid,
        [
            0x61, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54,
            0x00, 0x00
        ]
    ); // GUID_SysMouse
    assert_eq!(dev_type, 0x12); // DI8DEVTYPE_MOUSE
    assert_eq!(name, "Mouse");
}

#[test]
fn enum_devices_all_enumerates_three() {
    let mut m = setup();
    let (ret, _n) = enum_devices(&mut m, 0, CB_ADDR);
    assert_eq!(ret, 0);
    assert_eq!(count(&m), 3); // teclado + mouse + gamepad
    // O último enumerado é o gamepad.
    let (_dw_size, _guid, dev_type, name) = read_instance(&m, last(&m));
    assert_eq!(dev_type, 0x15);
    assert_eq!(name, "Gamepad");
}

#[test]
fn enum_devices_stop_halts_enumeration() {
    let mut m = setup();
    let (ret, _n) = enum_devices(&mut m, 0, CB_STOP_ADDR);
    assert_eq!(ret, 0);
    // ALL pediria 3 dispositivos, mas o callback devolve DIENUM_STOP no
    // primeiro: só 1 chamada.
    assert_eq!(count(&m), 1);
}
