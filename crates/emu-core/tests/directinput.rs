//! Teste de integração: `IDirectInput8::EnumDevices` chama o callback do
//! guest com um `DIDEVICEINSTANCEA` por dispositivo, respeitando o filtro
//! `dwDevType` (`DI8DEVCLASS_*`), e para em `DIENUM_STOP`.
//!
//! O callback do guest é um trechinho de x86 escrito na memória do guest
//! (o interpretador o executa via `call_guest`, como faz com o wndproc).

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
const LAST_ADDR: u32 = SCRATCH + 0x100; // último lpddi visto pelo callback
const COUNT_ADDR: u32 = SCRATCH + 0x104; // nº de chamadas ao callback
const GUID_ADDR: u32 = SCRATCH + 0x200; // GUID de 16 bytes p/ CreateDevice
const DEV_OUT_ADDR: u32 = SCRATCH + 0x210; // `this` devolvido
const STATE_ADDR: u32 = SCRATCH + 0x300; // buffer do GetDeviceState (256B)

const GUID_SYS_KEYBOARD: [u8; 16] = [
    0x61, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_SYS_MOUSE: [u8; 16] = [
    0x60, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_EMU_GAMEPAD: [u8; 16] = [
    0x62, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];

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
    // Layout REAL do `DIDEVICEINSTANCEA`: dwDevType em +20,
    // tszInstanceName[260] em +24 (antes o teste codificava o layout
    // invertido que o `did_instance` escrevia — bug corrigido na rodada).
    let dev_type = m.mem.read_u32(addr + 20).unwrap();
    let mut name = Vec::new();
    for i in 0..260 {
        let b = m.mem.read_u8(addr + 24 + i).unwrap();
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
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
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
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let (ret, _n) = enum_devices(&mut m, 3, CB_ADDR);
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
    ); // GUID_SysKeyboard
    assert_eq!(dev_type, 0x13); // DI8DEVTYPE_KEYBOARD
    assert_eq!(name, "Keyboard");
}

#[test]
fn enum_devices_pointer_enumerates_mouse() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let (ret, _n) = enum_devices(&mut m, 2, CB_ADDR);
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
    ); // GUID_SysMouse
    assert_eq!(dev_type, 0x12); // DI8DEVTYPE_MOUSE
    assert_eq!(name, "Mouse");
}

#[test]
fn enum_devices_all_enumerates_three() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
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
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let (ret, _n) = enum_devices(&mut m, 0, CB_STOP_ADDR);
    assert_eq!(ret, 0);
    // ALL pediria 3 dispositivos, mas o callback devolve DIENUM_STOP no
    // primeiro: só 1 chamada.
    assert_eq!(count(&m), 1);
}

