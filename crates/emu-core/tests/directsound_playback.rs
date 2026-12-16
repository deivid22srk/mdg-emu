//! Teste de integração: DirectSound lote 3 — `Play`/`Stop` como transição
//! de estado (`GetStatus`), `SetCurrentPosition`/`GetCurrentPosition`,
//! `Lock`/`Unlock`, `Restore`, `Initialize` (buffer e `IDirectSound8`),
//! `Compact`, `VerifyCertification` e `IKsPropertySet`.
//!
//! O áudio continua mudo por design — os testes verificam o estado que os
//! métodos guardam/devolvem, não som.

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

const SCRATCH: u32 = 0x1000_0000;
const DESC_ADDR: u32 = SCRATCH + 0x100; // DSBUFFERDESC (20 bytes)
const FMT_ADDR: u32 = SCRATCH + 0x200; // WAVEFORMATEX (18 bytes)
const OUT_ADDR: u32 = SCRATCH + 0x300; // ponteiro de saída / struct de saída
const OUT2_ADDR: u32 = SCRATCH + 0x400; // segundo ponteiro de saída
const GUID_ADDR: u32 = SCRATCH + 0x500; // GUID de 16 bytes p/ QueryInterface

const DSERR_INVALIDPARAM: u32 = 0x8878_000A;
const E_NOTIMPL: u32 = 0x8000_4001;

const IID_IKSPROPERTYSET: [u8; 16] = [
    0x30, 0xAC, 0xEF, 0x31, 0x5C, 0x51, 0xD0, 0x11, 0xA9, 0xAA, 0x00, 0xAA, 0x00, 0x61, 0xBE, 0x93,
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
    m
}

fn create_ds8(m: &mut emu_core::Machine) -> u32 {
    m.create_com_object(
        "IDirectSound8",
        emu_core::IDIRECTSOUND8,
        vec![1, 0, 0x12, 0, 0, 0, 0, 0],
    )
    .unwrap()
}

fn ds8(m: &mut emu_core::Machine, index: usize, this: u32, args: [u32; 8]) -> (u32, u32) {
    emu_core::d3d8::dispatch(m, "IDirectSound8", index, this, &args).unwrap()
}

fn dsbuf(m: &mut emu_core::Machine, index: usize, this: u32, args: [u32; 8]) -> (u32, u32) {
    emu_core::d3d8::dispatch(m, "IDirectSoundBuffer8", index, this, &args).unwrap()
}

/// Cria um buffer com DSBUFFERDESC (PCM 44100 Hz estéreo 16-bit, 44100
/// bytes, flags CTRL_FREQUENCY|CTRL_PAN|CTRL_VOLUME) e devolve o `this`.
fn create_buffer(m: &mut emu_core::Machine, ds8_this: u32) -> u32 {
    let mut fmt = [0u8; 18];
    fmt[0..2].copy_from_slice(&1u16.to_le_bytes());
    fmt[2..4].copy_from_slice(&2u16.to_le_bytes());
    fmt[4..8].copy_from_slice(&44100u32.to_le_bytes());
    fmt[8..12].copy_from_slice(&176400u32.to_le_bytes());
    fmt[12..14].copy_from_slice(&4u16.to_le_bytes());
    fmt[14..16].copy_from_slice(&16u16.to_le_bytes());
    m.memory_write_buf(FMT_ADDR, &fmt).unwrap();
    m.memory_write_u32(DESC_ADDR, 20).unwrap();
    m.memory_write_u32(DESC_ADDR + 4, 0xE0).unwrap();
    m.memory_write_u32(DESC_ADDR + 8, 44100).unwrap();
    m.memory_write_u32(DESC_ADDR + 12, 0).unwrap();
    m.memory_write_u32(DESC_ADDR + 16, FMT_ADDR).unwrap();
    m.memory_write_u32(OUT_ADDR, 0).unwrap();
    let (ret, _) = ds8(m, 3, ds8_this, [DESC_ADDR, OUT_ADDR, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0, "CreateSoundBuffer deve retornar S_OK");
    let buf = m.mem.read_u32(OUT_ADDR).unwrap();
    assert_ne!(buf, 0, "CreateSoundBuffer deve devolver um objeto");
    buf
}

fn read_u32(m: &emu_core::Machine, addr: u32) -> u32 {
    m.mem.read_u32(addr).unwrap()
}

fn get_status(m: &mut emu_core::Machine, buf: u32) -> u32 {
    let (ret, n) = dsbuf(m, 9, buf, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 1));
    read_u32(m, OUT_ADDR)
}

