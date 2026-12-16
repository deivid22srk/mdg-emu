//! Teste de integração: DirectInput lote 2 — force feedback (sem FF),
//! `Escape`, `SendDeviceData`, efeitos em arquivo, `BuildActionMap` /
//! `SetActionMap` (estilo Wine), `Initialize` (device e `IDirectInput8`) e
//! `ConfigureDevices`.
//!
//! O estado do `emu-input` é global do processo — por isso TODAS as
//! asserções estão numa só função, sequencial, com `reset_all()` no início
//! e no fim (mesmo padrão do `dinput_buffered.rs`).

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;
use emu_input::{reset_all, set_key};

const SCRATCH: u32 = 0x1000_0000;
const STACK_TOP: u32 = 0x0020_0000;
const GUID_ADDR: u32 = SCRATCH + 0x200;
const DEV_OUT_ADDR: u32 = SCRATCH + 0x210;
const STATE_ADDR: u32 = SCRATCH + 0x300;
const FMT_ADDR: u32 = SCRATCH + 0x700;
const OBJ_ADDR: u32 = SCRATCH + 0x800;
const DATA_ADDR: u32 = SCRATCH + 0x900;
const COUNT_ADDR: u32 = SCRATCH + 0xA00;
const ACT_FMT_ADDR: u32 = SCRATCH + 0xB00;
const ACT_ADDR: u32 = SCRATCH + 0xC00;
const NAME_ADDR: u32 = SCRATCH + 0xD00;
const ESC_ADDR: u32 = SCRATCH + 0xE00;