/// Cria um dispositivo pelo GUID e devolve o `this`.
fn create_device(m: &mut emu_core::Machine, guid: &[u8; 16]) -> u32 {
    m.memory_write_buf(GUID_ADDR, guid).unwrap();
    let args: [u32; 8] = [GUID_ADDR, DEV_OUT_ADDR, 0, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(m, "IDirectInput8", 3, 0, &args).unwrap();
    assert_eq!(ret, 0); // DI_OK
    m.mem.read_u32(DEV_OUT_ADDR).unwrap()
}

/// Lê o estado de um dispositivo (`GetDeviceState`) e devolve os bytes.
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

/// `DIJOYSTATE2` idle: tudo zero, EXCETO os 4 POVs (bytes 32..48), que
/// ficam `0xFFFFFFFF` (centrado = sem direção) mesmo sem input. Antes da
/// entrega real o `GetDeviceState` devolvia 272 bytes zerados; agora o
/// estado é real, e o POV centrado é o valor correto do idle.
fn assert_joy_idle(buf: &[u8]) {
    assert_eq!(buf.len(), 272);
    assert!(buf[..32].iter().all(|&b| b == 0));
    assert!(buf[48..].iter().all(|&b| b == 0));
    for i in 0..4 {
        assert_eq!(
            u32::from_le_bytes(buf[32 + i * 4..36 + i * 4].try_into().unwrap()),
            0xFFFF_FFFF
        );
    }
}

/// `GetDeviceState`: sem `EMU_AUTOENTER` tudo devolve zeros (o gamepad
/// idle, com os POVs centrados); com a variável, a leitura de 256 bytes
/// (o estado do teclado) pulsa TODAS as teclas (0x80 nos 256 bytes) em 8
/// de cada 256 leituras, e só ela.
///
/// O pulso é chaveado pelo TAMANHO, não pelo tipo do dispositivo: no
/// Madagascar os slots do manager estão cruzados — o jogo lê o estado de
/// 256 bytes no device criado com `GUID_SysMouse` e o de 20 bytes no criado
/// com `GUID_SysKeyboard` (provado ao vivo; ver o comentário do índice 9 em
/// `d3d8.rs`). Por isso o teste usa a fiação do jogo: mouse+256 pulsa,
/// teclado+20 fica zero, gamepad+272 fica idle — e teclado+256 também pulsa
/// (o caso semântico: um teclado de verdade lido com 256 bytes).
///
/// Tudo numa só função: a variável de ambiente é global do processo e os
/// testes rodam em paralelo — mexer nela em mais de uma função criaria
/// corrida entre elas.
#[test]
fn get_device_state_keyboard_autoenter() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let kbd = create_device(&mut m, &GUID_SYS_KEYBOARD);
    let mouse = create_device(&mut m, &GUID_SYS_MOUSE);
    let pad = create_device(&mut m, &GUID_EMU_GAMEPAD);
    // Sem EMU_AUTOENTER: tudo devolve zeros (o gamepad idle, POVs centrados).
    assert!(get_device_state(&mut m, mouse, 256).iter().all(|&b| b == 0));
    assert!(get_device_state(&mut m, kbd, 20).iter().all(|&b| b == 0));
    assert_joy_idle(&get_device_state(&mut m, pad, 272));

    // Com EMU_AUTOENTER: 300 leituras de 256 bytes cobrem um ciclo inteiro
    // de 256 — exatamente 8 pressionadas por ciclo, mais no máximo 8 do
    // resto (300 = 256 + 44). Quando pressionado, TODOS os 256 bytes são
    // 0x80 (o pulso total — ver o comentário do índice 9 em `d3d8.rs`).
    std::env::set_var("EMU_AUTOENTER", "1");
    let mut pressed = 0;
    for _ in 0..300 {
        let state = get_device_state(&mut m, mouse, 256);
        if state[0x1C] == 0x80 {
            pressed += 1;
            assert!(state.iter().all(|&b| b == 0x80));
        } else {
            assert!(state.iter().all(|&b| b == 0));
        }
    }
    assert!((8..=16).contains(&pressed), "pressed={pressed}");
    // A leitura de 20 bytes (mouse) e a de 272 bytes (gamepad) continuam
    // zeradas/idle mesmo com AUTOENTER — o pulso não vaza para elas.
    for _ in 0..10 {
        assert!(get_device_state(&mut m, kbd, 20).iter().all(|&b| b == 0));
        assert_joy_idle(&get_device_state(&mut m, pad, 272));
    }
    // O caso semântico também pulsa: teclado de verdade lido com 256 bytes.
    let mut pressed_kbd = 0;
    for _ in 0..300 {
        if get_device_state(&mut m, kbd, 256)[0x1C] == 0x80 {
            pressed_kbd += 1;
        }
    }
    assert!((8..=16).contains(&pressed_kbd), "pressed_kbd={pressed_kbd}");
    std::env::remove_var("EMU_AUTOENTER");
    // Sem a variável, a leitura de 256 bytes volta a zeros.
    for _ in 0..10 {
        assert!(get_device_state(&mut m, mouse, 256)
            .iter()
            .all(|&b| b == 0));
    }
}