fn get_position(m: &mut emu_core::Machine, buf: u32) -> (u32, u32) {
    let (ret, n) = dsbuf(m, 4, buf, [OUT_ADDR, OUT2_ADDR, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 2));
    (read_u32(m, OUT_ADDR), read_u32(m, OUT2_ADDR))
}

#[test]
fn dsound_play_stop_position_lock_unlock_restore() {
    let mut m = setup();
    let ds = create_ds8(&mut m);

    // --- IDirectSound8: Compact / Initialize / VerifyCertification ---
    assert_eq!(ds8(&mut m, 7, ds, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 0));
    assert_eq!(ds8(&mut m, 10, ds, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 1));
    assert_eq!(
        ds8(&mut m, 10, ds, [GUID_ADDR, 0, 0, 0, 0, 0, 0, 0]),
        (0, 1)
    );
    // VerifyCertification: driver emulado não é certificado → 0.
    assert_eq!(ds8(&mut m, 11, ds, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]), (0, 1));
    assert_eq!(read_u32(&m, OUT_ADDR), 0);

    let buf = create_buffer(&mut m, ds);

    // --- GetStatus inicial: 0 (não tocando). NULL é INVALIDPARAM. ---
    assert_eq!(get_status(&mut m, buf), 0);
    assert_eq!(
        dsbuf(&mut m, 9, buf, [0, 0, 0, 0, 0, 0, 0, 0]).0,
        DSERR_INVALIDPARAM
    );

    // --- Play / Stop como transição de estado ---
    assert_eq!(dsbuf(&mut m, 12, buf, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 3));
    assert_eq!(get_status(&mut m, buf), 0x1); // DSBSTATUS_PLAYING
    assert_eq!(dsbuf(&mut m, 12, buf, [0, 0, 1, 0, 0, 0, 0, 0]), (0, 3));
    assert_eq!(get_status(&mut m, buf), 0x3); // PLAYING | LOOPING
                                              // Flags fora de DSBPLAY_* (0x3F) → INVALIDPARAM, estado inalterado.
    assert_eq!(
        dsbuf(&mut m, 12, buf, [0, 0, 0x40, 0, 0, 0, 0, 0]).0,
        DSERR_INVALIDPARAM
    );
    assert_eq!(get_status(&mut m, buf), 0x3);
    assert_eq!(dsbuf(&mut m, 18, buf, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 0));
    assert_eq!(get_status(&mut m, buf), 0);

    // --- SetCurrentPosition / GetCurrentPosition (o cursor não avança) ---
    assert_eq!(get_position(&mut m, buf), (0, 0));
    assert_eq!(dsbuf(&mut m, 13, buf, [1000, 0, 0, 0, 0, 0, 0, 0]), (0, 1));
    assert_eq!(get_position(&mut m, buf), (1000, 1000));
    // Posição >= dwBufferBytes (44100) → INVALIDPARAM.
    assert_eq!(
        dsbuf(&mut m, 13, buf, [44100, 0, 0, 0, 0, 0, 0, 0]).0,
        DSERR_INVALIDPARAM
    );
    assert_eq!(get_position(&mut m, buf), (1000, 1000));
    assert_eq!(dsbuf(&mut m, 13, buf, [44099, 0, 0, 0, 0, 0, 0, 0]), (0, 1));
    assert_eq!(get_position(&mut m, buf), (44099, 44099));
    // Play não reseta o cursor; Stop também não. Tocando, o write cursor
    // vem adiantado rate/50 com wrap: (44099 + 3528) % 44100 = 3527.
    assert_eq!(dsbuf(&mut m, 12, buf, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 3));
    assert_eq!(
        get_position(&mut m, buf),
        (44099, (44099 + 176400 / 50) % 44100)
    );
    assert_eq!(dsbuf(&mut m, 18, buf, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 0));
    assert_eq!(get_position(&mut m, buf), (44099, 44099));
    assert_eq!(dsbuf(&mut m, 13, buf, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 1));
    assert_eq!(get_position(&mut m, buf), (0, 0));

    // --- Lock / Unlock ---
    assert_eq!(m.com_data(buf, 14), 0); // DSBUF_LOCKED
    let (ret, n) = dsbuf(
        &mut m,
        11,
        buf,
        [
            0,
            4096,
            OUT_ADDR,
            OUT2_ADDR,
            OUT_ADDR + 8,
            OUT2_ADDR + 8,
            0,
            0,
        ],
    );
    assert_eq!((ret, n), (0, 7));
    let p1 = read_u32(&m, OUT_ADDR);
    assert_ne!(p1, 0);
    assert_eq!(read_u32(&m, OUT2_ADDR), 4096);
    assert_eq!(read_u32(&m, OUT_ADDR + 8), 0); // p2 = NULL
    assert_eq!(read_u32(&m, OUT2_ADDR + 8), 0); // s2 = 0
    assert_eq!(m.com_data(buf, 14), 1);
    // Unlock com ponteiro errado / bytes acima da capacidade → INVALIDPARAM.
    assert_eq!(
        dsbuf(&mut m, 19, buf, [p1 + 4, 4096, 0, 0, 0, 0, 0, 0]).0,
        DSERR_INVALIDPARAM
    );
    assert_eq!(
        dsbuf(&mut m, 19, buf, [p1, 4097, 0, 0, 0, 0, 0, 0]).0,
        DSERR_INVALIDPARAM
    );
    assert_eq!(m.com_data(buf, 14), 1); // continua travado após falha
    assert_eq!(dsbuf(&mut m, 19, buf, [p1, 4096, 0, 0, 0, 0, 0, 0]), (0, 4));
    assert_eq!(m.com_data(buf, 14), 0);

    // --- Restore: DS_OK (o buffer nunca é perdido) ---
    assert_eq!(dsbuf(&mut m, 20, buf, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 0));

    // --- Initialize (buffer): desc NULL → INVALIDPARAM; desc válida
    // re-inicializa (dwBufferBytes passa a 22050). Arg count real = 2.
    let buf2 = create_buffer(&mut m, ds);
    assert_eq!(
        dsbuf(&mut m, 10, buf2, [ds, 0, 0, 0, 0, 0, 0, 0]).0,
        DSERR_INVALIDPARAM
    );
    m.memory_write_u32(DESC_ADDR + 8, 22050).unwrap();
    assert_eq!(
        dsbuf(&mut m, 10, buf2, [ds, DESC_ADDR, 0, 0, 0, 0, 0, 0]),
        (0, 2)
    );
    // GetCaps devolve o novo tamanho.
    m.memory_write_u32(OUT_ADDR, 20).unwrap();
    assert_eq!(
        dsbuf(&mut m, 3, buf2, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]),
        (0, 1)
    );
    assert_eq!(read_u32(&m, OUT_ADDR + 8), 22050);

    // --- IKsPropertySet via QueryInterface ---
    m.memory_write_buf(GUID_ADDR, &IID_IKSPROPERTYSET).unwrap();
    m.memory_write_u32(OUT_ADDR, 0).unwrap();
    let (ret, _) = dsbuf(&mut m, 0, buf, [GUID_ADDR, OUT_ADDR, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let ks = read_u32(&m, OUT_ADDR);
    assert_ne!(ks, 0);
    // QuerySupport: *pulSupport = 0, S_OK.
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IKsPropertySet",
        5,
        ks,
        &[GUID_ADDR, 0, OUT_ADDR, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!((ret, n), (0, 3));
    assert_eq!(read_u32(&m, OUT_ADDR), 0);
    // Get / Set: E_NOTIMPL (0x80004001 — não E_ABORT).
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IKsPropertySet",
        3,
        ks,
        &[GUID_ADDR, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!((ret, n), (E_NOTIMPL, 6));
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IKsPropertySet",
        4,
        ks,
        &[GUID_ADDR, 0, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!((ret, n), (E_NOTIMPL, 7));
}
