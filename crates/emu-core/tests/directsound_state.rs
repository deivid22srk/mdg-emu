//! Teste de integração: o estado do DirectSound é guardado e devolvido.
//!
//! O áudio continua mudo, mas os getters devolvem o que os setters
//! guardaram (volume/pan/frequência/formato/caps/3D), como no DirectSound
//! real. Também cobre o `QueryInterface` para `IDirectSound3DBuffer8`,
//! `IDirectSound3DListener8` e `IDirectSoundNotify8`.

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

const SCRATCH: u32 = 0x1000_0000;
const DESC_ADDR: u32 = SCRATCH + 0x100; // DSBUFFERDESC (20 bytes)
const FMT_ADDR: u32 = SCRATCH + 0x200; // WAVEFORMATEX (18 bytes)
const OUT_ADDR: u32 = SCRATCH + 0x300; // ponteiro de saída / struct de saída
const OUT2_ADDR: u32 = SCRATCH + 0x400; // segundo ponteiro de saída
const GUID_ADDR: u32 = SCRATCH + 0x500; // GUID de 16 bytes p/ QueryInterface
const NOTIFY_ADDR: u32 = SCRATCH + 0x600; // DSBPOSITIONNOTIFY[2] (16 bytes)

const DSERR_INVALIDPARAM: u32 = 0x8878_000A;

