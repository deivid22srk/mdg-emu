//! Testes da Fase 6 do roadmap (ACHADO-054/042): volume label
//! genérico + perfil de compatibilidade, IsDebuggerPresent,
//! DirectDraw 1/2/3, waveOut, MCI, DirectMusic e duração DirectShow.

use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000;

fn new_machine() -> emu_core::Machine {
    let mut m = emu_core::Machine::new().unwrap();
    for base in [STACK, SCRATCH] {
        m.mem
            .map_region(
                base,
                0x8000,
                emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
            )
            .unwrap();
    }
    m.start(0x1000, STACK);
    m
}

fn call(m: &mut emu_core::Machine, dll: &str, name: &str, args: &[u32]) -> u32 {
    let mut sp = STACK;
    for &v in args.iter().rev() {
        sp -= 4;
        m.mem.write_u32(sp, v).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    let f = m.hle.resolve(dll, name).unwrap().handler;
    f(m).unwrap()
}

fn write_cstr(m: &mut emu_core::Machine, addr: u32, s: &str) {
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    m.mem.write(addr, &b).unwrap();
}

fn write_wide(m: &mut emu_core::Machine, addr: u32, s: &str) {
    let bytes: Vec<u8> = s
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(|w| w.to_le_bytes())
        .collect();
    m.mem.write(addr, &bytes).unwrap();
}

fn read_cstr(m: &emu_core::Machine, addr: u32) -> String {
    String::from_utf8_lossy(&m.mem.read_cstr(addr, 128).unwrap()).into_owned()
}

/// WAV PCM 16-bit mono 8000 Hz com `ms` de duração.
fn make_wav(ms: u32) -> Vec<u8> {
    let frames = 8000 * ms / 1000;
    let data_len = frames * 2;
    let mut v = Vec::new();
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + data_len).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes()); // PCM
    v.extend_from_slice(&1u16.to_le_bytes()); // mono
    v.extend_from_slice(&8000u32.to_le_bytes());
    v.extend_from_slice(&16000u32.to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&16u16.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data_len.to_le_bytes());
    v.resize(v.len() + data_len as usize, 0);
    v
}

fn temp_game_dir(files: &[(&str, Vec<u8>)]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "mdg-fase6-{}-{:p}",
        std::process::id(),
        files as *const _
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, bytes) in files {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    dir
}

#[test]
fn volume_label_generico_e_perfil_batman() {
    let mut m = new_machine();
    // Jogo genérico: D: não é BATMAN, C: é GAME/NTFS.
    write_cstr(&mut m, SCRATCH, "D:\\");
    let ok = call(
        &mut m,
        "kernel32.dll",
        "GetVolumeInformationA",
        &[
            SCRATCH,
            SCRATCH + 0x100,
            64,
            SCRATCH + 0x200,
            SCRATCH + 0x204,
            SCRATCH + 0x208,
            SCRATCH + 0x300,
            64,
        ],
    );
    assert_eq!(ok, 1);
    assert_eq!(read_cstr(&m, SCRATCH + 0x100), "GAME");
    assert_eq!(read_cstr(&m, SCRATCH + 0x300), "CDFS");
    let serial_generic = m.mem.read_u32(SCRATCH + 0x200).unwrap();
    assert_ne!(serial_generic, 0x424D_414E);
    // Serial determinístico: mesma chamada, mesmo serial.
    call(
        &mut m,
        "kernel32.dll",
        "GetVolumeInformationA",
        &[SCRATCH, 0, 0, SCRATCH + 0x210, 0, 0, 0, 0],
    );
    assert_eq!(m.mem.read_u32(SCRATCH + 0x210).unwrap(), serial_generic);
    // Raiz inválida -> FALSE.
    write_cstr(&mut m, SCRATCH, "9:\\");
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "GetVolumeInformationA",
            &[SCRATCH, 0, 0, 0, 0, 0, 0, 0]
        ),
        0
    );
    // Perfil Batman (sem ISO): BATMAN/BMAN preservados.
    m.module_path = "C:\\Data\\Batman.exe".to_string();
    write_cstr(&mut m, SCRATCH, "D:\\");
    call(
        &mut m,
        "kernel32.dll",
        "GetVolumeInformationA",
        &[
            SCRATCH,
            SCRATCH + 0x100,
            64,
            SCRATCH + 0x200,
            0,
            0,
            SCRATCH + 0x300,
            64,
        ],
    );
    assert_eq!(read_cstr(&m, SCRATCH + 0x100), "BATMAN");
    assert_eq!(m.mem.read_u32(SCRATCH + 0x200).unwrap(), 0x424D_414E);
    // C: continua não-BATMAN mesmo no Batman.
    write_cstr(&mut m, SCRATCH, "C:\\");
    call(
        &mut m,
        "kernel32.dll",
        "GetVolumeInformationA",
        &[SCRATCH, SCRATCH + 0x100, 64, 0, 0, 0, SCRATCH + 0x300, 64],
    );
    assert_eq!(read_cstr(&m, SCRATCH + 0x100), "GAME");
    assert_eq!(read_cstr(&m, SCRATCH + 0x300), "NTFS");
}

#[test]
fn is_debugger_present_false() {
    let mut m = new_machine();
    assert_eq!(call(&mut m, "kernel32.dll", "IsDebuggerPresent", &[]), 0);
    m.mem.write_u32(SCRATCH, 0xFFFF).unwrap();
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "CheckRemoteDebuggerPresent",
            &[0xFFFF_FFFF, SCRATCH]
        ),
        1
    );
    assert_eq!(m.mem.read_u32(SCRATCH).unwrap(), 0);
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "CheckRemoteDebuggerPresent",
            &[0xFFFF_FFFF, 0]
        ),
        0
    );
}