/// Contagem de argumentos dos métodos COM DirectInput.
///
/// O `call_com` avança o ESP por `4 + 4*(1+n)` (stdcall, `this` na pilha),
/// onde `n` é o 2º elemento do tuple do dispatch. Um `n` errado desloca a
/// pilha do guest e o CRT debug do jogo dispara "The value of ESP was not
/// properly saved" (`chkesp.c`, visto no Antz no `EnumObjects`: era 4, o
/// real são 3 args — `callback, pvRef, dwFlags`). Os valores aqui são as
/// assinaturas do `dinput.h`.
#[test]
fn com_arg_counts_match_dinput_signatures() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let zero_args = [0u32; 8];
    let cases: &[(usize, &str, u32)] = &[
        // (índice, interface, args reais)
        (3, "IDirectInputDevice8", 1),  // GetCapabilities(pCaps)
        (4, "IDirectInputDevice8", 3),  // EnumObjects(callback, pvRef, flags)
        (5, "IDirectInputDevice8", 2),  // GetProperty(rguid, pdiph) — era 3:
        // o `dinput.h` tem só 2 params (o valor vai DENTRO do struct
        // `pdiph`); limpar 3 deslocava a pilha do guest. Simétrico ao
        // SetProperty (2).
        (6, "IDirectInputDevice8", 2),  // SetProperty(rguid, pdiph)
        (9, "IDirectInputDevice8", 2),  // GetDeviceState(cbData, pvData)
        (10, "IDirectInputDevice8", 4), // GetDeviceData(cb, rgdod, pInOut, fl)
        (11, "IDirectInputDevice8", 1), // SetDataFormat(lpdf)
        (13, "IDirectInputDevice8", 2), // SetCooperativeLevel(hwnd, flags)
        (14, "IDirectInputDevice8", 3), // GetObjectInfo(pdidoi, dwObj, dwHow)
        (15, "IDirectInputDevice8", 1), // GetDeviceInfo(pdidi)
        (16, "IDirectInputDevice8", 2), // RunControlPanel(hwndOwner, flags)
        (17, "IDirectInputDevice8", 3), // Initialize(hinst, dwVersion, rguid)
        (18, "IDirectInputDevice8", 4), // CreateEffect(rguid, pEff, ppEff, pUnk)
        (19, "IDirectInputDevice8", 3), // EnumEffects(callback, pvRef, type)
        (20, "IDirectInputDevice8", 2), // GetEffectInfo(pdei, rguid)
        (21, "IDirectInputDevice8", 1), // GetForceFeedbackState(pdwOut)
        (22, "IDirectInputDevice8", 1), // SendForceFeedbackCommand(flags)
        (23, "IDirectInputDevice8", 3), // EnumCreatedEffectObjects(cb, pv, fl)
        (24, "IDirectInputDevice8", 1), // Escape(pesc)
        (25, "IDirectInputDevice8", 0), // Poll()
        (26, "IDirectInputDevice8", 4), // SendDeviceData(cb, rgdod, pInOut, fl)
        (3, "IDirectInput8", 3),        // CreateDevice(rguid, ppDev, pUnk)
        (4, "IDirectInput8", 4),        // EnumDevices(type, cb, pvRef, flags)
        (5, "IDirectInput8", 1),        // GetDeviceStatus(rguid)
        (6, "IDirectInput8", 2),        // RunControlPanel(hwndOwner, flags)
        (7, "IDirectInput8", 2),        // Initialize(hinst, dwVersion)
        (8, "IDirectInput8", 3),        // FindDevice(rguid, name, pguid)
        (9, "IDirectInput8", 5),        // EnumDevicesBySemantics(5 args)
        (10, "IDirectInput8", 4),       // ConfigureDevices(cb, fmt, fl, pv)
    ];
    let dev = create_device(&mut m, &GUID_SYS_KEYBOARD);
    for &(index, kind, expected) in cases {
        let this = if kind == "IDirectInput8" { 0 } else { dev };
        let (_ret, n) =
            emu_core::d3d8::dispatch(&mut m, kind, index, this, &zero_args).unwrap();
        assert_eq!(
            n, expected as u32,
            "{kind}:{index} limpa {n} args, o real são {expected}"
        );
    }
}