const IID_DS3DBUFFER: [u8; 16] = [
    0x86, 0xFA, 0x9A, 0x27, 0x81, 0x49, 0xCE, 0x11, 0xA5, 0x21, 0x00, 0x20, 0xAF, 0x0B, 0xE5, 0x60,
];
const IID_DS3DLISTENER: [u8; 16] = [
    0x84, 0xFA, 0x9A, 0x27, 0x81, 0x49, 0xCE, 0x11, 0xA5, 0x21, 0x00, 0x20, 0xAF, 0x0B, 0xE5, 0x60,
];
const IID_DSNOTIFY: [u8; 16] = [
    0x83, 0x07, 0x21, 0xB0, 0xCD, 0x89, 0xD0, 0x11, 0xAF, 0x08, 0x00, 0xA0, 0xC9, 0x25, 0xCD, 0x16,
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

/// Cria um `IDirectSound8` com os defaults de `DirectSoundCreate8`.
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
    // WAVEFORMATEX: tag 1, 2 canais, 44100 Hz, 176400 B/s, align 4, 16 bits.
    let mut fmt = [0u8; 18];
    fmt[0..2].copy_from_slice(&1u16.to_le_bytes());
    fmt[2..4].copy_from_slice(&2u16.to_le_bytes());
    fmt[4..8].copy_from_slice(&44100u32.to_le_bytes());
    fmt[8..12].copy_from_slice(&176400u32.to_le_bytes());
    fmt[12..14].copy_from_slice(&4u16.to_le_bytes());
    fmt[14..16].copy_from_slice(&16u16.to_le_bytes());
    m.memory_write_buf(FMT_ADDR, &fmt).unwrap();
    // DSBUFFERDESC: dwSize 20, dwFlags 0xE0, dwBufferBytes 44100, reserved 0.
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

fn read_vec3(m: &emu_core::Machine, addr: u32) -> (u32, u32, u32) {
    (
        read_u32(m, addr),
        read_u32(m, addr + 4),
        read_u32(m, addr + 8),
    )
}

#[test]
fn dsound8_get_caps_reais() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    // dwSize < 96 é DSERR_INVALIDPARAM.
    m.memory_write_u32(OUT_ADDR, 0).unwrap();
    let (ret, _) = ds8(&mut m, 4, ds, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, DSERR_INVALIDPARAM);
    // NULL também é erro.
    let (ret, _) = ds8(&mut m, 4, ds, [0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, DSERR_INVALIDPARAM);
    // DSCAPS real (96 bytes).
    m.memory_write_u32(OUT_ADDR, 96).unwrap();
    let (ret, _) = ds8(&mut m, 4, ds, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 96); // dwSize
                                            // dwFlags: PRIMARYSTEREO|PRIMARY16BIT|CONTINUOUSRATE|EMULDRIVER|
                                            // SECONDARYSTEREO|SECONDARY16BIT = 0xA3A.
    assert_eq!(read_u32(&m, OUT_ADDR + 4), 0xA3A);
    assert_eq!(read_u32(&m, OUT_ADDR + 8), 8000); // dwMinSecondarySampleRate
    assert_eq!(read_u32(&m, OUT_ADDR + 12), 48000); // dwMaxSecondarySampleRate
    assert_eq!(read_u32(&m, OUT_ADDR + 16), 1); // dwPrimaryBuffers
    assert_eq!(read_u32(&m, OUT_ADDR + 20), 0); // dwMaxHwMixingAllBuffers
}

#[test]
fn dsound8_cooperative_level_e_speaker_config() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    // Default: DSSPEAKER_STEREO|GEOMETRY_NARROW (0x12).
    let (ret, _) = ds8(&mut m, 8, ds, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 0x12);
    // SetSpeakerConfig guarda; GetSpeakerConfig devolve.
    let (ret, _) = ds8(&mut m, 9, ds, [0x06, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = ds8(&mut m, 8, ds, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 0x06);
    // SetCooperativeLevel: 1..4 ok, fora disso é erro.
    let (ret, _) = ds8(&mut m, 6, ds, [0x1234, 2, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = ds8(&mut m, 6, ds, [0x1234, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, DSERR_INVALIDPARAM);
    let (ret, _) = ds8(&mut m, 6, ds, [0x1234, 5, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, DSERR_INVALIDPARAM);
}

#[test]
fn dsound_buffer_caps_formato_e_volume_pan_frequencia() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);
    // GetCaps: DSBCAPS real (20 bytes).
    m.memory_write_u32(OUT_ADDR, 20).unwrap();
    let (ret, _) = dsbuf(&mut m, 3, buf, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 20); // dwSize
                                            // dwFlags: CTRL_FREQUENCY|CTRL_PAN|CTRL_VOLUME (0xE0) + LOCCOFTWARE.
    assert_eq!(read_u32(&m, OUT_ADDR + 4), 0xE0 | 0x8);
    assert_eq!(read_u32(&m, OUT_ADDR + 8), 44100); // dwBufferBytes
    assert_eq!(read_u32(&m, OUT_ADDR + 12), 176400); // dwUnlockTransferRate
    assert_eq!(read_u32(&m, OUT_ADDR + 16), 0); // dwPlayCpu
                                                // dwSize < 20 é erro.
    m.memory_write_u32(OUT_ADDR, 0).unwrap();
    let (ret, _) = dsbuf(&mut m, 3, buf, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, DSERR_INVALIDPARAM);
    // GetFormat: o formato do DSBUFFERDESC (44100 Hz estéreo 16-bit).
    m.memory_write_u32(OUT2_ADDR, 0).unwrap();
    let (ret, _) = dsbuf(&mut m, 5, buf, [OUT_ADDR, 18, OUT2_ADDR, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT2_ADDR), 18); // pdwSizeWritten
    assert_eq!(read_u32(&m, OUT_ADDR + 4), 44100); // nSamplesPerSec
    assert_eq!(read_u32(&m, OUT_ADDR), 0x0002_0001); // tag 1 + 2 canais
                                                     // Volume: default 0 (DSBVOLUME_MAX); guarda e valida o range.
    let (ret, _) = dsbuf(&mut m, 6, buf, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 0);
    let (ret, _) = dsbuf(&mut m, 15, buf, [(-5000i32) as u32, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = dsbuf(&mut m, 6, buf, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), (-5000i32) as u32);
    let (ret, _) = dsbuf(&mut m, 15, buf, [(-10001i32) as u32, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, DSERR_INVALIDPARAM);
    let (ret, _) = dsbuf(&mut m, 15, buf, [1, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, DSERR_INVALIDPARAM);
    // Pan: default 0 (centro); guarda e valida o range.
    let (ret, _) = dsbuf(&mut m, 7, buf, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 0);
    let (ret, _) = dsbuf(&mut m, 16, buf, [(-10000i32) as u32, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = dsbuf(&mut m, 7, buf, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), (-10000i32) as u32);
    let (ret, _) = dsbuf(&mut m, 16, buf, [10001, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, DSERR_INVALIDPARAM);
    // Frequência: default = nSamplesPerSec do formato (44100); guarda e
    // valida o range 100..100000.
    let (ret, _) = dsbuf(&mut m, 8, buf, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 44100);
    let (ret, _) = dsbuf(&mut m, 17, buf, [48000, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = dsbuf(&mut m, 8, buf, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 48000);
    let (ret, _) = dsbuf(&mut m, 17, buf, [99, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, DSERR_INVALIDPARAM);
    let (ret, _) = dsbuf(&mut m, 17, buf, [100001, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, DSERR_INVALIDPARAM);
    // SetFormat: o novo formato passa a ser o devolvido e a frequência
    // segue o nSamplesPerSec (22050 Hz mono 8-bit).
    let mut fmt = [0u8; 18];
    fmt[0..2].copy_from_slice(&1u16.to_le_bytes());
    fmt[2..4].copy_from_slice(&1u16.to_le_bytes());
    fmt[4..8].copy_from_slice(&22050u32.to_le_bytes());
    fmt[8..12].copy_from_slice(&22050u32.to_le_bytes());
    fmt[12..14].copy_from_slice(&1u16.to_le_bytes());
    fmt[14..16].copy_from_slice(&8u16.to_le_bytes());
    m.memory_write_buf(FMT_ADDR, &fmt).unwrap();
    let (ret, _) = dsbuf(&mut m, 14, buf, [FMT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = dsbuf(&mut m, 5, buf, [OUT_ADDR, 18, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR + 4), 22050);
    assert_eq!(read_u32(&m, OUT_ADDR), 0x0001_0001); // tag 1 + 1 canal
    let (ret, _) = dsbuf(&mut m, 8, buf, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 22050);
    // SetFormat(NULL) é erro.
    let (ret, _) = dsbuf(&mut m, 14, buf, [0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, DSERR_INVALIDPARAM);
}

#[test]
fn dsound_buffer_sem_formato_usa_default_22050() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    // DSBUFFERDESC sem lpwfxFormat: formato default PCM 22050 Hz estéreo.
    m.memory_write_u32(DESC_ADDR, 20).unwrap();
    m.memory_write_u32(DESC_ADDR + 4, 0).unwrap();
    m.memory_write_u32(DESC_ADDR + 8, 8192).unwrap();
    m.memory_write_u32(DESC_ADDR + 12, 0).unwrap();
    m.memory_write_u32(DESC_ADDR + 16, 0).unwrap();
    m.memory_write_u32(OUT_ADDR, 0).unwrap();
    let (ret, _) = ds8(&mut m, 3, ds, [DESC_ADDR, OUT_ADDR, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let buf = read_u32(&m, OUT_ADDR);
    let (ret, _) = dsbuf(&mut m, 5, buf, [OUT_ADDR, 18, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR + 4), 22050);
    let (ret, _) = dsbuf(&mut m, 8, buf, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 22050);
}

#[test]
fn dsound_duplicate_herda_estado() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);
    dsbuf(&mut m, 15, buf, [(-3000i32) as u32, 0, 0, 0, 0, 0, 0, 0]);
    dsbuf(&mut m, 16, buf, [5000, 0, 0, 0, 0, 0, 0, 0]);
    dsbuf(&mut m, 17, buf, [32000, 0, 0, 0, 0, 0, 0, 0]);
    m.memory_write_u32(OUT_ADDR, 0).unwrap();
    let (ret, _) = ds8(&mut m, 5, ds, [buf, OUT_ADDR, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let dup = read_u32(&m, OUT_ADDR);
    assert_ne!(dup, 0);
    assert_ne!(dup, buf);
    let (ret, _) = dsbuf(&mut m, 6, dup, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), (-3000i32) as u32);
    let (ret, _) = dsbuf(&mut m, 7, dup, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 5000);
    let (ret, _) = dsbuf(&mut m, 8, dup, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 32000);
    // O duplicado tem o mesmo tamanho de buffer.
    m.memory_write_u32(OUT_ADDR, 20).unwrap();
    let (ret, _) = dsbuf(&mut m, 3, dup, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR + 8), 44100);
}

#[test]
fn dsound_3d_buffer_estado() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);
    // QueryInterface para IDirectSound3DBuffer8.
    m.memory_write_buf(GUID_ADDR, &IID_DS3DBUFFER).unwrap();
    m.memory_write_u32(OUT_ADDR, 0).unwrap();
    let (ret, _) = dsbuf(&mut m, 0, buf, [GUID_ADDR, OUT_ADDR, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let b3d = read_u32(&m, OUT_ADDR);
    assert_ne!(b3d, 0);
    let b3d_call = |m: &mut emu_core::Machine, index: usize, args: [u32; 8]| {
        emu_core::d3d8::dispatch(m, "IDirectSound3DBuffer8", index, b3d, &args).unwrap()
    };
    // GetAllParameters: defaults do DS3DBUFFER.
    let (ret, _) = b3d_call(&mut m, 3, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 64); // dwSize
    assert_eq!(read_u32(&m, OUT_ADDR + 28), 360); // dwInsideConeAngle
    assert_eq!(read_u32(&m, OUT_ADDR + 32), 360); // dwOutsideConeAngle
    assert_eq!(read_u32(&m, OUT_ADDR + 44), 0x3F80_0000); // vConeOrientation.z
    assert_eq!(read_u32(&m, OUT_ADDR + 48), 0); // lConeOutsideVolume
    assert_eq!(read_u32(&m, OUT_ADDR + 52), 0x3F80_0000); // flMinDistance
    assert_eq!(read_u32(&m, OUT_ADDR + 56), 0x4E6E_6B28); // flMaxDistance = 1e9
    assert_eq!(read_u32(&m, OUT_ADDR + 60), 0); // dwMode
                                                // SetPosition/GetPosition (1.0, 2.0, 3.0).
    let mut v = [0u8; 12];
    v[0..4].copy_from_slice(&0x3F80_0000u32.to_le_bytes());
    v[4..8].copy_from_slice(&0x4000_0000u32.to_le_bytes());
    v[8..12].copy_from_slice(&0x4040_0000u32.to_le_bytes());
    m.memory_write_buf(OUT2_ADDR, &v).unwrap();
    let (ret, _) = b3d_call(&mut m, 19, [OUT2_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = b3d_call(&mut m, 10, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(
        read_vec3(&m, OUT_ADDR),
        (0x3F80_0000, 0x4000_0000, 0x4040_0000)
    );
    // SetConeAngles/GetConeAngles (90, 180) — dois ponteiros.
    let (ret, _) = b3d_call(&mut m, 15, [90, 180, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = b3d_call(&mut m, 6, [OUT_ADDR, OUT2_ADDR, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 90);
    assert_eq!(read_u32(&m, OUT2_ADDR), 180);
    // SetMinDistance/SetMaxDistance/SetMode/SetConeOutsideVolume.
    let (ret, _) = b3d_call(&mut m, 17, [0x4020_0000, 0, 0, 0, 0, 0, 0, 0]); // 2.5f
    assert_eq!(ret, 0);
    let (ret, _) = b3d_call(&mut m, 16, [0x43FA_0000, 0, 0, 0, 0, 0, 0, 0]); // 500.0f
    assert_eq!(ret, 0);
    let (ret, _) = b3d_call(&mut m, 18, [1, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = b3d_call(&mut m, 13, [(-2000i32) as u32, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = b3d_call(&mut m, 8, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 0x4020_0000);
    let (ret, _) = b3d_call(&mut m, 7, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 0x43FA_0000);
    let (ret, _) = b3d_call(&mut m, 9, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 1);
    let (ret, _) = b3d_call(&mut m, 4, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), (-2000i32) as u32);
    // SetAllParameters/GetAllParameters: round-trip do struct inteiro.
    let mut all = [0u8; 64];
    all[0..4].copy_from_slice(&64u32.to_le_bytes());
    all[4..8].copy_from_slice(&0x3F80_0000u32.to_le_bytes()); // pos.x = 1.0
    all[28..32].copy_from_slice(&45u32.to_le_bytes()); // inside = 45
    all[52..56].copy_from_slice(&0x40A0_0000u32.to_le_bytes()); // min = 5.0
    m.memory_write_buf(OUT2_ADDR, &all).unwrap();
    let (ret, _) = b3d_call(&mut m, 12, [OUT2_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = b3d_call(&mut m, 3, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR + 4), 0x3F80_0000);
    assert_eq!(read_u32(&m, OUT_ADDR + 28), 45);
    assert_eq!(read_u32(&m, OUT_ADDR + 52), 0x40A0_0000);
}

#[test]
fn dsound_3d_listener_estado() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    // QueryInterface no device para IDirectSound3DListener8.
    m.memory_write_buf(GUID_ADDR, &IID_DS3DLISTENER).unwrap();
    m.memory_write_u32(OUT_ADDR, 0).unwrap();
    let (ret, _) = ds8(&mut m, 0, ds, [GUID_ADDR, OUT_ADDR, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let lis = read_u32(&m, OUT_ADDR);
    assert_ne!(lis, 0);
    let lis_call = |m: &mut emu_core::Machine, index: usize, args: [u32; 8]| {
        emu_core::d3d8::dispatch(m, "IDirectSound3DListener8", index, lis, &args).unwrap()
    };
    // GetAllParameters: defaults do DS3DLISTENER.
    let (ret, _) = lis_call(&mut m, 3, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 64); // dwSize
    assert_eq!(read_vec3(&m, OUT_ADDR + 28), (0, 0, 0x3F80_0000)); // vOrientFront = (0,0,1)
    assert_eq!(read_vec3(&m, OUT_ADDR + 40), (0, 0x3F80_0000, 0)); // vOrientTop = (0,1,0)
    assert_eq!(read_u32(&m, OUT_ADDR + 52), 0x3F80_0000); // flDistanceFactor
    assert_eq!(read_u32(&m, OUT_ADDR + 56), 0x3F80_0000); // flRolloffFactor
    assert_eq!(read_u32(&m, OUT_ADDR + 60), 0x3F80_0000); // flDopplerFactor
                                                          // SetPosition/GetPosition.
    let (ret, _) = lis_call(
        &mut m,
        14,
        [0x4080_0000, 0x40A0_0000, 0x40C0_0000, 0, 0, 0, 0, 0],
    ); // (4.0, 5.0, 6.0)
    assert_eq!(ret, 0);
    let (ret, _) = lis_call(&mut m, 7, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(
        read_vec3(&m, OUT_ADDR),
        (0x4080_0000, 0x40A0_0000, 0x40C0_0000)
    );
    // SetOrientation/GetOrientation (frente (0,0,-1), topo (0,1,0)).
    let (ret, _) = lis_call(&mut m, 13, [0, 0, 0xBF80_0000, 0, 0x3F80_0000, 0, 0, 0]);
    assert_eq!(ret, 0);
    let (ret, _) = lis_call(&mut m, 6, [OUT_ADDR, OUT2_ADDR, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_vec3(&m, OUT_ADDR), (0, 0, 0xBF80_0000));
    assert_eq!(read_vec3(&m, OUT2_ADDR), (0, 0x3F80_0000, 0));
    // SetDistanceFactor/SetDopplerFactor/SetRolloffFactor.
    let (ret, _) = lis_call(&mut m, 11, [0x3F00_0000, 0, 0, 0, 0, 0, 0, 0]); // 0.5f
    assert_eq!(ret, 0);
    let (ret, _) = lis_call(&mut m, 12, [0x4000_0000, 0, 0, 0, 0, 0, 0, 0]); // 2.0f
    assert_eq!(ret, 0);
    let (ret, _) = lis_call(&mut m, 15, [0x3E80_0000, 0, 0, 0, 0, 0, 0, 0]); // 0.25f
    assert_eq!(ret, 0);
    let (ret, _) = lis_call(&mut m, 4, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 0x3F00_0000);
    let (ret, _) = lis_call(&mut m, 5, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 0x4000_0000);
    let (ret, _) = lis_call(&mut m, 8, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 0x3E80_0000);
}

#[test]
fn dsound_notify_guarda_posicoes() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);
    // QueryInterface para IDirectSoundNotify8.
    m.memory_write_buf(GUID_ADDR, &IID_DSNOTIFY).unwrap();
    m.memory_write_u32(OUT_ADDR, 0).unwrap();
    let (ret, _) = dsbuf(&mut m, 0, buf, [GUID_ADDR, OUT_ADDR, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let notify = read_u32(&m, OUT_ADDR);
    assert_ne!(notify, 0);
    // SetNotificationPositions(2, [{offset 0, event 0x1111}, {offset 22050, event 0x2222}]).
    let mut arr = [0u8; 16];
    arr[0..4].copy_from_slice(&0u32.to_le_bytes());
    arr[4..8].copy_from_slice(&0x1111u32.to_le_bytes());
    arr[8..12].copy_from_slice(&22050u32.to_le_bytes());
    arr[12..16].copy_from_slice(&0x2222u32.to_le_bytes());
    m.memory_write_buf(NOTIFY_ADDR, &arr).unwrap();
    let (ret, _) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirectSoundNotify8",
        3,
        notify,
        &[2, NOTIFY_ADDR, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!(ret, 0);
    // O objeto guardou a contagem e uma cópia do array.
    assert_eq!(m.com_data(notify, 0), 2);
    let copy = m.com_data(notify, 1);
    assert_ne!(copy, 0);
    assert_eq!(read_u32(&m, copy), 0);
    assert_eq!(read_u32(&m, copy + 4), 0x1111);
    assert_eq!(read_u32(&m, copy + 8), 22050);
    assert_eq!(read_u32(&m, copy + 12), 0x2222);
}