#[test]
fn directdraw_qi_versoes_e_slots() {
    let mut m = new_machine();
    assert_eq!(
        call(
            &mut m,
            "ddraw.dll",
            "DirectDrawCreate",
            &[0, SCRATCH + 0x40, 0]
        ),
        0
    );
    let v1 = m.mem.read_u32(SCRATCH + 0x40).unwrap();
    assert_eq!(m.com.by_this(v1).unwrap().kind, "IDirectDraw");
    // QI para 2/3/7: objetos com a vtable da versão (24/25/30 slots,
    // ddraw.h do mingw).
    for (iid, kind) in [
        (emu_core::ddraw::IID_IDIRECTDRAW2, "IDirectDraw2"),
        (emu_core::ddraw::IID_IDIRECTDRAW3, "IDirectDraw3"),
        (emu_core::ddraw::IID_IDIRECTDRAW7, "IDirectDraw7"),
    ] {
        m.mem.write(SCRATCH, &iid).unwrap();
        let (hr, n) = emu_core::ddraw::dispatch(
            &mut m,
            "IDirectDraw",
            0,
            v1,
            &[SCRATCH, SCRATCH + 0x50, 0, 0, 0, 0, 0, 0],
        )
        .unwrap();
        assert_eq!((hr, n), (0, 2), "{kind}");
        let obj = m.mem.read_u32(SCRATCH + 0x50).unwrap();
        let o = m.com.by_this(obj).unwrap();
        assert_eq!(o.kind, kind);
        assert_eq!(
            o.methods.len(),
            match kind {
                "IDirectDraw2" => 24,
                "IDirectDraw3" => 25,
                _ => 30,
            }
        );
    }
    // SetDisplayMode no v2 (slot 21, 5 args do v2 em diante) e
    // WaitForVerticalBlank (slot 22, 2 args em todas as versões).
    m.mem
        .write(SCRATCH, &emu_core::ddraw::IID_IDIRECTDRAW2)
        .unwrap();
    emu_core::ddraw::dispatch(
        &mut m,
        "IDirectDraw",
        0,
        v1,
        &[SCRATCH, SCRATCH + 0x50, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    let v2 = m.mem.read_u32(SCRATCH + 0x50).unwrap();
    let (hr, n) = emu_core::ddraw::dispatch(
        &mut m,
        "IDirectDraw2",
        21,
        v2,
        &[800, 600, 16, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!((hr, n), (0, 5));
    // Estado partilhado com a raiz v1.
    assert_eq!(m.com.data(v1, 2), 800);
    let (hr, n) =
        emu_core::ddraw::dispatch(&mut m, "IDirectDraw2", 22, v2, &[1, 0, 0, 0, 0, 0, 0, 0])
            .unwrap();
    assert_eq!((hr, n), (0, 2));
    // CreateEx com IID do 3 cria direto o objeto 3; IID lixo falha.
    m.mem
        .write(SCRATCH, &emu_core::ddraw::IID_IDIRECTDRAW3)
        .unwrap();
    assert_eq!(
        call(
            &mut m,
            "ddraw.dll",
            "DirectDrawCreateEx",
            &[0, SCRATCH + 0x60, SCRATCH, 0]
        ),
        0
    );
    let obj = m.mem.read_u32(SCRATCH + 0x60).unwrap();
    assert_eq!(m.com.by_this(obj).unwrap().kind, "IDirectDraw3");
    m.mem.write(SCRATCH, &[0xAAu8; 16]).unwrap();
    assert_eq!(
        call(
            &mut m,
            "ddraw.dll",
            "DirectDrawCreateEx",
            &[0, SCRATCH + 0x60, SCRATCH, 0]
        ),
        0x8000_0402
    );
    assert_eq!(m.mem.read_u32(SCRATCH + 0x60).unwrap(), 0);
}

#[test]
fn waveout_open_write_posicao_e_done() {
    let mut m = new_machine();
    assert_eq!(call(&mut m, "winmm.dll", "waveOutGetNumDevs", &[]), 1);
    // WAVEFORMATEX PCM mono 8000 Hz 16 bits em SCRATCH.
    let mut fmt = [0u8; 18];
    fmt[0..2].copy_from_slice(&1u16.to_le_bytes());
    fmt[2..4].copy_from_slice(&1u16.to_le_bytes());
    fmt[4..8].copy_from_slice(&8000u32.to_le_bytes());
    fmt[8..12].copy_from_slice(&16000u32.to_le_bytes());
    fmt[12..14].copy_from_slice(&2u16.to_le_bytes());
    fmt[14..16].copy_from_slice(&16u16.to_le_bytes());
    m.mem.write(SCRATCH, &fmt).unwrap();
    // Query não abre.
    assert_eq!(
        call(
            &mut m,
            "winmm.dll",
            "waveOutOpen",
            &[SCRATCH + 0x100, 0xFFFF_FFFF, SCRATCH, 0, 0, 1]
        ),
        0
    );
    assert_eq!(
        call(
            &mut m,
            "winmm.dll",
            "waveOutOpen",
            &[SCRATCH + 0x100, 0xFFFF_FFFF, SCRATCH, 0, 0, 0]
        ),
        0
    );
    let hwo = m.mem.read_u32(SCRATCH + 0x100).unwrap();
    assert_ne!(hwo, 0);
    // WAVEHDR em SCRATCH+0x200, dados em SCRATCH+0x300 (8000 frames = 1 s).
    m.mem.write_u32(SCRATCH + 0x200, SCRATCH + 0x300).unwrap();
    m.mem.write_u32(SCRATCH + 0x204, 16000).unwrap();
    // Write sem prepare -> WAVERR_UNPREPARED (34).
    assert_eq!(
        call(
            &mut m,
            "winmm.dll",
            "waveOutWrite",
            &[hwo, SCRATCH + 0x200, 32]
        ),
        34
    );
    assert_eq!(
        call(
            &mut m,
            "winmm.dll",
            "waveOutPrepareHeader",
            &[hwo, SCRATCH + 0x200, 32]
        ),
        0
    );
    assert_eq!(
        call(
            &mut m,
            "winmm.dll",
            "waveOutWrite",
            &[hwo, SCRATCH + 0x200, 32]
        ),
        0
    );
    // Em fila, ainda não done.
    let flags = m.mem.read_u32(SCRATCH + 0x210).unwrap();
    assert_eq!(flags & 0x10, 0x10); // WHDR_INQUEUE
    assert_eq!(flags & 0x1, 0);
    // Posição avança com o relógio virtual.
    m.clock_micros += 500_000;
    m.mem.write_u32(SCRATCH + 0x400, 1).unwrap(); // TIME_MS
    assert_eq!(
        call(
            &mut m,
            "winmm.dll",
            "waveOutGetPosition",
            &[hwo, SCRATCH + 0x400, 8]
        ),
        0
    );
    let pos = m.mem.read_u32(SCRATCH + 0x404).unwrap();
    assert!((400..=600).contains(&pos), "posição {pos} ms");
    // Depois do fim (1 s), o poll conclui o buffer.
    m.clock_micros += 600_000;
    emu_core::winmm_audio::poll(&mut m);
    let flags = m.mem.read_u32(SCRATCH + 0x210).unwrap();
    assert_eq!(flags & 0x1, 0x1); // WHDR_DONE
    assert_eq!(flags & 0x10, 0);
    // Volume round-trip e close.
    assert_eq!(
        call(&mut m, "winmm.dll", "waveOutSetVolume", &[hwo, 0x8000_4000]),
        0
    );
    assert_eq!(
        call(
            &mut m,
            "winmm.dll",
            "waveOutGetVolume",
            &[hwo, SCRATCH + 0x400]
        ),
        0
    );
    assert_eq!(m.mem.read_u32(SCRATCH + 0x400).unwrap(), 0x8000_4000);
    assert_eq!(call(&mut m, "winmm.dll", "waveOutClose", &[hwo]), 0);
    assert_eq!(call(&mut m, "winmm.dll", "waveOutClose", &[hwo]), 5);
}

#[test]
fn mci_waveaudio_estado_e_cdaudio() {
    let dir = temp_game_dir(&[("musica.wav", make_wav(2000))]);
    let mut m = new_machine();
    m.files.set_root(dir.clone());
    let send = |m: &mut emu_core::Machine, cmd: &str| -> (u32, String) {
        write_cstr(m, SCRATCH, cmd);
        let code = call(
            m,
            "winmm.dll",
            "mciSendStringA",
            &[SCRATCH, SCRATCH + 0x400, 128, 0],
        );
        (code, read_cstr(m, SCRATCH + 0x400))
    };
    let (code, _) = send(&mut m, "open musica.wav type waveaudio alias musica");
    assert_eq!(code, 0);
    let (code, len) = send(&mut m, "status musica length");
    assert_eq!(code, 0);
    assert_eq!(len, "2000");
    let (code, mode) = send(&mut m, "status musica mode");
    assert_eq!((code, mode.as_str()), (0, "stopped"));
    assert_eq!(send(&mut m, "play musica").0, 0);
    let (_, mode) = send(&mut m, "status musica mode");
    assert_eq!(mode, "playing");
    m.clock_micros += 500_000;
    let (_, pos) = send(&mut m, "status musica position");
    let pos: u64 = pos.parse().unwrap();
    assert!((400..=600).contains(&pos), "posição MCI {pos}");
    assert_eq!(send(&mut m, "pause musica").0, 0);
    let (_, mode) = send(&mut m, "status musica mode");
    assert_eq!(mode, "paused");
    assert_eq!(send(&mut m, "close musica").0, 0);
    // Arquivo ausente é erro, não sucesso falso.
    assert_ne!(
        send(&mut m, "open naoexiste.wav type waveaudio alias x").0,
        0
    );
    // cdaudio: máquina de estados responde.
    assert_eq!(send(&mut m, "open cdaudio alias cd").0, 0);
    assert_eq!(send(&mut m, "play cd from 0").0, 0);
    let (_, mode) = send(&mut m, "status cd mode");
    assert_eq!(mode, "playing");
    assert_eq!(send(&mut m, "stop cd").0, 0);
    assert_eq!(send(&mut m, "close cd").0, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn directmusic_caminho_canonico() {
    // MIDI mínimo: 1 track, divisão 96, nota de 96 ticks (1 semínima
    // a 120 bpm = 500 ms).
    let mut midi = Vec::new();
    midi.extend_from_slice(b"MThd");
    midi.extend_from_slice(&6u32.to_be_bytes());
    midi.extend_from_slice(&0u16.to_be_bytes());
    midi.extend_from_slice(&1u16.to_be_bytes());
    midi.extend_from_slice(&96u16.to_be_bytes());
    let track: &[u8] = &[
        0x00, 0x90, 0x3C, 0x64, // note on
        0x60, 0x80, 0x3C, 0x40, // delta 96, note off
        0x00, 0xFF, 0x2F, 0x00, // end of track
    ];
    midi.extend_from_slice(b"MTrk");
    midi.extend_from_slice(&(track.len() as u32).to_be_bytes());
    midi.extend_from_slice(track);
    let dir = temp_game_dir(&[("tema.mid", midi)]);
    let mut m = new_machine();
    m.files.set_root(dir.clone());

    let create = |m: &mut emu_core::Machine, clsid: &[u8; 16], riid: &[u8; 16]| -> (u32, u32) {
        m.mem.write(SCRATCH, clsid).unwrap();
        m.mem.write(SCRATCH + 0x20, riid).unwrap();
        let hr = call(
            m,
            "ole32.dll",
            "CoCreateInstance",
            &[SCRATCH, 0, 1, SCRATCH + 0x20, SCRATCH + 0x40],
        );
        (hr, m.mem.read_u32(SCRATCH + 0x40).unwrap())
    };
    const IID_PERF8: [u8; 16] = [
        0x37, 0x41, 0x9C, 0x67, 0x2E, 0xC6, 0x47, 0x41, 0xB2, 0xB4, 0x9D, 0x56, 0x9A, 0xCB, 0x25,
        0x4C,
    ];
    const IID_LOADER8: [u8; 16] = [
        0x8C, 0xC0, 0xE7, 0x19, 0x44, 0x0A, 0x6A, 0x4E, 0xA1, 0x16, 0x59, 0x5A, 0x7C, 0xD5, 0xDE,
        0x8C,
    ];
    const IID_SEG8: [u8; 16] = [
        0x88, 0x44, 0x78, 0xC6, 0xA3, 0x41, 0x8F, 0x41, 0xAA, 0x15, 0xB3, 0x50, 0x93, 0xBA, 0x42,
        0xD4,
    ];
    let (hr, perf) = create(
        &mut m,
        &emu_core::dmusic::CLSID_DMUSIC_PERFORMANCE,
        &IID_PERF8,
    );
    assert_eq!(hr, 0);
    assert_ne!(perf, 0);
    let (hr, loader) = create(&mut m, &emu_core::dmusic::CLSID_DMUSIC_LOADER, &IID_LOADER8);
    assert_eq!(hr, 0);
    // PlaySegmentEx antes do InitAudio -> DMUS_E_NOT_INIT.
    let dm = |m: &mut emu_core::Machine, kind: &str, idx: usize, this: u32, args: [u32; 8]| {
        emu_core::dmusic::dispatch(m, kind, idx, this, &args).unwrap()
    };
    // InitAudio slot 44.
    assert_eq!(
        dm(&mut m, "IDirectMusicPerformance8", 44, perf, [0; 8]).0,
        0
    );
    // LoadObjectFromFile slot 14 do Loader8.
    m.mem
        .write(SCRATCH, &emu_core::dmusic::CLSID_DMUSIC_SEGMENT)
        .unwrap();
    m.mem.write(SCRATCH + 0x20, &IID_SEG8).unwrap();
    write_wide(&mut m, SCRATCH + 0x100, "tema.mid");
    let (hr, n) = dm(
        &mut m,
        "IDirectMusicLoader8",
        14,
        loader,
        [
            SCRATCH,
            SCRATCH + 0x20,
            SCRATCH + 0x100,
            SCRATCH + 0x200,
            0,
            0,
            0,
            0,
        ],
    );
    assert_eq!((hr, n), (0, 4));
    let seg = m.mem.read_u32(SCRATCH + 0x200).unwrap();
    assert_ne!(seg, 0);
    // GetLength (slot 3): 96 ticks MIDI @96 -> 768 ticks DMUS.
    let (hr, _) = dm(
        &mut m,
        "IDirectMusicSegment8",
        3,
        seg,
        [SCRATCH + 0x300, 0, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!(hr, 0);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x300).unwrap(), 768);
    // Download (slot 29) + PlaySegmentEx (slot 45, 9 args).
    assert_eq!(dm(&mut m, "IDirectMusicSegment8", 29, seg, [0; 8]).0, 0);
    let (hr, n) = dm(
        &mut m,
        "IDirectMusicPerformance8",
        45,
        perf,
        [seg, 0, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!((hr, n), (0, 9));
    // IsPlaying (slot 14): tocando; depois de 600 ms virtuais, acabou.
    assert_eq!(
        dm(
            &mut m,
            "IDirectMusicPerformance8",
            14,
            perf,
            [seg, 0, 0, 0, 0, 0, 0, 0]
        )
        .0,
        0
    );
    m.clock_micros += 600_000;
    assert_eq!(
        dm(
            &mut m,
            "IDirectMusicPerformance8",
            14,
            perf,
            [seg, 0, 0, 0, 0, 0, 0, 0]
        )
        .0,
        1 // S_FALSE
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn directshow_duracao_real() {
    // AVI mínimo com avih: 40 ms/frame × 50 frames = 2000 ms, 640x480.
    let mut avi = Vec::new();
    avi.extend_from_slice(b"RIFF");
    avi.extend_from_slice(&0u32.to_le_bytes());
    avi.extend_from_slice(b"AVI ");
    avi.extend_from_slice(b"LIST");
    avi.extend_from_slice(&4u32.to_le_bytes());
    avi.extend_from_slice(b"hdrl");
    avi.extend_from_slice(b"avih");
    avi.extend_from_slice(&56u32.to_le_bytes());
    let mut avih = [0u8; 56];
    avih[0..4].copy_from_slice(&40_000u32.to_le_bytes());
    avih[16..20].copy_from_slice(&50u32.to_le_bytes());
    avih[32..36].copy_from_slice(&640u32.to_le_bytes());
    avih[36..40].copy_from_slice(&480u32.to_le_bytes());
    avi.extend_from_slice(&avih);
    let dir = temp_game_dir(&[("intro.avi", avi)]);
    let mut m = new_machine();
    m.files.set_root(dir.clone());

    // FilterGraph via CoCreateInstance.
    const CLSID_FG: [u8; 16] = [
        0xB3, 0xEB, 0x36, 0xE4, 0x4F, 0x52, 0xCE, 0x11, 0x9F, 0x53, 0x00, 0x20, 0xAF, 0x0B, 0xA7,
        0x70,
    ];
    const IID_GB: [u8; 16] = [
        0xA9, 0x68, 0xA8, 0x56, 0xD4, 0x0A, 0xCE, 0x11, 0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7,
        0x70,
    ];
    const IID_MC: [u8; 16] = [
        0xB1, 0x68, 0xA8, 0x56, 0xD4, 0x0A, 0xCE, 0x11, 0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7,
        0x70,
    ];
    const IID_ME: [u8; 16] = [
        0xB6, 0x68, 0xA8, 0x56, 0xD4, 0x0A, 0xCE, 0x11, 0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7,
        0x70,
    ];
    const IID_MS: [u8; 16] = [
        0x80, 0x38, 0xB7, 0x36, 0xC8, 0xC2, 0xCF, 0x11, 0x8B, 0x46, 0x00, 0x80, 0x5F, 0x6C, 0xEF,
        0x60,
    ];
    m.mem.write(SCRATCH, &CLSID_FG).unwrap();
    m.mem.write(SCRATCH + 0x20, &IID_GB).unwrap();
    let hr = call(
        &mut m,
        "ole32.dll",
        "CoCreateInstance",
        &[SCRATCH, 0, 1, SCRATCH + 0x20, SCRATCH + 0x40],
    );
    assert_eq!(hr, 0);
    let graph = m.mem.read_u32(SCRATCH + 0x40).unwrap();
    let ds = |m: &mut emu_core::Machine, kind: &str, idx: usize, this: u32, args: [u32; 8]| {
        emu_core::directshow::dispatch(m, kind, idx, this, &args).unwrap()
    };
    // RenderFile slot 13.
    write_wide(&mut m, SCRATCH + 0x100, "intro.avi");
    assert_eq!(
        ds(
            &mut m,
            "IGraphBuilder",
            13,
            graph,
            [SCRATCH + 0x100, 0, 0, 0, 0, 0, 0, 0]
        )
        .0,
        0
    );
    // QI -> IMediaSeeking, GetDuration slot 10 = 2000 ms em REFERENCE_TIME.
    m.mem.write(SCRATCH, &IID_MS).unwrap();
    ds(
        &mut m,
        "IGraphBuilder",
        0,
        graph,
        [SCRATCH, SCRATCH + 0x50, 0, 0, 0, 0, 0, 0],
    );
    let seeking = m.mem.read_u32(SCRATCH + 0x50).unwrap();
    ds(
        &mut m,
        "IMediaSeeking",
        10,
        seeking,
        [SCRATCH + 0x300, 0, 0, 0, 0, 0, 0, 0],
    );
    let mut b = [0u8; 8];
    m.mem.read(SCRATCH + 0x300, &mut b).unwrap();
    assert_eq!(u64::from_le_bytes(b), 2000 * 10_000);
    // QI -> IMediaControl Run (slot 7), IMediaEvent WaitForCompletion
    // com timeout curto expira (E_ABORT), com infinito completa.
    m.mem.write(SCRATCH, &IID_MC).unwrap();
    ds(
        &mut m,
        "IGraphBuilder",
        0,
        graph,
        [SCRATCH, SCRATCH + 0x50, 0, 0, 0, 0, 0, 0],
    );
    let control = m.mem.read_u32(SCRATCH + 0x50).unwrap();
    assert_eq!(ds(&mut m, "IMediaControl", 7, control, [0; 8]).0, 0);
    m.mem.write(SCRATCH, &IID_ME).unwrap();
    ds(
        &mut m,
        "IGraphBuilder",
        0,
        graph,
        [SCRATCH, SCRATCH + 0x50, 0, 0, 0, 0, 0, 0],
    );
    let event = m.mem.read_u32(SCRATCH + 0x50).unwrap();
    let (hr, _) = ds(
        &mut m,
        "IMediaEvent",
        9,
        event,
        [100, SCRATCH + 0x300, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!(hr, 0x8000_4004); // E_ABORT: timeout de 100 ms < 2000 ms
    let (hr, _) = ds(
        &mut m,
        "IMediaEvent",
        9,
        event,
        [0xFFFF_FFFF, SCRATCH + 0x300, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!(hr, 0);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x300).unwrap(), 1); // EC_COMPLETE
    let _ = std::fs::remove_dir_all(&dir);
}
#[rustfmt::skip]
const DDRAW_ESPERADO: &[(&str, &[(&str, u32)])] = &[
    ("IDirectDraw", &[("QueryInterface", 2), ("AddRef", 0), ("Release", 0), ("Compact", 0), ("CreateClipper", 3), ("CreatePalette", 4), ("CreateSurface", 3), ("DuplicateSurface", 2), ("EnumDisplayModes", 4), ("EnumSurfaces", 4), ("FlipToGDISurface", 0), ("GetCaps", 2), ("GetDisplayMode", 1), ("GetFourCCCodes", 2), ("GetGDISurface", 1), ("GetMonitorFrequency", 1), ("GetScanLine", 1), ("GetVerticalBlankStatus", 1), ("Initialize", 1), ("RestoreDisplayMode", 0), ("SetCooperativeLevel", 2), ("SetDisplayMode", 3), ("WaitForVerticalBlank", 2)]),
    ("IDirectDraw2", &[("QueryInterface", 2), ("AddRef", 0), ("Release", 0), ("Compact", 0), ("CreateClipper", 3), ("CreatePalette", 4), ("CreateSurface", 3), ("DuplicateSurface", 2), ("EnumDisplayModes", 4), ("EnumSurfaces", 4), ("FlipToGDISurface", 0), ("GetCaps", 2), ("GetDisplayMode", 1), ("GetFourCCCodes", 2), ("GetGDISurface", 1), ("GetMonitorFrequency", 1), ("GetScanLine", 1), ("GetVerticalBlankStatus", 1), ("Initialize", 1), ("RestoreDisplayMode", 0), ("SetCooperativeLevel", 2), ("SetDisplayMode", 5), ("WaitForVerticalBlank", 2), ("GetAvailableVidMem", 3)]),
    ("IDirectDraw3", &[("QueryInterface", 2), ("AddRef", 0), ("Release", 0), ("Compact", 0), ("CreateClipper", 3), ("CreatePalette", 4), ("CreateSurface", 3), ("DuplicateSurface", 2), ("EnumDisplayModes", 4), ("EnumSurfaces", 4), ("FlipToGDISurface", 0), ("GetCaps", 2), ("GetDisplayMode", 1), ("GetFourCCCodes", 2), ("GetGDISurface", 1), ("GetMonitorFrequency", 1), ("GetScanLine", 1), ("GetVerticalBlankStatus", 1), ("Initialize", 1), ("RestoreDisplayMode", 0), ("SetCooperativeLevel", 2), ("SetDisplayMode", 5), ("WaitForVerticalBlank", 2), ("GetAvailableVidMem", 3), ("GetSurfaceFromDC", 2)]),
    ("IDirectDraw4", &[("QueryInterface", 2), ("AddRef", 0), ("Release", 0), ("Compact", 0), ("CreateClipper", 3), ("CreatePalette", 4), ("CreateSurface", 3), ("DuplicateSurface", 2), ("EnumDisplayModes", 4), ("EnumSurfaces", 4), ("FlipToGDISurface", 0), ("GetCaps", 2), ("GetDisplayMode", 1), ("GetFourCCCodes", 2), ("GetGDISurface", 1), ("GetMonitorFrequency", 1), ("GetScanLine", 1), ("GetVerticalBlankStatus", 1), ("Initialize", 1), ("RestoreDisplayMode", 0), ("SetCooperativeLevel", 2), ("SetDisplayMode", 5), ("WaitForVerticalBlank", 2), ("GetAvailableVidMem", 3), ("GetSurfaceFromDC", 2), ("RestoreAllSurfaces", 0), ("TestCooperativeLevel", 0), ("GetDeviceIdentifier", 2)]),
    ("IDirectDraw7", &[("QueryInterface", 2), ("AddRef", 0), ("Release", 0), ("Compact", 0), ("CreateClipper", 3), ("CreatePalette", 4), ("CreateSurface", 3), ("DuplicateSurface", 2), ("EnumDisplayModes", 4), ("EnumSurfaces", 4), ("FlipToGDISurface", 0), ("GetCaps", 2), ("GetDisplayMode", 1), ("GetFourCCCodes", 2), ("GetGDISurface", 1), ("GetMonitorFrequency", 1), ("GetScanLine", 1), ("GetVerticalBlankStatus", 1), ("Initialize", 1), ("RestoreDisplayMode", 0), ("SetCooperativeLevel", 2), ("SetDisplayMode", 5), ("WaitForVerticalBlank", 2), ("GetAvailableVidMem", 3), ("GetSurfaceFromDC", 2), ("RestoreAllSurfaces", 0), ("TestCooperativeLevel", 0), ("GetDeviceIdentifier", 2), ("StartModeTest", 3), ("EvaluateMode", 2)]),
    ("IDirectDrawSurface7", &[("QueryInterface", 2), ("AddRef", 0), ("Release", 0), ("AddAttachedSurface", 1), ("AddOverlayDirtyRect", 1), ("Blt", 5), ("BltBatch", 3), ("BltFast", 5), ("DeleteAttachedSurface", 2), ("EnumAttachedSurfaces", 2), ("EnumOverlayZOrders", 3), ("Flip", 2), ("GetAttachedSurface", 2), ("GetBltStatus", 1), ("GetCaps", 1), ("GetClipper", 1), ("GetColorKey", 2), ("GetDC", 1), ("GetFlipStatus", 1), ("GetOverlayPosition", 2), ("GetPalette", 1), ("GetPixelFormat", 1), ("GetSurfaceDesc", 1), ("Initialize", 2), ("IsLost", 0), ("Lock", 4), ("ReleaseDC", 1), ("Restore", 0), ("SetClipper", 1), ("SetColorKey", 2), ("SetOverlayPosition", 2), ("SetPalette", 1), ("Unlock", 1), ("UpdateOverlay", 5), ("UpdateOverlayDisplay", 1), ("UpdateOverlayZOrder", 2), ("GetDDInterface", 1), ("PageLock", 1), ("PageUnlock", 1), ("SetSurfaceDesc", 2), ("SetPrivateData", 4), ("GetPrivateData", 3), ("FreePrivateData", 1), ("GetUniquenessValue", 1), ("ChangeUniquenessValue", 0), ("SetPriority", 1), ("GetPriority", 1), ("SetLOD", 1), ("GetLOD", 1)]),
    ("IDirectDrawClipper", &[("QueryInterface", 2), ("AddRef", 0), ("Release", 0), ("GetClipList", 3), ("GetHWnd", 1), ("Initialize", 2), ("IsClipListChanged", 1), ("SetClipList", 2), ("SetHWnd", 2)]),
    ("IDirectDrawPalette", &[("QueryInterface", 2), ("AddRef", 0), ("Release", 0), ("GetCaps", 1), ("GetEntries", 4), ("Initialize", 3), ("SetEntries", 4)]),
];
#[rustfmt::skip]
const DMUSIC_ESPERADO: &[(&str, &[(&str, u32)])] = &[
    ("IDirectMusicPerformance8", &[("QueryInterface", 2), ("AddRef", 0), ("Release", 0), ("Init", 3), ("PlaySegment", 5), ("Stop", 4), ("GetSegmentState", 2), ("SetPrepareTime", 1), ("GetPrepareTime", 1), ("SetBumperLength", 1), ("GetBumperLength", 1), ("SendPMsg", 1), ("MusicToReferenceTime", 2), ("ReferenceToMusicTime", 3), ("IsPlaying", 2), ("GetTime", 2), ("AllocPMsg", 2), ("FreePMsg", 1), ("GetGraph", 1), ("SetGraph", 1), ("SetNotificationHandle", 3), ("GetNotificationPMsg", 1), ("AddNotificationType", 1), ("RemoveNotificationType", 1), ("AddPort", 1), ("RemovePort", 1), ("AssignPChannelBlock", 3), ("AssignPChannel", 4), ("PChannelInfo", 4), ("DownloadInstrument", 8), ("Invalidate", 2), ("GetParam", 6), ("SetParam", 5), ("GetGlobalParam", 3), ("SetGlobalParam", 3), ("GetLatencyTime", 1), ("GetQueueTime", 1), ("AdjustTime", 2), ("CloseDown", 0), ("GetResolvedTime", 4), ("MIDIToMusic", 5), ("MusicToMIDI", 5), ("TimeToRhythm", 6), ("RhythmToTime", 6), ("InitAudio", 7), ("PlaySegmentEx", 9), ("StopEx", 4), ("ClonePMsg", 2), ("CreateAudioPath", 3), ("CreateStandardAudioPath", 4), ("SetDefaultAudioPath", 1), ("GetDefaultAudioPath", 1), ("GetParamEx", 7)]),
    ("IDirectMusicLoader8", &[("QueryInterface", 2), ("AddRef", 0), ("Release", 0), ("GetObject", 3), ("SetObject", 1), ("SetSearchDirectory", 3), ("ScanDirectory", 3), ("CacheObject", 1), ("ReleaseObject", 1), ("ClearCache", 1), ("EnableCache", 2), ("EnumObject", 3), ("CollectGarbage", 0), ("ReleaseObjectByUnknown", 1), ("LoadObjectFromFile", 4)]),
    ("IDirectMusicSegment8", &[("QueryInterface", 2), ("AddRef", 0), ("Release", 0), ("GetLength", 1), ("SetLength", 1), ("GetRepeats", 1), ("SetRepeats", 1), ("GetDefaultResolution", 1), ("SetDefaultResolution", 1), ("GetTrack", 4), ("GetTrackGroup", 2), ("InsertTrack", 2), ("RemoveTrack", 1), ("InitPlay", 3), ("GetGraph", 1), ("SetGraph", 1), ("AddNotificationType", 1), ("RemoveNotificationType", 1), ("GetParam", 6), ("SetParam", 5), ("Clone", 3), ("SetStartPoint", 1), ("GetStartPoint", 1), ("SetLoopPoints", 2), ("GetLoopPoints", 2), ("SetPChannelsUsed", 2), ("SetTrackConfig", 5), ("GetAudioPathConfig", 1), ("Compose", 4), ("Download", 1), ("Unload", 1)]),
    ("IDirectMusicAudioPath", &[("QueryInterface", 2), ("AddRef", 0), ("Release", 0), ("GetObjectInPath", 7), ("Activate", 1), ("SetVolume", 2), ("ConvertPChannel", 2)]),
];

// ------------------------------------------------------------------
// Rodada 2 da Fase 6 (crítico 7,8/10): aridades stdcall completas
// conferidas contra os headers mingw-w64, IDs MCI reais, pausa
// waveOut sem vazar amostras, seek/espera DirectShow e volume.
// ------------------------------------------------------------------

/// Valores esperados extraídos dos headers mingw-w64 instalados
/// (`ddraw.h`): macros C `IDirectDraw*_Metodo(p, ...)` — nome e nº
/// de args sem o `this`, slot a slot.
#[test]
fn ddraw_aridades_todos_os_slots() {
    let mut m = new_machine();
    for (kind, esperado) in DDRAW_ESPERADO {
        let (nomes, nargs) = emu_core::ddraw::table_for_kind(kind).unwrap();
        assert_eq!(nomes.len(), esperado.len(), "{kind}: nº de slots");
        assert_eq!(nargs.len(), esperado.len(), "{kind}: tabela de aridades");
        for (i, (nome, n)) in esperado.iter().enumerate() {
            assert_eq!(nomes[i], *nome, "{kind} slot {i}: nome");
            assert_eq!(nargs[i], *n, "{kind}::{nome}: aridade");
            assert_eq!(
                emu_core::ddraw::method_nargs(kind, i),
                Some(*n),
                "{kind}::{nome}: method_nargs"
            );
            // O dispatch devolve a mesma aridade p/ limpar a pilha,
            // implementado ou E_NOTIMPL (this=0/args=0: caminhos
            // guardados devolvem erro, mas a aridade é a do slot).
            let (_, limpa) = emu_core::ddraw::dispatch(&mut m, kind, i, 0, &[0; 8]).unwrap();
            assert_eq!(limpa, *n, "{kind}::{nome}: dispatch limpa {n}");
        }
    }
    // Os bloqueadores nomeados pelo crítico:
    assert_eq!(emu_core::ddraw::method_nargs("IDirectDraw7", 14), Some(1)); // GetGDISurface
    assert_eq!(
        emu_core::ddraw::method_nargs("IDirectDrawSurface7", 11),
        Some(2)
    ); // Flip
    assert_eq!(emu_core::ddraw::method_nargs("IDirectDraw", 21), Some(3)); // SetDisplayMode v1
    assert_eq!(emu_core::ddraw::method_nargs("IDirectDraw2", 21), Some(5)); // v2+
    assert_eq!(emu_core::ddraw::method_nargs("IDirectDraw", 22), Some(2)); // WaitForVerticalBlank
}

/// Idem para `dmusici.h`, com o ajuste dos parâmetros de 64 bits
/// (`REFERENCE_TIME`/`__int64` = 2 slots): Stop=4,
/// ReferenceToMusicTime=3, PlaySegment=5, PlaySegmentEx=9,
/// StopEx=4, SetNotificationHandle=3, AdjustTime=2,
/// GetResolvedTime=4.
#[test]
fn dmusic_aridades_todos_os_slots() {
    let mut m = new_machine();
    for (kind, esperado) in DMUSIC_ESPERADO {
        let (nomes, nargs) = emu_core::dmusic::table_for_kind(kind).unwrap();
        assert_eq!(nomes.len(), esperado.len(), "{kind}: nº de slots");
        assert_eq!(nargs.len(), esperado.len(), "{kind}: tabela de aridades");
        for (i, (nome, n)) in esperado.iter().enumerate() {
            assert_eq!(nomes[i], *nome, "{kind} slot {i}: nome");
            assert_eq!(nargs[i], *n, "{kind}::{nome}: aridade");
            assert_eq!(
                emu_core::dmusic::method_nargs(kind, i),
                Some(*n),
                "{kind}::{nome}: method_nargs"
            );
            let (_, limpa) = emu_core::dmusic::dispatch(&mut m, kind, i, 0, &[0; 8]).unwrap();
            assert_eq!(limpa, *n, "{kind}::{nome}: dispatch limpa {n}");
        }
    }
    assert_eq!(
        emu_core::dmusic::method_nargs("IDirectMusicPerformance8", 5),
        Some(4)
    ); // Stop
    assert_eq!(
        emu_core::dmusic::method_nargs("IDirectMusicPerformance8", 13),
        Some(3)
    ); // ReferenceToMusicTime
}

#[test]
fn mci_devtype_ids_e_mode_reais() {
    // mciapi.h: MCI_DEVTYPE_CD_AUDIO=516, WAVEFORM_AUDIO=522,
    // SEQUENCER=523; MCI_MODE_STOP=525, PLAY=526, PAUSE=529.
    let dir = temp_game_dir(&[("musica.wav", make_wav(2000))]);
    let mut m = new_machine();
    m.files.set_root(dir.clone());
    // MCI_OPEN_PARMS em SCRATCH+0x200: callback, wDeviceID,
    // lpstrDeviceType, lpstrElementName, lpstrAlias.
    let open_id = |m: &mut emu_core::Machine, devtype: u32, element: &str| -> (u32, u32) {
        write_cstr(m, SCRATCH + 0x300, element);
        for (off, v) in [(0, 0), (4, 0), (8, devtype), (12, SCRATCH + 0x300), (16, 0)] {
            m.mem.write_u32(SCRATCH + 0x200 + off, v).unwrap();
        }
        // MCI_OPEN=0x803, MCI_OPEN_TYPE_ID=0x1000 | MCI_OPEN_ELEMENT=0x200.
        let code = call(
            m,
            "winmm.dll",
            "mciSendCommandA",
            &[0, 0x803, 0x1200, SCRATCH + 0x200],
        );
        (code, m.mem.read_u32(SCRATCH + 0x204).unwrap())
    };
    let (code, wave_id) = open_id(&mut m, 522, "musica.wav");
    assert_eq!(code, 0, "MCI_DEVTYPE_WAVEFORM_AUDIO=522 abre waveaudio");
    assert_ne!(wave_id, 0);
    let (code, seq_id) = open_id(&mut m, 523, "");
    assert_eq!(code, 0, "MCI_DEVTYPE_SEQUENCER=523 abre sequencer");
    let (code, cd_id) = open_id(&mut m, 516, "");
    assert_eq!(code, 0, "MCI_DEVTYPE_CD_AUDIO=516 abre cdaudio");
    // Status mode (MCI_STATUS=0x814, item MCI_STATUS_MODE=4).
    let mode = |m: &mut emu_core::Machine, id: u32| -> u32 {
        m.mem.write_u32(SCRATCH + 0x200, 0).unwrap();
        m.mem.write_u32(SCRATCH + 0x204, 0).unwrap();
        m.mem.write_u32(SCRATCH + 0x208, 4).unwrap();
        m.mem.write_u32(SCRATCH + 0x20C, 0).unwrap();
        assert_eq!(
            call(
                m,
                "winmm.dll",
                "mciSendCommandA",
                &[id, 0x814, 0x100, SCRATCH + 0x200]
            ),
            0
        );
        m.mem.read_u32(SCRATCH + 0x204).unwrap()
    };
    assert_eq!(mode(&mut m, wave_id), 525, "MCI_MODE_STOP");
    assert_eq!(
        call(
            &mut m,
            "winmm.dll",
            "mciSendCommandA",
            &[wave_id, 0x806, 0, 0]
        ),
        0
    ); // MCI_PLAY
    assert_eq!(mode(&mut m, wave_id), 526, "MCI_MODE_PLAY");
    assert_eq!(
        call(
            &mut m,
            "winmm.dll",
            "mciSendCommandA",
            &[wave_id, 0x809, 0, 0]
        ),
        0
    ); // MCI_PAUSE
    assert_eq!(mode(&mut m, wave_id), 529, "MCI_MODE_PAUSE");
    for id in [wave_id, seq_id, cd_id] {
        assert_eq!(
            call(&mut m, "winmm.dll", "mciSendCommandA", &[id, 0x804, 0, 0]),
            0
        ); // MCI_CLOSE
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn waveout_pause_nao_vaza_amostras() {
    let mut m = new_machine();
    let mut fmt = [0u8; 18];
    fmt[0..2].copy_from_slice(&1u16.to_le_bytes());
    fmt[2..4].copy_from_slice(&1u16.to_le_bytes());
    fmt[4..8].copy_from_slice(&8000u32.to_le_bytes());
    fmt[8..12].copy_from_slice(&16000u32.to_le_bytes());
    fmt[12..14].copy_from_slice(&2u16.to_le_bytes());
    fmt[14..16].copy_from_slice(&16u16.to_le_bytes());
    m.mem.write(SCRATCH, &fmt).unwrap();
    assert_eq!(
        call(
            &mut m,
            "winmm.dll",
            "waveOutOpen",
            &[SCRATCH + 0x100, 0xFFFF_FFFF, SCRATCH, 0, 0, 0]
        ),
        0
    );
    let hwo = m.mem.read_u32(SCRATCH + 0x100).unwrap();
    // Dois WAVEHDRs de 1 s (16000 bytes @8000 Hz mono 16-bit).
    for hdr in [SCRATCH + 0x200, SCRATCH + 0x240] {
        m.mem.write_u32(hdr, SCRATCH + 0x1000).unwrap();
        m.mem.write_u32(hdr + 4, 16000).unwrap();
        assert_eq!(
            call(&mut m, "winmm.dll", "waveOutPrepareHeader", &[hwo, hdr, 32]),
            0
        );
    }
    assert_eq!(
        call(
            &mut m,
            "winmm.dll",
            "waveOutWrite",
            &[hwo, SCRATCH + 0x200, 32]
        ),
        0
    );
    // Pausa imediata: nada pode ser liberado ao mixer nem concluído,
    // mesmo com o relógio virtual andando 2 s.
    assert_eq!(call(&mut m, "winmm.dll", "waveOutPause", &[hwo]), 0);
    // Write durante a pausa também fica retido.
    assert_eq!(
        call(
            &mut m,
            "winmm.dll",
            "waveOutWrite",
            &[hwo, SCRATCH + 0x240, 32]
        ),
        0
    );
    m.clock_micros += 2_000_000;
    emu_core::winmm_audio::poll(&mut m);
    assert_eq!(m.winmm.wave[0].pending.len(), 2);
    assert_eq!(m.winmm.wave[0].pending[0].released_frames, 0);
    assert_eq!(m.winmm.wave[0].pending[1].released_frames, 0);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x210).unwrap() & 0x1, 0); // sem WHDR_DONE
                                                                   // Posição congelada na pausa.
    m.mem.write_u32(SCRATCH + 0x400, 1).unwrap();
    call(
        &mut m,
        "winmm.dll",
        "waveOutGetPosition",
        &[hwo, SCRATCH + 0x400, 8],
    );
    assert_eq!(m.mem.read_u32(SCRATCH + 0x404).unwrap(), 0);
    // Restart: 500 ms depois, ~metade do 1º buffer liberada.
    assert_eq!(call(&mut m, "winmm.dll", "waveOutRestart", &[hwo]), 0);
    m.clock_micros += 500_000;
    emu_core::winmm_audio::poll(&mut m);
    let released = m.winmm.wave[0].pending[0].released_frames;
    assert!(
        (3000..=5000).contains(&released),
        "frames liberados após restart+500ms: {released}"
    );
    assert_eq!(m.winmm.wave[0].pending[1].released_frames, 0);
    // Mais 2 s: os dois buffers concluem.
    m.clock_micros += 2_000_000;
    emu_core::winmm_audio::poll(&mut m);
    assert!(m.winmm.wave[0].pending.is_empty());
    assert_eq!(m.mem.read_u32(SCRATCH + 0x210).unwrap() & 0x1, 0x1);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x250).unwrap() & 0x1, 0x1);
}

#[test]
fn volume_drive_inexistente_e_raiz_sem_dois_pontos() {
    let mut m = new_machine();
    let vol = |m: &mut emu_core::Machine, root: &str| -> u32 {
        write_cstr(m, SCRATCH, root);
        call(
            m,
            "kernel32.dll",
            "GetVolumeInformationA",
            &[SCRATCH, SCRATCH + 0x100, 64, 0, 0, 0, SCRATCH + 0x300, 64],
        )
    };
    assert_eq!(vol(&mut m, "C:\\"), 1);
    assert_eq!(vol(&mut m, "D:\\"), 1);
    // Drive que não existe (GetLogicalDrives só anuncia C:/D:).
    assert_eq!(vol(&mut m, "Z:\\"), 0);
    assert_eq!(vol(&mut m, "E:\\"), 0);
    // Raiz sem ':' / sem barra final / com subpasta: inválida.
    assert_eq!(vol(&mut m, "D"), 0);
    assert_eq!(vol(&mut m, "D:"), 0);
    assert_eq!(vol(&mut m, "D\\"), 0);
    assert_eq!(vol(&mut m, "D:\\pasta"), 0);
    // NULL = drive corrente, continua válido.
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "GetVolumeInformationA",
            &[0, SCRATCH + 0x100, 64, 0, 0, 0, 0, 0]
        ),
        1
    );
}

#[test]
fn directshow_setpositions_clamp_relativo_e_wait_pausado() {
    let mut m = new_machine();
    m.dshow.duration_ms = 2000;
    m.dshow.base_ms = 500;
    m.dshow.state = 1; // State_Paused
    let ds = |m: &mut emu_core::Machine, kind: &str, idx: usize, args: [u32; 8]| {
        emu_core::directshow::dispatch(m, kind, idx, 0, &args).unwrap()
    };
    let pos_ms = |m: &mut emu_core::Machine| -> u64 {
        ds(
            m,
            "IMediaSeeking",
            12,
            [SCRATCH + 0x300, 0, 0, 0, 0, 0, 0, 0],
        );
        let mut b = [0u8; 8];
        m.mem.read(SCRATCH + 0x300, &mut b).unwrap();
        u64::from_le_bytes(b) / 10_000
    };
    let seek = |m: &mut emu_core::Machine, ms: i64, flags: u32| {
        m.mem
            .write(SCRATCH + 0x200, &(ms * 10_000).to_le_bytes())
            .unwrap();
        // SetPositions slot 14: (pCurrent, dwCurrentFlags, pStop, dwStopFlags)
        ds(
            m,
            "IMediaSeeking",
            14,
            [SCRATCH + 0x200, flags, 0, 0, 0, 0, 0, 0],
        );
    };
    // Absoluto além do fim: clamp na duração.
    seek(&mut m, 5000, 1);
    assert_eq!(pos_ms(&mut m), 2000);
    // Relativo para trás a partir do fim.
    seek(&mut m, -500, 2);
    assert_eq!(pos_ms(&mut m), 1500);
    // Relativo além do fim: clamp.
    seek(&mut m, 10_000, 2);
    assert_eq!(pos_ms(&mut m), 2000);
    // Relativo antes do início: clamp em 0.
    seek(&mut m, -10_000, 2);
    assert_eq!(pos_ms(&mut m), 0);
    // Absoluto normal + NoPositioning não move.
    seek(&mut m, 100, 1);
    assert_eq!(pos_ms(&mut m), 100);
    seek(&mut m, 999, 0);
    assert_eq!(pos_ms(&mut m), 100);
    // WaitForCompletion pausado com timeout finito: consome o
    // timeout no relógio virtual e devolve E_ABORT.
    let antes = m.clock_micros;
    let (hr, _) = ds(
        &mut m,
        "IMediaEvent",
        9,
        [300, SCRATCH + 0x300, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!(hr, 0x8000_4004); // E_ABORT
    assert!(
        m.clock_micros >= antes + 300_000,
        "espera pausada avançou {} µs",
        m.clock_micros - antes
    );
    assert_eq!(pos_ms(&mut m), 100, "posição não anda pausado");
}

/// Logos do Antz no celular (2026-12-18): vídeo DirectShow sem
/// decoder segurava o guest pela duração real no relógio de parede
/// (32,8 s de tela branca). No modo parede o AVI completa ao rodar;
/// WAV audível e modo determinístico mantêm a duração real.
#[test]
fn directshow_video_parede_completa_na_hora_wav_e_virtual_nao() {
    // AVI mínimo: 40 ms/frame × 50 = 2000 ms, 640x480.
    let mut avi = Vec::new();
    avi.extend_from_slice(b"RIFF");
    avi.extend_from_slice(&0u32.to_le_bytes());
    avi.extend_from_slice(b"AVI ");
    avi.extend_from_slice(b"LIST");
    avi.extend_from_slice(&4u32.to_le_bytes());
    avi.extend_from_slice(b"hdrl");
    avi.extend_from_slice(b"avih");
    avi.extend_from_slice(&56u32.to_le_bytes());
    let mut avih = [0u8; 56];
    avih[0..4].copy_from_slice(&40_000u32.to_le_bytes());
    avih[16..20].copy_from_slice(&50u32.to_le_bytes());
    avih[32..36].copy_from_slice(&640u32.to_le_bytes());
    avih[36..40].copy_from_slice(&480u32.to_le_bytes());
    avi.extend_from_slice(&avih);
    let dir = temp_game_dir(&[("intro.avi", avi), ("som.wav", make_wav(2000))]);

    let ds = |m: &mut emu_core::Machine, kind: &str, idx: usize, args: [u32; 8]| {
        emu_core::directshow::dispatch(m, kind, idx, 0, &args)
            .unwrap()
            .0
    };
    let render = |m: &mut emu_core::Machine, name: &str| {
        write_wide(m, SCRATCH + 0x100, name);
        assert_eq!(
            ds(
                m,
                "IGraphBuilder",
                13,
                [SCRATCH + 0x100, 0, 0, 0, 0, 0, 0, 0]
            ),
            0
        );
    };
    let get_event = |m: &mut emu_core::Machine| {
        ds(
            m,
            "IMediaEvent",
            8,
            [
                SCRATCH + 0x300,
                SCRATCH + 0x304,
                SCRATCH + 0x308,
                0,
                0,
                0,
                0,
                0,
            ],
        )
    };

    // Parede + AVI: Run -> GetEvent já entrega EC_COMPLETE, sem
    // esperar os 2000 ms; a duração continua real p/ GetDuration.
    let mut m = new_machine();
    m.files.set_root(dir.clone());
    m.set_wallclock(true);
    render(&mut m, "intro.avi");
    assert!(m.dshow.has_video && m.dshow.instant_complete);
    assert_eq!(m.dshow.duration_ms, 2000);
    assert_eq!(get_event(&mut m), 0x8000_4004, "antes do Run não completa");
    let t0 = std::time::Instant::now();
    assert_eq!(ds(&mut m, "IMediaControl", 7, [0; 8]), 0); // Run
    assert_eq!(get_event(&mut m), 0, "EC_COMPLETE imediato ao rodar");
    assert_eq!(m.mem.read_u32(SCRATCH + 0x300).unwrap(), 1);
    assert!(t0.elapsed().as_millis() < 500, "não esperou a duração");
    // WaitForCompletion também não dorme a duração.
    let t0 = std::time::Instant::now();
    assert_eq!(
        ds(
            &mut m,
            "IMediaEvent",
            9,
            [0xFFFF_FFFF, SCRATCH + 0x300, 0, 0, 0, 0, 0, 0]
        ),
        0
    );
    assert!(t0.elapsed().as_millis() < 500);

    // Parede + WAV: áudio audível mantém a duração real.
    render(&mut m, "som.wav");
    assert!(!m.dshow.has_video && !m.dshow.instant_complete);
    assert_eq!(ds(&mut m, "IMediaControl", 7, [0; 8]), 0);
    assert_eq!(get_event(&mut m), 0x8000_4004, "WAV não completa na hora");

    // Determinístico + AVI: duração real (controles exatos intactos).
    let mut m = new_machine();
    m.files.set_root(dir.clone());
    render(&mut m, "intro.avi");
    assert!(m.dshow.has_video && !m.dshow.instant_complete);
    assert_eq!(ds(&mut m, "IMediaControl", 7, [0; 8]), 0);
    assert_eq!(get_event(&mut m), 0x8000_4004, "virtual espera a duração");
    let _ = std::fs::remove_dir_all(&dir);
}

/// AVI com streams declarados (`strh`): `streams` = (tipo, scale,
/// rate, length). `avih` 40 ms/frame × 50 = 2000 ms, 640x480.
fn make_avi(streams: &[(&[u8; 4], u32, u32, u32)]) -> Vec<u8> {
    let mut hdrl = Vec::new();
    hdrl.extend_from_slice(b"hdrl");
    hdrl.extend_from_slice(b"avih");
    hdrl.extend_from_slice(&56u32.to_le_bytes());
    let mut avih = [0u8; 56];
    avih[0..4].copy_from_slice(&40_000u32.to_le_bytes());
    avih[16..20].copy_from_slice(&50u32.to_le_bytes());
    avih[32..36].copy_from_slice(&640u32.to_le_bytes());
    avih[36..40].copy_from_slice(&480u32.to_le_bytes());
    hdrl.extend_from_slice(&avih);
    for (kind, scale, rate, length) in streams {
        let mut strl = Vec::new();
        strl.extend_from_slice(b"strl");
        strl.extend_from_slice(b"strh");
        strl.extend_from_slice(&56u32.to_le_bytes());
        let mut strh = [0u8; 56];
        strh[0..4].copy_from_slice(*kind);
        strh[20..24].copy_from_slice(&scale.to_le_bytes());
        strh[24..28].copy_from_slice(&rate.to_le_bytes());
        strh[32..36].copy_from_slice(&length.to_le_bytes());
        strl.extend_from_slice(&strh);
        hdrl.extend_from_slice(b"LIST");
        hdrl.extend_from_slice(&(strl.len() as u32).to_le_bytes());
        hdrl.extend_from_slice(&strl);
    }
    let mut avi = Vec::new();
    avi.extend_from_slice(b"RIFF");
    avi.extend_from_slice(&0u32.to_le_bytes());
    avi.extend_from_slice(b"AVI ");
    avi.extend_from_slice(b"LIST");
    avi.extend_from_slice(&(hdrl.len() as u32).to_le_bytes());
    avi.extend_from_slice(&hdrl);
    avi
}

/// Crítico rodada 1, bônus: AVI só-áudio contava has_video=true e
/// completava na hora na parede. Stream `auds` sem `vids` mantém a
/// duração real (áudio audível, como WAV); com `vids` segue
/// instantâneo.
#[test]
fn directshow_avi_so_audio_nao_completa_na_hora() {
    let audio = make_avi(&[(b"auds", 1, 8000, 16_000)]); // 2000 ms de áudio
    let video = make_avi(&[(b"vids", 1, 25, 50), (b"auds", 1, 8000, 16_000)]);
    let dir = temp_game_dir(&[("soaudio.avi", audio), ("comvideo.avi", video)]);
    let ds = |m: &mut emu_core::Machine, kind: &str, idx: usize, args: [u32; 8]| {
        emu_core::directshow::dispatch(m, kind, idx, 0, &args)
            .unwrap()
            .0
    };
    let render = |m: &mut emu_core::Machine, name: &str| {
        write_wide(m, SCRATCH + 0x100, name);
        assert_eq!(
            ds(
                m,
                "IGraphBuilder",
                13,
                [SCRATCH + 0x100, 0, 0, 0, 0, 0, 0, 0]
            ),
            0
        );
    };
    let mut m = new_machine();
    m.files.set_root(dir.clone());
    m.set_wallclock(true);
    render(&mut m, "soaudio.avi");
    assert!(!m.dshow.has_video, "auds sem vids não é vídeo");
    assert!(!m.dshow.instant_complete);
    assert_eq!(m.dshow.duration_ms, 2000, "duração do stream auds");
    assert_eq!((m.dshow.width, m.dshow.height), (0, 0));
    assert_eq!(ds(&mut m, "IMediaControl", 7, [0; 8]), 0); // Run
    assert_eq!(
        ds(
            &mut m,
            "IMediaEvent",
            8,
            [
                SCRATCH + 0x300,
                SCRATCH + 0x304,
                SCRATCH + 0x308,
                0,
                0,
                0,
                0,
                0
            ]
        ),
        0x8000_4004,
        "AVI só-áudio não completa na hora"
    );
    render(&mut m, "comvideo.avi");
    assert!(m.dshow.has_video && m.dshow.instant_complete);
    assert_eq!(m.dshow.duration_ms, 2000);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Crítico rodada 1 (3b): WaitForCompletion de WAV na parede devolvia
/// E_ABORT após ~250 ms (teto de uma fatia de advance_clock) mesmo
/// com timeout infinito. Agora repete em fatias até completar;
/// timeout finito continua expirando no prazo.
#[test]
fn directshow_wait_parede_wav_infinito_completa_finito_expira() {
    let dir = temp_game_dir(&[("curto.wav", make_wav(700)), ("longo.wav", make_wav(2000))]);
    let ds = |m: &mut emu_core::Machine, kind: &str, idx: usize, args: [u32; 8]| {
        emu_core::directshow::dispatch(m, kind, idx, 0, &args)
            .unwrap()
            .0
    };
    let render_run = |m: &mut emu_core::Machine, name: &str| {
        write_wide(m, SCRATCH + 0x100, name);
        assert_eq!(
            ds(
                m,
                "IGraphBuilder",
                13,
                [SCRATCH + 0x100, 0, 0, 0, 0, 0, 0, 0]
            ),
            0
        );
        assert_eq!(ds(m, "IMediaControl", 7, [0; 8]), 0); // Run
    };
    let mut m = new_machine();
    m.files.set_root(dir.clone());
    m.set_wallclock(true);
    // Infinito: espera os 700 ms reais e completa (não E_ABORT a 250).
    render_run(&mut m, "curto.wav");
    let t0 = std::time::Instant::now();
    assert_eq!(
        ds(
            &mut m,
            "IMediaEvent",
            9,
            [0xFFFF_FFFF, SCRATCH + 0x300, 0, 0, 0, 0, 0, 0]
        ),
        0,
        "timeout infinito completa, nunca E_ABORT prematuro"
    );
    assert_eq!(m.mem.read_u32(SCRATCH + 0x300).unwrap(), 1); // EC_COMPLETE
    let elapsed = t0.elapsed().as_millis();
    assert!(
        (600..3000).contains(&elapsed),
        "esperou a duração real: {elapsed} ms"
    );
    // Finito curto: expira no prazo com E_ABORT.
    render_run(&mut m, "longo.wav");
    let t0 = std::time::Instant::now();
    assert_eq!(
        ds(
            &mut m,
            "IMediaEvent",
            9,
            [100, SCRATCH + 0x300, 0, 0, 0, 0, 0, 0]
        ),
        0x8000_4004
    );
    let elapsed = t0.elapsed().as_millis();
    assert!(
        (80..600).contains(&elapsed),
        "timeout finito expirou no prazo: {elapsed} ms"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Crítico rodada 1 (3a+3c): SetPositions com ReturnTime devolve a
/// posição observável (igual a GetCurrentPosition) mesmo com
/// instant_complete; e o diag de EC_COMPLETE não repete a cada
/// WaitForCompletion (dedup por event_delivered).
#[test]
fn directshow_returntime_consistente_e_diag_complete_dedup() {
    let dir = temp_game_dir(&[
        ("logo.avi", make_avi(&[(b"vids", 1, 25, 50)])),
        ("dedup-unico-r2.wav", make_wav(100)),
    ]);
    let ds = |m: &mut emu_core::Machine, kind: &str, idx: usize, args: [u32; 8]| {
        emu_core::directshow::dispatch(m, kind, idx, 0, &args)
            .unwrap()
            .0
    };
    let render = |m: &mut emu_core::Machine, name: &str| {
        write_wide(m, SCRATCH + 0x100, name);
        assert_eq!(
            ds(
                m,
                "IGraphBuilder",
                13,
                [SCRATCH + 0x100, 0, 0, 0, 0, 0, 0, 0]
            ),
            0
        );
    };
    let read_rt_ms = |m: &mut emu_core::Machine, addr: u32| -> u64 {
        let mut b = [0u8; 8];
        m.mem.read(addr, &mut b).unwrap();
        u64::from_le_bytes(b) / 10_000
    };
    let mut m = new_machine();
    m.files.set_root(dir.clone());
    m.set_wallclock(true);
    render(&mut m, "logo.avi");
    assert!(m.dshow.instant_complete);
    assert_eq!(ds(&mut m, "IMediaControl", 7, [0; 8]), 0); // Run
                                                           // Seek absoluto p/ 100 ms com ReturnTime (1|8): rodando
                                                           // instantâneo, a posição observável é a duração (2000) — o
                                                           // ReturnTime tem que dizer o mesmo que GetCurrentPosition.
    m.mem
        .write(SCRATCH + 0x200, &(100i64 * 10_000).to_le_bytes())
        .unwrap();
    ds(
        &mut m,
        "IMediaSeeking",
        14,
        [SCRATCH + 0x200, 1 | 8, 0, 0, 0, 0, 0, 0],
    );
    let returned = read_rt_ms(&mut m, SCRATCH + 0x200);
    ds(
        &mut m,
        "IMediaSeeking",
        12,
        [SCRATCH + 0x300, 0, 0, 0, 0, 0, 0, 0],
    );
    let current = read_rt_ms(&mut m, SCRATCH + 0x300);
    assert_eq!(current, 2000);
    assert_eq!(returned, current, "ReturnTime == GetCurrentPosition");

    // Dedup do diag: 50 WaitForCompletion após completar geram UMA
    // linha de EC_COMPLETE p/ este arquivo (antes: 50, estourando o
    // teto de 40 e suprimindo completes reais).
    render(&mut m, "dedup-unico-r2.wav");
    assert_eq!(ds(&mut m, "IMediaControl", 7, [0; 8]), 0); // Run
    for _ in 0..50 {
        assert_eq!(
            ds(
                &mut m,
                "IMediaEvent",
                9,
                [0xFFFF_FFFF, SCRATCH + 0x300, 0, 0, 0, 0, 0, 0]
            ),
            0
        );
    }
    let snap = emu_api::diag::diag_snapshot();
    let needle = "EC_COMPLETE via WaitForCompletion arquivo=\"dedup-unico-r2.wav\"";
    assert_eq!(
        snap.matches(needle).count(),
        1,
        "diag de complete deduplicado:\n{snap}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