/// `RunControlPanel` é honesto, não um `DI_OK` falso: o método promete
/// abrir o painel de controle do Windows e headless não há painel para
/// abrir. O erro é `DIERR_UNSUPPORTED` (= `E_NOTIMPL`, 0x80004001) — o
/// mesmo que `CreateEffect` devolve sem force feedback, e o que o Wine
/// passou a devolver no `Escape` depois que um jogo real (RaceRoom) foi
/// enganado pelo `DI_OK` de stub. Nos dois níveis, `dwFlags != 0` é
/// `DIERR_INVALIDPARAM` (DX8: "Currently not used and must be set to 0").
/// A limpeza da pilha continua 2 args nos dois.
#[test]
fn run_control_panel_is_honest() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    const DIERR_UNSUPPORTED: u32 = 0x8000_4001;
    const DIERR_INVALIDPARAM: u32 = 0x8007_0057;
    let mut m = setup();
    let dev = create_device(&mut m, &GUID_SYS_KEYBOARD);
    // Dispositivo: flags 0 → DIERR_UNSUPPORTED com hwnd qualquer;
    // flags != 0 → DIERR_INVALIDPARAM (DX8: dwFlags "must be set to 0").
    for args in [[0u32, 0], [0x0001_0000, 0]] {
        let full = [args[0], args[1], 0, 0, 0, 0, 0, 0];
        let (ret, n) =
            emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 16, dev, &full).unwrap();
        assert_eq!(ret, DIERR_UNSUPPORTED, "device RunControlPanel({args:?})");
        assert_eq!(n, 2);
    }
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirectInputDevice8",
        16,
        dev,
        &[0, 0x1234, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!(ret, DIERR_INVALIDPARAM, "device RunControlPanel([0, 0x1234])");
    assert_eq!(n, 2);
    // Objeto: flags 0 → DIERR_UNSUPPORTED; flags != 0 → DIERR_INVALIDPARAM.
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirectInput8",
        6,
        0,
        &[0x0001_0000, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!(ret, DIERR_UNSUPPORTED);
    assert_eq!(n, 2);
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirectInput8", 6, 0, &[0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(ret, DIERR_INVALIDPARAM);
    assert_eq!(n, 2);
}

/// `QueryInterface` no device aceita os IIDs versionados (Batman round 7):
/// o callback do `Detect` (`input_vf.dll`, 0x6754f020) pede
/// `IID_IDirectInputDevice2` e, antes do fix, recebia `E_NOINTERFACE` —
/// nenhum device DI5 era criado e o teclado nunca era lido. Os 4 IIDs
/// (v1/v2/v7/v8) devolvem `this` com S_OK; um IID desconhecido continua
/// `E_NOINTERFACE` e zera o `out`.
#[test]
fn device_query_interface_aceita_iids_versionados() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let dev = create_device(&mut m, &GUID_SYS_KEYBOARD);
    // IIDs versionados do device, bytes little-endian como o guest os vê.
    const IIDS: [[u8; 16]; 4] = [
        // IID_IDirectInputDevice {5944E680-C92E-11CF-BFC7-444553540000}
        [
            0x80, 0xE6, 0x44, 0x59, 0x2E, 0xC9, 0xCF, 0x11, 0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54,
            0x00, 0x00,
        ],
        // IID_IDirectInputDevice2 {5944E682-C92E-11CF-BFC7-444553540000}
        [
            0x82, 0xE6, 0x44, 0x59, 0x2E, 0xC9, 0xCF, 0x11, 0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54,
            0x00, 0x00,
        ],
        // IID_IDirectInputDevice7 {5944E683-C92E-11CF-BFC7-444553540000}
        [
            0x83, 0xE6, 0x44, 0x59, 0x2E, 0xC9, 0xCF, 0x11, 0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54,
            0x00, 0x00,
        ],
        // IID_IDirectInputDevice8 {5944E684-C92E-11CF-BFC7-444553540000}
        [
            0x84, 0xE6, 0x44, 0x59, 0x2E, 0xC9, 0xCF, 0x11, 0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54,
            0x00, 0x00,
        ],
    ];
    for iid in IIDS {
        m.memory_write_buf(GUID_ADDR, &iid).unwrap();
        m.memory_write_u32(DEV_OUT_ADDR, 0xDEAD_BEEF).unwrap();
        let args: [u32; 8] = [GUID_ADDR, DEV_OUT_ADDR, 0, 0, 0, 0, 0, 0];
        let (ret, _n) =
            emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 0, dev, &args).unwrap();
        assert_eq!(ret, 0, "QI iid={iid:02x?} devia ser S_OK");
        assert_eq!(
            m.mem.read_u32(DEV_OUT_ADDR).unwrap(),
            dev,
            "QI devolve `this`"
        );
    }
    // IID desconhecido: E_NOINTERFACE e out zerado.
    let unknown = [0xFFu8; 16];
    m.memory_write_buf(GUID_ADDR, &unknown).unwrap();
    m.memory_write_u32(DEV_OUT_ADDR, 0xDEAD_BEEF).unwrap();
    let args: [u32; 8] = [GUID_ADDR, DEV_OUT_ADDR, 0, 0, 0, 0, 0, 0];
    let (ret, _n) =
        emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 0, dev, &args).unwrap();
    assert_eq!(ret, 0x8000_4002, "QI desconhecido devia ser E_NOINTERFACE");
    assert_eq!(m.mem.read_u32(DEV_OUT_ADDR).unwrap(), 0);
}

/// `EnumDevices` com `this` explícito (o objeto DirectInput do cliente).
fn enum_devices_this(
    m: &mut emu_core::Machine,
    dev_class: u32,
    callback: u32,
    this: u32,
) -> (u32, u32) {
    let args: [u32; 8] = [dev_class, callback, 0x1234, 0x1, 0, 0, 0, 0];
    emu_core::d3d8::dispatch(m, "IDirectInput8", 4, this, &args).unwrap()
}