const GUID_SYS_KEYBOARD: [u8; 16] = [
    0x61, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_SYS_MOUSE: [u8; 16] = [
    0x60, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];

const DIERR_INVALIDPARAM: u32 = 0x8007_0057;
const DIERR_UNSUPPORTED: u32 = 0x8000_4001;
const DIERR_OBJECTNOTFOUND: u32 = 0x8007_0001;
const DI_NOEFFECT: u32 = 1;
const DIGDD_PEEK: u32 = 0x0000_0001;
const DIA_APPNOMAP: u32 = 0x0000_0004;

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

fn dispatch(
    m: &mut emu_core::Machine,
    kind: &str,
    index: usize,
    this: u32,
    args: [u32; 8],
) -> (u32, u32) {
    emu_core::d3d8::dispatch(m, kind, index, this, &args).unwrap()
}

/// Escreve um `DIACTIONFORMAT` em `ACT_FMT_ADDR` com as ações dadas
/// (`(dwObjID, dwFlags, guidInstance)`) e devolve o endereço do formato.
fn write_action_format(
    m: &mut emu_core::Machine,
    buffer_size: u32,
    axis_min: i32,
    axis_max: i32,
    actions: &[(u32, u32, [u8; 16])],
) -> u32 {
    m.memory_write_u32(ACT_FMT_ADDR, 332).unwrap(); // dwSize (A)
    m.memory_write_u32(ACT_FMT_ADDR + 4, 40).unwrap(); // dwActionSize
    m.memory_write_u32(ACT_FMT_ADDR + 8, 0).unwrap(); // dwDataSize
    m.memory_write_u32(ACT_FMT_ADDR + 12, actions.len() as u32)
        .unwrap();
    m.memory_write_u32(ACT_FMT_ADDR + 16, ACT_ADDR).unwrap(); // rgoAction
    m.memory_write_u32(ACT_FMT_ADDR + 40, buffer_size).unwrap();
    m.memory_write_u32(ACT_FMT_ADDR + 44, axis_min as u32)
        .unwrap();
    m.memory_write_u32(ACT_FMT_ADDR + 48, axis_max as u32)
        .unwrap();
    for (i, (obj_id, flags, guid)) in actions.iter().enumerate() {
        let base = ACT_ADDR + (i as u32) * 40;
        m.memory_write_u32(base, 0).unwrap(); // uAppData
        m.memory_write_u32(base + 4, 0x100 + i as u32).unwrap(); // dwSemantic
        m.memory_write_u32(base + 8, *flags).unwrap();
        m.memory_write_u32(base + 12, 0).unwrap(); // lptszActionName
        m.memory_write_buf(base + 16, guid).unwrap();
        m.memory_write_u32(base + 32, *obj_id).unwrap();
        m.memory_write_u32(base + 36, 0).unwrap(); // dwHow
    }
    ACT_FMT_ADDR
}

fn set_data_format(m: &mut emu_core::Machine, this: u32, fmt: u32) -> (u32, u32) {
    dispatch(
        m,
        "IDirectInputDevice8",
        11,
        this,
        [fmt, 0, 0, 0, 0, 0, 0, 0],
    )
}

fn write_data_format(m: &mut emu_core::Machine, data_size: u32, objects: &[(u32, u32)]) -> u32 {
    m.memory_write_u32(FMT_ADDR, 24).unwrap();
    m.memory_write_u32(FMT_ADDR + 4, 16).unwrap();
    m.memory_write_u32(FMT_ADDR + 8, 0).unwrap();
    m.memory_write_u32(FMT_ADDR + 12, data_size).unwrap();
    m.memory_write_u32(FMT_ADDR + 16, objects.len() as u32)
        .unwrap();
    m.memory_write_u32(FMT_ADDR + 20, OBJ_ADDR).unwrap();
    for (i, (ofs, ty)) in objects.iter().enumerate() {
        let base = OBJ_ADDR + (i as u32) * 16;
        m.memory_write_u32(base, 0).unwrap();
        m.memory_write_u32(base + 4, *ofs).unwrap();
        m.memory_write_u32(base + 8, *ty).unwrap();
        m.memory_write_u32(base + 12, 0).unwrap();
    }
    FMT_ADDR
}

fn set_buffersize(m: &mut emu_core::Machine, this: u32, size: u32) -> (u32, u32) {
    let mut guid = [0u8; 16];
    guid[0] = 1; // DIPROP_BUFFERSIZE
    m.memory_write_buf(GUID_ADDR, &guid).unwrap();
    m.memory_write_u32(STATE_ADDR, 20).unwrap();
    m.memory_write_u32(STATE_ADDR + 4, 16).unwrap();
    m.memory_write_u32(STATE_ADDR + 8, 0).unwrap();
    m.memory_write_u32(STATE_ADDR + 12, 0).unwrap();
    m.memory_write_u32(STATE_ADDR + 16, size).unwrap();
    dispatch(
        m,
        "IDirectInputDevice8",
        6,
        this,
        [GUID_ADDR, STATE_ADDR, 0, 0, 0, 0, 0, 0],
    )
}

fn get_device_data(
    m: &mut emu_core::Machine,
    this: u32,
    rgdod: u32,
    want: u32,
    flags: u32,
) -> (u32, u32) {
    m.memory_write_u32(COUNT_ADDR, want).unwrap();
    dispatch(
        m,
        "IDirectInputDevice8",
        10,
        this,
        [16, rgdod, COUNT_ADDR, flags, 0, 0, 0, 0],
    )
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

/// Lê `DIPROP_RANGE` (DIPH_DEVICE) via `GetProperty` (slot 5).
fn get_range(m: &mut emu_core::Machine, this: u32) -> (u32, i32, i32) {
    let mut guid = [0u8; 16];
    guid[0] = 4; // DIPROP_RANGE
    m.memory_write_buf(GUID_ADDR, &guid).unwrap();
    m.memory_write_u32(STATE_ADDR, 24).unwrap();
    m.memory_write_u32(STATE_ADDR + 4, 16).unwrap();
    m.memory_write_u32(STATE_ADDR + 8, 0).unwrap();
    m.memory_write_u32(STATE_ADDR + 12, 0).unwrap();
    let (ret, _) = dispatch(
        m,
        "IDirectInputDevice8",
        5,
        this,
        [GUID_ADDR, STATE_ADDR, 0, 0, 0, 0, 0, 0],
    );
    (
        ret,
        m.mem.read_u32(STATE_ADDR + 16).unwrap() as i32,
        m.mem.read_u32(STATE_ADDR + 20).unwrap() as i32,
    )
}

#[test]
fn dinput_ff_escape_senddata_actionmap_initialize() {
    reset_all();
    let mut m = setup();
    let dev = create_device(&mut m, &GUID_SYS_KEYBOARD);

    // --- Force feedback (dispositivo sem FF) ---
    // GetForceFeedbackState: DIGFFS_EMPTY|DIGFFS_STOPPED (0x3).
    let (ret, n) = dispatch(
        &mut m,
        "IDirectInputDevice8",
        21,
        dev,
        [STATE_ADDR, 0, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!((ret, n), (0, 1));
    assert_eq!(m.mem.read_u32(STATE_ADDR).unwrap(), 3);
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            21,
            dev,
            [0, 0, 0, 0, 0, 0, 0, 0]
        )
        .0,
        DIERR_INVALIDPARAM
    );
    // SendForceFeedbackCommand: RESET/STOPALL/0x3F ok; bit fora da máscara
    // DISFFC_* (0x3F) é INVALIDPARAM.
    for flags in [0u32, 1, 2, 0x3F] {
        assert_eq!(
            dispatch(
                &mut m,
                "IDirectInputDevice8",
                22,
                dev,
                [flags, 0, 0, 0, 0, 0, 0, 0]
            )
            .0,
            0
        );
    }
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            22,
            dev,
            [0x40, 0, 0, 0, 0, 0, 0, 0]
        )
        .0,
        DIERR_INVALIDPARAM
    );
    // CreateEffect: DIERR_UNSUPPORTED (0x80004001 — não E_FAIL).
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            18,
            dev,
            [0, 0, 0, 0, 0, 0, 0, 0]
        ),
        (DIERR_UNSUPPORTED, 4)
    );
    // EnumEffects / EnumCreatedEffectObjects: DI_OK, callback nunca chamado.
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            19,
            dev,
            [0, 0, 0, 0, 0, 0, 0, 0]
        ),
        (0, 3)
    );
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            23,
            dev,
            [0, 0, 0, 0, 0, 0, 0, 0]
        ),
        (0, 3)
    );
    // GetEffectInfo: DIERR_OBJECTNOTFOUND.
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            20,
            dev,
            [STATE_ADDR, GUID_ADDR, 0, 0, 0, 0, 0, 0]
        ),
        (DIERR_OBJECTNOTFOUND, 2)
    );

    // --- Escape: valida o DIEFFESCAPE (24 bytes) ---
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            24,
            dev,
            [0, 0, 0, 0, 0, 0, 0, 0]
        )
        .0,
        DIERR_INVALIDPARAM
    );
    m.memory_write_u32(ESC_ADDR, 0).unwrap();
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            24,
            dev,
            [ESC_ADDR, 0, 0, 0, 0, 0, 0, 0]
        )
        .0,
        DIERR_INVALIDPARAM
    );
    m.memory_write_u32(ESC_ADDR, 24).unwrap();
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            24,
            dev,
            [ESC_ADDR, 0, 0, 0, 0, 0, 0, 0]
        ),
        (0, 1)
    );

    // --- SendDeviceData: valida cbObjectData e rgdod/count ---
    m.memory_write_u32(COUNT_ADDR, 1).unwrap();
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            26,
            dev,
            [16, DATA_ADDR, COUNT_ADDR, 0, 0, 0, 0, 0]
        ),
        (0, 4)
    );
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            26,
            dev,
            [20, DATA_ADDR, COUNT_ADDR, 0, 0, 0, 0, 0]
        ),
        (0, 4)
    );
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            26,
            dev,
            [8, DATA_ADDR, COUNT_ADDR, 0, 0, 0, 0, 0]
        )
        .0,
        DIERR_INVALIDPARAM
    );
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            26,
            dev,
            [16, 0, COUNT_ADDR, 0, 0, 0, 0, 0]
        )
        .0,
        DIERR_INVALIDPARAM
    );
    m.memory_write_u32(COUNT_ADDR, 0).unwrap();
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            26,
            dev,
            [16, 0, COUNT_ADDR, 0, 0, 0, 0, 0]
        ),
        (0, 4)
    );

    // --- EnumEffectsInFile / WriteEffectToFile ---
    m.memory_write_buf(NAME_ADDR, b"effects.ffe\0").unwrap();
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            27,
            dev,
            [0, 0, 0, 0, 0, 0, 0, 0]
        )
        .0,
        DIERR_INVALIDPARAM
    );
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            27,
            dev,
            [NAME_ADDR, 0, 0, 0, 0, 0, 0, 0]
        ),
        (0, 4)
    );
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            28,
            dev,
            [0, 0, 0, 0, 0, 0, 0, 0]
        )
        .0,
        DIERR_INVALIDPARAM
    );
    let root = std::env::temp_dir().join("mdg-emu-di-test");
    m.files.set_root(root.clone());
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            28,
            dev,
            [NAME_ADDR, 0, 0, 0, 0, 0, 0, 0]
        ),
        (0, 4)
    );
    assert!(
        root.join("effects.ffe").exists(),
        "WriteEffectToFile não criou o arquivo"
    );
    let _ = std::fs::remove_dir_all(&root);

    // --- Initialize (device): versão 0x0800 ok, outra é INVALIDPARAM ---
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            17,
            dev,
            [0x1234, 0x0800, 0, 0, 0, 0, 0, 0]
        ),
        (0, 3)
    );
    assert_eq!(m.com_data(dev, 7), 0x1234);
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            17,
            dev,
            [0x1234, 0x0700, 0, 0, 0, 0, 0, 0]
        )
        .0,
        DIERR_INVALIDPARAM
    );

    // --- IDirectInput8: Initialize + ConfigureDevices ---
    let di8 = m
        .create_com_object("IDirectInput8", emu_core::IDIRECTINPUT8, vec![0; 6])
        .unwrap();
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInput8",
            7,
            di8,
            [0x5678, 0x0800, 0, 0, 0, 0, 0, 0]
        ),
        (0, 2)
    );
    assert_eq!(m.com_data(di8, 4), 0x5678);
    assert_eq!(m.com_data(di8, 5), 0x0800);
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInput8",
            7,
            di8,
            [0x5678, 0x0500, 0, 0, 0, 0, 0, 0]
        )
        .0,
        DIERR_INVALIDPARAM
    );
    // ConfigureDevices: DICONFIGUREDEVICES (20 bytes).
    m.memory_write_u32(STATE_ADDR, 20).unwrap();
    m.memory_write_u32(STATE_ADDR + 4, 0).unwrap();
    m.memory_write_u32(STATE_ADDR + 8, 0).unwrap();
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInput8",
            10,
            di8,
            [STATE_ADDR, 0, 0, 0, 0, 0, 0, 0]
        ),
        (0, 4)
    );
    m.memory_write_u32(STATE_ADDR, 0).unwrap();
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInput8",
            10,
            di8,
            [STATE_ADDR, 0, 0, 0, 0, 0, 0, 0]
        )
        .0,
        DIERR_INVALIDPARAM
    );
    m.memory_write_u32(STATE_ADDR, 20).unwrap();
    m.memory_write_u32(STATE_ADDR + 4, 1).unwrap();
    m.memory_write_u32(STATE_ADDR + 8, 0).unwrap();
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInput8",
            10,
            di8,
            [STATE_ADDR, 0, 0, 0, 0, 0, 0, 0]
        )
        .0,
        DIERR_INVALIDPARAM
    );
    // GetImageInfo: DI_OK (o Wine também é stub aqui).
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            31,
            dev,
            [STATE_ADDR, 0, 0, 0, 0, 0, 0, 0]
        ),
        (0, 1)
    );

    // --- BuildActionMap / SetActionMap ---
    // dwType das teclas: DIDFT_PSHBUTTON | (DIK << 8).
    let dik_x_type = 0x04 | ((DIK_X as u32) << 8);
    let dik_space_type = 0x04 | ((DIK_SPACE as u32) << 8);
    // Formato inválido / NULL.
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            29,
            dev,
            [0, 0, 0, 0, 0, 0, 0, 0]
        )
        .0,
        DIERR_INVALIDPARAM
    );
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            30,
            dev,
            [0, 0, 0, 0, 0, 0, 0, 0]
        )
        .0,
        DIERR_INVALIDPARAM
    );
    m.memory_write_u32(ACT_FMT_ADDR, 0).unwrap(); // dwSize = 0
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            29,
            dev,
            [ACT_FMT_ADDR, 0, 0, 0, 0, 0, 0, 0]
        )
        .0,
        DIERR_INVALIDPARAM
    );
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            30,
            dev,
            [ACT_FMT_ADDR, 0, 0, 0, 0, 0, 0, 0]
        )
        .0,
        DIERR_INVALIDPARAM
    );
    // Nenhuma ação casa: DI_NOEFFECT (e nada é aplicado — GetDeviceData
    // continua INVALIDPARAM, sem formato).
    let fmt = write_action_format(&mut m, 4, -1000, 1000, &[(0xFFFF, 0, GUID_SYS_KEYBOARD)]);
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            30,
            dev,
            [fmt, 0, 0, 0, 0, 0, 0, 0]
        ),
        (DI_NOEFFECT, 3)
    );
    assert_eq!(
        get_device_data(&mut m, dev, DATA_ADDR, 4, 0).0,
        DIERR_INVALIDPARAM
    );
    // Ação com DIA_APPNOMAP / de outro dispositivo: também DI_NOEFFECT.
    let fmt = write_action_format(
        &mut m,
        4,
        -1000,
        1000,
        &[(dik_x_type, DIA_APPNOMAP, GUID_SYS_KEYBOARD)],
    );
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            30,
            dev,
            [fmt, 0, 0, 0, 0, 0, 0, 0]
        ),
        (DI_NOEFFECT, 3)
    );
    let fmt = write_action_format(&mut m, 4, -1000, 1000, &[(dik_x_type, 0, GUID_SYS_MOUSE)]);
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            30,
            dev,
            [fmt, 0, 0, 0, 0, 0, 0, 0]
        ),
        (DI_NOEFFECT, 3)
    );

    // Formato válido: 2 ações (X e SPACE), buffer 4, range -1000..1000.
    let fmt = write_action_format(
        &mut m,
        4,
        -1000,
        1000,
        &[
            (dik_x_type, 0, GUID_SYS_KEYBOARD),
            (dik_space_type, 0, GUID_SYS_KEYBOARD),
        ],
    );
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            29,
            dev,
            [fmt, 0, 0, 0, 0, 0, 0, 0]
        ),
        (0, 3)
    );
    assert_eq!(m.com_data(dev, 5), fmt);
    assert_eq!(
        dispatch(
            &mut m,
            "IDirectInputDevice8",
            30,
            dev,
            [fmt, 0, 0, 0, 0, 0, 0, 0]
        ),
        (0, 3)
    );
    assert_eq!(m.com_data(dev, 6), fmt);
    // O range do action map foi aplicado.
    assert_eq!(get_range(&mut m, dev), (0, -1000, 1000));
    // GetDeviceData: baseline na primeira chamada, depois os eventos com
    // os offsets dos slots do formato de ações (X=0, SPACE=4).
    assert_eq!(get_device_data(&mut m, dev, DATA_ADDR, 4, 0), (0, 4));
    assert_eq!(count_out(&m), 0);
    set_key(DIK_X, true);
    assert_eq!(get_device_data(&mut m, dev, DATA_ADDR, 4, 0), (0, 4));
    assert_eq!(count_out(&m), 1);
    assert_eq!(read_event(&m, 0), (0, 0x80, 0, 1));
    set_key(DIK_SPACE, true);
    assert_eq!(get_device_data(&mut m, dev, DATA_ADDR, 4, 0), (0, 4));
    assert_eq!(count_out(&m), 1);
    assert_eq!(read_event(&m, 0), (4, 0x80, 0, 2));
    // PEEK não consome; a leitura normal consome.
    set_key(DIK_SPACE, false);
    assert_eq!(
        get_device_data(&mut m, dev, DATA_ADDR, 4, DIGDD_PEEK),
        (0, 4)
    );
    assert_eq!(count_out(&m), 1);
    assert_eq!(read_event(&m, 0), (4, 0, 0, 3));
    assert_eq!(
        get_device_data(&mut m, dev, DATA_ADDR, 4, DIGDD_PEEK),
        (0, 4)
    );
    assert_eq!(count_out(&m), 1);
    assert_eq!(get_device_data(&mut m, dev, DATA_ADDR, 4, 0), (0, 4));
    assert_eq!(count_out(&m), 1);
    assert_eq!(get_device_data(&mut m, dev, DATA_ADDR, 4, 0), (0, 4));
    assert_eq!(count_out(&m), 0);

    // Um SetDataFormat comum limpa o remap: o evento volta a usar o offset
    // vivo (DIK_X = 45), não o slot do formato de ações (0).
    set_key(DIK_X, false); // solta o X ainda pressionado do teste anterior
    let plain = write_data_format(
        &mut m,
        256,
        &[
            (DIK_X as u32, 0x04 | ((DIK_X as u32) << 8)),
            (DIK_SPACE as u32, 0x04 | ((DIK_SPACE as u32) << 8)),
        ],
    );
    assert_eq!(set_data_format(&mut m, dev, plain), (0, 1));
    assert_eq!(set_buffersize(&mut m, dev, 4), (0, 2));
    // O evento de soltar o X já vem com o offset vivo (45).
    assert_eq!(get_device_data(&mut m, dev, DATA_ADDR, 4, 0), (0, 4));
    assert_eq!(count_out(&m), 1);
    assert_eq!(read_event(&m, 0).0, 45);
    assert_eq!(read_event(&m, 0).1, 0);
    set_key(DIK_X, true);
    assert_eq!(get_device_data(&mut m, dev, DATA_ADDR, 4, 0), (0, 4));
    assert_eq!(count_out(&m), 1);
    assert_eq!(read_event(&m, 0).0, 45);
    assert_eq!(read_event(&m, 0).1, 0x80);

    reset_all();
}