/// `CreateDevice` com `this` explícito (o objeto DirectInput do cliente).
fn create_device_this(m: &mut emu_core::Machine, guid: &[u8; 16], this: u32) -> u32 {
    m.memory_write_buf(GUID_ADDR, guid).unwrap();
    let args: [u32; 8] = [GUID_ADDR, DEV_OUT_ADDR, 0, 0, 0, 0, 0, 0];
    let (ret, _n) = emu_core::d3d8::dispatch(m, "IDirectInput8", 3, this, &args).unwrap();
    assert_eq!(ret, 0); // DI_OK
    m.mem.read_u32(DEV_OUT_ADDR).unwrap()
}

/// dwDevType versionado (Batman, DI5): um cliente DI5 (versão 0x0500)
/// vê o esquema pré-DX8 no `EnumDevices` — teclado 0x0203, mouse 0x0202,
/// gamepad como JOYSTICK 0x0204 — e não o esquema DI8 (0x13/0x12/0x15),
/// que o switch do ctor do CInputDI5Device rejeita (o ctor lê o
/// dwDevType de `GetDeviceInfo` e só aceita 2/3/4 no byte baixo; ver
/// batman-input7-findings.md).
#[test]
fn enum_devices_di5_usa_esquema_pre_dx8() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let di5 = m
        .create_com_object("IDirectInput", emu_core::IDIRECTINPUT, vec![0x0500, 0, 0, 0])
        .unwrap();
    let (ret, _n) = enum_devices_this(&mut m, 3, CB_ADDR, di5);
    assert_eq!(ret, 0);
    let (_s, _g, dev_type, _n) = read_instance(&m, last(&m));
    assert_eq!(dev_type, 0x0203); // DIDEVTYPE_KEYBOARD, subtipo PCENH
    let (ret, _n) = enum_devices_this(&mut m, 2, CB_ADDR, di5);
    assert_eq!(ret, 0);
    let (_s, _g, dev_type, _n) = read_instance(&m, last(&m));
    assert_eq!(dev_type, 0x0202); // DIDEVTYPE_MOUSE, subtipo TRADITIONAL
    let (ret, _n) = enum_devices_this(&mut m, 4, CB_ADDR, di5);
    assert_eq!(ret, 0);
    let (_s, _g, dev_type, _n) = read_instance(&m, last(&m));
    assert_eq!(dev_type, 0x0204); // DIDEVTYPE_JOYSTICK, subtipo STANDARD
}

/// O mesmo, via `GetDeviceInfo`: o device criado por um objeto DI5
/// carrega a versão do criador em `data[8]` e devolve o dwDevType antigo.
#[test]
fn get_device_info_di5_usa_esquema_pre_dx8() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let di5 = m
        .create_com_object("IDirectInput", emu_core::IDIRECTINPUT, vec![0x0500, 0, 0, 0])
        .unwrap();
    let kbd = create_device_this(&mut m, &GUID_SYS_KEYBOARD, di5);
    m.memory_write_u32(STATE_ADDR, 580).unwrap();
    let args: [u32; 8] = [STATE_ADDR, 0, 0, 0, 0, 0, 0, 0];
    let (ret, _n) =
        emu_core::d3d8::dispatch(&mut m, "IDirectInputDevice8", 15, kbd, &args).unwrap();
    assert_eq!(ret, 0);
    let (_s, _g, dev_type, _n) = read_instance(&m, STATE_ADDR);
    assert_eq!(dev_type, 0x0203);
}

/// Controle DI8: um objeto com versão 0x0800 vê o esquema DI8.
#[test]
fn enum_devices_di8_usa_esquema_di8() {
    let _test_lock = DI_TEST_LOCK.lock().unwrap();
    let mut m = setup();
    let di8 = m
        .create_com_object(
            "IDirectInput8",
            emu_core::IDIRECTINPUT8,
            vec![0x0800, 0, 0, 0, 0, 0],
        )
        .unwrap();
    let (ret, _n) = enum_devices_this(&mut m, 3, CB_ADDR, di8);
    assert_eq!(ret, 0);
    let (_s, _g, dev_type, _n) = read_instance(&m, last(&m));
    assert_eq!(dev_type, 0x13); // DI8DEVTYPE_KEYBOARD

}
