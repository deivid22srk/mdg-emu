//! DirectMusic mínimo (ACHADO-054, Fase 6): o caminho canônico dos
//! jogos DX8 — `CoCreateInstance(CLSID_DirectMusicPerformance)` →
//! `InitAudio` → `Loader::LoadObjectFromFile` → `Segment::Download` →
//! `PlaySegmentEx` → `IsPlaying`/`StopEx` → `CloseDown`.
//!
//! O que é real: protocolo COM com as vtables do DX8 SDK, loader que
//! lê o arquivo do VFS (arquivo ausente é erro, não sucesso falso),
//! comprimento do segmento calculado do MIDI (tempo + ticks) ou do
//! WAV, estado de reprodução consultável (`IsPlaying` pelo relógio
//! virtual, repetições, `StopEx`) e segmento WAV tocado no mixer.
//! O que NÃO é: síntese MIDI/DLS — segmento `.mid`/`.sgt` toca
//! silencioso pelo tempo real dele (parcial declarado; sem
//! sintetizador não há amostras honestas para produzir). Composição,
//! estilos, scripts e `Loader::GetObject` por descritor são
//! `E_NOTIMPL` visível.
//!
//! GUIDs e ordens de vtable conferidos contra os headers do DX8 SDK
//! (mesma fonte da auditoria `impl2/directmusic`, não mergeada).

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;
use emu_api::{Address, EmuResult};

use crate::Machine;

const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const E_NOTIMPL: u32 = 0x8000_4001;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_POINTER: u32 = 0x8000_4003;
/// DMUS_E_NOT_INIT (dmerror.h).
const DMUS_E_NOT_INIT: u32 = 0x8878_1162;
/// DMUS_E_NOT_FOUND (dmerror.h).
const DMUS_E_NOT_FOUND: u32 = 0x8878_1161;

const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
/// CLSID_DirectMusicPerformance = {D2AC2881-B39B-11D1-8704-00600893B1BD}
pub const CLSID_DMUSIC_PERFORMANCE: [u8; 16] = [
    0x81, 0x28, 0xAC, 0xD2, 0x9B, 0xB3, 0xD1, 0x11, 0x87, 0x04, 0x00, 0x60, 0x08, 0x93, 0xB1, 0xBD,
];
/// CLSID_DirectMusicLoader = {D2AC2892-B39B-11D1-8704-00600893B1BD}
pub const CLSID_DMUSIC_LOADER: [u8; 16] = [
    0x92, 0x28, 0xAC, 0xD2, 0x9B, 0xB3, 0xD1, 0x11, 0x87, 0x04, 0x00, 0x60, 0x08, 0x93, 0xB1, 0xBD,
];
/// CLSID_DirectMusicSegment = {D2AC2882-B39B-11D1-8704-00600893B1BD}
pub const CLSID_DMUSIC_SEGMENT: [u8; 16] = [
    0x82, 0x28, 0xAC, 0xD2, 0x9B, 0xB3, 0xD1, 0x11, 0x87, 0x04, 0x00, 0x60, 0x08, 0x93, 0xB1, 0xBD,
];
/// IID_IDirectMusicPerformance8 = {679C4137-C62E-4147-B2B4-9D569ACB254C}
const IID_PERFORMANCE8: [u8; 16] = [
    0x37, 0x41, 0x9C, 0x67, 0x2E, 0xC6, 0x47, 0x41, 0xB2, 0xB4, 0x9D, 0x56, 0x9A, 0xCB, 0x25, 0x4C,
];
/// IID_IDirectMusicPerformance = {07D43D03-6523-11D2-871D-00600893B1BD}
const IID_PERFORMANCE: [u8; 16] = [
    0x03, 0x3D, 0xD4, 0x07, 0x23, 0x65, 0xD2, 0x11, 0x87, 0x1D, 0x00, 0x60, 0x08, 0x93, 0xB1, 0xBD,
];
/// IID_IDirectMusicLoader8 = {19E7C08C-0A44-4E6A-A116-595A7CD5DE8C}
const IID_LOADER8: [u8; 16] = [
    0x8C, 0xC0, 0xE7, 0x19, 0x44, 0x0A, 0x6A, 0x4E, 0xA1, 0x16, 0x59, 0x5A, 0x7C, 0xD5, 0xDE, 0x8C,
];
/// IID_IDirectMusicSegment8 = {C6784488-41A3-418F-AA15-B35093BA42D4}
const IID_SEGMENT8: [u8; 16] = [
    0x88, 0x44, 0x78, 0xC6, 0xA3, 0x41, 0x8F, 0x41, 0xAA, 0x15, 0xB3, 0x50, 0x93, 0xBA, 0x42, 0xD4,
];
/// IID_IDirectMusicSegment = {F96029A2-4282-11D2-8717-00600893B1BD}
const IID_SEGMENT: [u8; 16] = [
    0xA2, 0x29, 0x60, 0xF9, 0x82, 0x42, 0xD2, 0x11, 0x87, 0x17, 0x00, 0x60, 0x08, 0x93, 0xB1, 0xBD,
];
/// IID_IDirectMusicAudioPath = {C87631F5-23BE-4986-8836-05832FCC48F9}
const IID_AUDIOPATH: [u8; 16] = [
    0xF5, 0x31, 0x76, 0xC8, 0xBE, 0x23, 0x86, 0x49, 0x88, 0x36, 0x05, 0x83, 0x2F, 0xCC, 0x48, 0xF9,
];

/// Vtables completas na ordem e com a aridade (slots de 32 bits sem
/// o `this`) dos headers mingw-w64 `dmusici.h` (macros C
/// `IDirectMusic*_Metodo(p, ...)` + ajuste dos parâmetros de 64
/// bits: `REFERENCE_TIME`/`__int64` ocupam 2 slots -- ex. `Stop`
/// tem 4, `ReferenceToMusicTime` tem 3, `PlaySegmentEx` tem 9).
/// Sem default: todo slot tem nome e aridade explícitos, e o teste
/// table-driven confere todos contra os valores do header.
pub const IDIRECTMUSICPERFORMANCE8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "Init",
    "PlaySegment",
    "Stop",
    "GetSegmentState",
    "SetPrepareTime",
    "GetPrepareTime",
    "SetBumperLength",
    "GetBumperLength",
    "SendPMsg",
    "MusicToReferenceTime",
    "ReferenceToMusicTime",
    "IsPlaying",
    "GetTime",
    "AllocPMsg",
    "FreePMsg",
    "GetGraph",
    "SetGraph",
    "SetNotificationHandle",
    "GetNotificationPMsg",
    "AddNotificationType",
    "RemoveNotificationType",
    "AddPort",
    "RemovePort",
    "AssignPChannelBlock",
    "AssignPChannel",
    "PChannelInfo",
    "DownloadInstrument",
    "Invalidate",
    "GetParam",
    "SetParam",
    "GetGlobalParam",
    "SetGlobalParam",
    "GetLatencyTime",
    "GetQueueTime",
    "AdjustTime",
    "CloseDown",
    "GetResolvedTime",
    "MIDIToMusic",
    "MusicToMIDI",
    "TimeToRhythm",
    "RhythmToTime",
    "InitAudio",
    "PlaySegmentEx",
    "StopEx",
    "ClonePMsg",
    "CreateAudioPath",
    "CreateStandardAudioPath",
    "SetDefaultAudioPath",
    "GetDefaultAudioPath",
    "GetParamEx",
];
pub const IDIRECTMUSICPERFORMANCE8_NARGS: &[u32] = &[
    2, 0, 0, 3, 5, 4, 2, 1, 1, 1, 1, 1, 2, 3, 2, 2, 2, 1, 1, 1, 3, 1, 1, 1, 1, 1, 3, 4, 4, 8, 2, 6,
    5, 3, 3, 1, 1, 2, 0, 4, 5, 5, 6, 6, 7, 9, 4, 2, 3, 4, 1, 1, 7,
];

pub const IDIRECTMUSICLOADER8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetObject",
    "SetObject",
    "SetSearchDirectory",
    "ScanDirectory",
    "CacheObject",
    "ReleaseObject",
    "ClearCache",
    "EnableCache",
    "EnumObject",
    "CollectGarbage",
    "ReleaseObjectByUnknown",
    "LoadObjectFromFile",
];
pub const IDIRECTMUSICLOADER8_NARGS: &[u32] = &[2, 0, 0, 3, 1, 3, 3, 1, 1, 1, 2, 3, 0, 1, 4];

pub const IDIRECTMUSICSEGMENT8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetLength",
    "SetLength",
    "GetRepeats",
    "SetRepeats",
    "GetDefaultResolution",
    "SetDefaultResolution",
    "GetTrack",
    "GetTrackGroup",
    "InsertTrack",
    "RemoveTrack",
    "InitPlay",
    "GetGraph",
    "SetGraph",
    "AddNotificationType",
    "RemoveNotificationType",
    "GetParam",
    "SetParam",
    "Clone",
    "SetStartPoint",
    "GetStartPoint",
    "SetLoopPoints",
    "GetLoopPoints",
    "SetPChannelsUsed",
    "SetTrackConfig",
    "GetAudioPathConfig",
    "Compose",
    "Download",
    "Unload",
];
pub const IDIRECTMUSICSEGMENT8_NARGS: &[u32] = &[
    2, 0, 0, 1, 1, 1, 1, 1, 1, 4, 2, 2, 1, 3, 1, 1, 1, 1, 6, 5, 3, 1, 1, 2, 2, 2, 5, 1, 4, 1, 1,
];

pub const IDIRECTMUSICAUDIOPATH: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetObjectInPath",
    "Activate",
    "SetVolume",
    "ConvertPChannel",
];
pub const IDIRECTMUSICAUDIOPATH_NARGS: &[u32] = &[2, 0, 0, 7, 1, 2, 2];

/// `(nomes, aridades)` da vtable de um kind DirectMusic. `None` só
/// para kind que não é DirectMusic (inalcançável pelo roteamento);
/// dentro de um kind conhecido todo slot tem aridade explícita na
/// tabela — não há default (um `_ => 1` corrompia a pilha de
/// qualquer método fora da lista parcial).
pub fn table_for_kind(kind: &str) -> Option<(&'static [&'static str], &'static [u32])> {
    match kind {
        "IDirectMusicPerformance8" => {
            Some((IDIRECTMUSICPERFORMANCE8, IDIRECTMUSICPERFORMANCE8_NARGS))
        }
        "IDirectMusicLoader8" => Some((IDIRECTMUSICLOADER8, IDIRECTMUSICLOADER8_NARGS)),
        "IDirectMusicSegment8" => Some((IDIRECTMUSICSEGMENT8, IDIRECTMUSICSEGMENT8_NARGS)),
        "IDirectMusicAudioPath" => Some((IDIRECTMUSICAUDIOPATH, IDIRECTMUSICAUDIOPATH_NARGS)),
        _ => None,
    }
}

/// Aridade (slots sem o `this`) do slot `index` do kind — fonte
/// única para a limpeza de pilha de TODOS os métodos, implementados
/// ou `E_NOTIMPL`.
pub fn method_nargs(kind: &str, index: usize) -> Option<u32> {
    table_for_kind(kind)?.1.get(index).copied()
}

fn own_iids(kind: &str) -> &'static [[u8; 16]] {
    match kind {
        "IDirectMusicPerformance8" => &[IID_PERFORMANCE8, IID_PERFORMANCE],
        "IDirectMusicLoader8" => &[IID_LOADER8],
        "IDirectMusicSegment8" => &[IID_SEGMENT8, IID_SEGMENT],
        "IDirectMusicAudioPath" => &[IID_AUDIOPATH],
        _ => &[],
    }
}

/// Cria o objeto DirectMusic da classe pedida, validando o `riid`.
/// Devolve `(objeto, HRESULT)`.
pub fn create(ctx: &mut dyn HleContext, clsid: &[u8; 16], riid: &[u8; 16]) -> (Address, u32) {
    let (kind, methods) = if *clsid == CLSID_DMUSIC_PERFORMANCE {
        ("IDirectMusicPerformance8", IDIRECTMUSICPERFORMANCE8)
    } else if *clsid == CLSID_DMUSIC_LOADER {
        ("IDirectMusicLoader8", IDIRECTMUSICLOADER8)
    } else if *clsid == CLSID_DMUSIC_SEGMENT {
        ("IDirectMusicSegment8", IDIRECTMUSICSEGMENT8)
    } else {
        return (0, 0x8004_0154); // REGDB_E_CLASSNOTREG
    };
    if *riid != [0u8; 16] && *riid != IID_IUNKNOWN && !own_iids(kind).contains(riid) {
        return (0, E_NOINTERFACE);
    }
    (ctx.create_com(kind, methods, &[0; 8]), S_OK)
}

pub fn is_dmusic_clsid(clsid: &[u8; 16]) -> bool {
    *clsid == CLSID_DMUSIC_PERFORMANCE
        || *clsid == CLSID_DMUSIC_LOADER
        || *clsid == CLSID_DMUSIC_SEGMENT
}

/// Comprimento de um MIDI em (ticks DMUS_PPQ=768, ms), pelo parse dos
/// delta-times e do meta-evento de tempo. `None` se não é MIDI.
fn midi_length(bytes: &[u8]) -> Option<(u32, u64)> {
    if bytes.len() < 14 || &bytes[0..4] != b"MThd" {
        return None;
    }
    let ntrk = u16::from_be_bytes(bytes[10..12].try_into().ok()?) as usize;
    let division = u16::from_be_bytes(bytes[12..14].try_into().ok()?) as u64;
    if division == 0 || division & 0x8000 != 0 {
        return None; // SMPTE não modelado
    }
    let mut off = 8 + u32::from_be_bytes(bytes[4..8].try_into().ok()?) as usize;
    let mut max_ticks: u64 = 0;
    let mut tempo_us: u64 = 500_000; // 120 bpm
    for _ in 0..ntrk {
        if off + 8 > bytes.len() || &bytes[off..off + 4] != b"MTrk" {
            break;
        }
        let len = u32::from_be_bytes(bytes[off + 4..off + 8].try_into().ok()?) as usize;
        let end = (off + 8 + len).min(bytes.len());
        let mut p = off + 8;
        let mut tick: u64 = 0;
        let mut running: u8 = 0;
        while p < end {
            // delta-time VLQ
            let mut delta: u64 = 0;
            loop {
                let b = *bytes.get(p)?;
                p += 1;
                delta = (delta << 7) | (b & 0x7F) as u64;
                if b & 0x80 == 0 {
                    break;
                }
            }
            tick += delta;
            let mut status = *bytes.get(p)?;
            if status & 0x80 != 0 {
                p += 1;
                if status < 0xF0 {
                    running = status;
                }
            } else {
                status = running;
            }
            match status {
                0xFF => {
                    let meta = *bytes.get(p)?;
                    p += 1;
                    let mut mlen: usize = 0;
                    loop {
                        let b = *bytes.get(p)?;
                        p += 1;
                        mlen = (mlen << 7) | (b & 0x7F) as usize;
                        if b & 0x80 == 0 {
                            break;
                        }
                    }
                    if meta == 0x51 && mlen == 3 && p + 3 <= end {
                        tempo_us = ((bytes[p] as u64) << 16)
                            | ((bytes[p + 1] as u64) << 8)
                            | bytes[p + 2] as u64;
                    }
                    p += mlen;
                }
                0xF0 | 0xF7 => {
                    let mut slen: usize = 0;
                    loop {
                        let b = *bytes.get(p)?;
                        p += 1;
                        slen = (slen << 7) | (b & 0x7F) as usize;
                        if b & 0x80 == 0 {
                            break;
                        }
                    }
                    p += slen;
                }
                0xC0..=0xDF => p += 1,
                _ => p += 2,
            }
        }
        max_ticks = max_ticks.max(tick);
        off = end;
    }
    let dmus_ticks = max_ticks * 768 / division;
    let ms = max_ticks * tempo_us / division / 1000;
    Some((dmus_ticks as u32, ms))
}

/// Dispatch COM DirectMusic (mesmo contrato do `d3d8::dispatch`).
/// Slots de `data`: Performance [0]=segmento tocando, [1..2]=início µs,
/// [3]=comprimento ms, [4]=repeats, [5]=audiopath padrão, [6]=init;
/// Segment [0]=length ticks, [1]=repeats, [2]=length ms,
/// [3]=ponteiro p/ caminho do arquivo (guest), [4]=start point;
/// Loader [0]=ponteiro p/ diretório de busca (guest);
/// AudioPath [0]=volume, [1]=ativo.
pub fn dispatch(
    m: &mut Machine,
    kind: &str,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    let Some((names, nargs_table)) = table_for_kind(kind) else {
        // Kind que não é DirectMusic: inalcançável pelo roteamento.
        return Ok((E_NOTIMPL, 0));
    };
    let Some(&method) = names.get(index) else {
        // Slot fora da vtable: inalcançável via thunk.
        return Ok((E_NOTIMPL, 0));
    };
    let n = nargs_table[index];
    let result = match (kind, method) {
        (_, "QueryInterface") => {
            let mut guid = [0u8; 16];
            if args[0] != 0 {
                let _ = m.mem.read(args[0], &mut guid);
            }
            let ok = args[0] == 0 || guid == IID_IUNKNOWN || own_iids(kind).contains(&guid);
            if ok {
                if args[1] != 0 {
                    m.memory_write_u32(args[1], this)?;
                }
                S_OK
            } else {
                if args[1] != 0 {
                    m.memory_write_u32(args[1], 0)?;
                }
                E_NOINTERFACE
            }
        }
        (_, "AddRef") => {
            if let Some(o) = m.com.objects.iter_mut().find(|o| o.this == this) {
                o.refcount = o.refcount.saturating_add(1);
                o.refcount
            } else {
                1
            }
        }
        (_, "Release") => {
            if let Some(o) = m.com.objects.iter_mut().find(|o| o.this == this) {
                o.refcount = o.refcount.saturating_sub(1);
                o.refcount
            } else {
                0
            }
        }
        ("IDirectMusicPerformance8", "Init") | ("IDirectMusicPerformance8", "InitAudio") => {
            m.com_set_data(this, 6, 1);
            S_OK
        }
        ("IDirectMusicPerformance8", "CloseDown") => {
            m.com_set_data(this, 0, 0);
            m.com_set_data(this, 6, 0);
            S_OK
        }
        ("IDirectMusicPerformance8", "PlaySegment")
        | ("IDirectMusicPerformance8", "PlaySegmentEx") => {
            let seg = args[0];
            if seg == 0 {
                E_POINTER
            } else if m.com_data(this, 6) == 0 {
                DMUS_E_NOT_INIT
            } else {
                let now = m.now_micros();
                m.com_set_data(this, 0, seg);
                m.com_set_data(this, 1, now as u32);
                m.com_set_data(this, 2, (now >> 32) as u32);
                m.com_set_data(this, 3, m.com_data(seg, 2));
                m.com_set_data(this, 4, m.com_data(seg, 1));
                // Segmento WAV toca no mixer; MIDI/.sgt é silencioso
                // (sem sintetizador — parcial declarado no módulo).
                let path_ptr = m.com_data(seg, 3);
                if path_ptr != 0 && emu_audio::has_global_sink() {
                    if let Ok(raw) = m.memory_read_cstr(path_ptr, 512) {
                        let path = String::from_utf8_lossy(&raw).into_owned();
                        if path.to_ascii_lowercase().ends_with(".wav") {
                            play_wav_file(m, &path, now);
                        }
                    }
                }
                S_OK
            }
        }
        ("IDirectMusicPerformance8", "Stop") | ("IDirectMusicPerformance8", "StopEx") => {
            // Stop(NULL,...) para tudo; com segmento, só se for o corrente.
            if args[0] == 0 || args[0] == m.com_data(this, 0) {
                m.com_set_data(this, 0, 0);
            }
            S_OK
        }
        ("IDirectMusicPerformance8", "IsPlaying") => {
            let seg = m.com_data(this, 0);
            if seg == 0 || (args[0] != 0 && args[0] != seg) {
                S_FALSE
            } else {
                let start = (m.com_data(this, 1) as u64) | ((m.com_data(this, 2) as u64) << 32);
                let length_ms = m.com_data(this, 3) as u64;
                let repeats = m.com_data(this, 4) as u64;
                let elapsed_ms = m.now_micros().saturating_sub(start) / 1000;
                // repeats = DMUS_SEG_REPEAT_INFINITE (0xFFFFFFFF) ou
                // comprimento desconhecido: toca até Stop.
                if repeats == 0xFFFF_FFFF
                    || length_ms == 0
                    || elapsed_ms < length_ms * (repeats + 1)
                {
                    S_OK
                } else {
                    m.com_set_data(this, 0, 0);
                    S_FALSE
                }
            }
        }
        ("IDirectMusicPerformance8", "MusicToReferenceTime") => {
            // MusicToReferenceTime(mtTime, prtTime): 120 bpm ->
            // 768 ticks = 500 ms; REFERENCE_TIME em 100 ns.
            if args[1] == 0 {
                E_POINTER
            } else {
                let rt = (args[0] as u64) * 500_000 / 768 * 10;
                m.memory_write_u32(args[1], rt as u32)?;
                m.memory_write_u32(args[1] + 4, (rt >> 32) as u32)?;
                S_OK
            }
        }
        ("IDirectMusicPerformance8", "ReferenceToMusicTime") => {
            // ReferenceToMusicTime(rtTime: i64 em args[0..2], pmtTime):
            // 3 slots de pilha, não 2.
            if args[2] == 0 {
                E_POINTER
            } else {
                let rt = (args[0] as u64) | ((args[1] as u64) << 32);
                let mt = rt / 10 * 768 / 500_000;
                m.memory_write_u32(args[2], mt as u32)?;
                S_OK
            }
        }
        ("IDirectMusicPerformance8", "GetTime") => {
            // GetTime(REFERENCE_TIME* prtNow, MUSIC_TIME* pmtNow)
            let now = m.now_micros();
            if args[0] != 0 {
                let rt = now * 10; // 100 ns
                m.memory_write_u32(args[0], rt as u32)?;
                m.memory_write_u32(args[0] + 4, (rt >> 32) as u32)?;
            }
            if args[1] != 0 {
                // MUSIC_TIME a 120 bpm: 768 ticks / 500 ms.
                m.memory_write_u32(args[1], (now * 768 / 500_000) as u32)?;
            }
            S_OK
        }
        ("IDirectMusicPerformance8", "CreateStandardAudioPath")
        | ("IDirectMusicPerformance8", "CreateAudioPath") => {
            let out = if method == "CreateStandardAudioPath" {
                args[3]
            } else {
                args[2]
            };
            if out == 0 {
                E_POINTER
            } else {
                let path = m.create_com_object(
                    "IDirectMusicAudioPath",
                    IDIRECTMUSICAUDIOPATH,
                    vec![0, 1, 0, 0, 0, 0, 0, 0],
                )?;
                m.memory_write_u32(out, path)?;
                S_OK
            }
        }
        ("IDirectMusicPerformance8", "SetDefaultAudioPath") => {
            m.com_set_data(this, 5, args[0]);
            S_OK
        }
        ("IDirectMusicPerformance8", "GetDefaultAudioPath") => {
            if args[0] == 0 {
                E_POINTER
            } else {
                m.memory_write_u32(args[0], m.com_data(this, 5))?;
                S_OK
            }
        }
        ("IDirectMusicLoader8", "SetSearchDirectory") => {
            // SetSearchDirectory(guidClass, pwzPath, fClear)
            if args[1] != 0 {
                if let Ok(units) = m.memory_read_wide(args[1], 512) {
                    let dir = String::from_utf16_lossy(&units);
                    let ptr = m.guest_write_str(&dir);
                    m.com_set_data(this, 0, ptr);
                }
            }
            S_OK
        }
        ("IDirectMusicLoader8", "LoadObjectFromFile") => {
            // LoadObjectFromFile(rclsid, riid, pwzFilePath, ppvObject)
            let out = args[3];
            if out == 0 || args[2] == 0 {
                E_POINTER
            } else {
                let name = m
                    .memory_read_wide(args[2], 512)
                    .map(|u| String::from_utf16_lossy(&u))
                    .unwrap_or_default();
                let dir_ptr = m.com_data(this, 0);
                let dir = if dir_ptr != 0 {
                    m.memory_read_cstr(dir_ptr, 512)
                        .map(|s| String::from_utf8_lossy(&s).into_owned())
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let candidates = if dir.is_empty() {
                    vec![name.clone()]
                } else {
                    vec![format!("{dir}\\{name}"), name.clone()]
                };
                let mut loaded = None;
                for cand in &candidates {
                    let h = m.file_open(cand, false, false);
                    if h != 0 {
                        let bytes = m.file_read_all(h).unwrap_or_default();
                        m.file_close(h);
                        loaded = Some((cand.clone(), bytes));
                        break;
                    }
                }
                match loaded {
                    None => {
                        m.memory_write_u32(out, 0)?;
                        DMUS_E_NOT_FOUND
                    }
                    Some((path, bytes)) => {
                        let (ticks, ms) = if let Some((t, ms)) = midi_length(&bytes) {
                            (t, ms)
                        } else if path.to_ascii_lowercase().ends_with(".wav") {
                            (0, wav_ms(&bytes))
                        } else {
                            (0, 0) // .sgt/.sty: comprimento desconhecido
                        };
                        let path_ptr = m.guest_write_str(&path);
                        let seg = m.create_com_object(
                            "IDirectMusicSegment8",
                            IDIRECTMUSICSEGMENT8,
                            vec![ticks, 0, ms as u32, path_ptr, 0, 0, 0, 0],
                        )?;
                        m.memory_write_u32(out, seg)?;
                        S_OK
                    }
                }
            }
        }
        ("IDirectMusicSegment8", "GetLength") => {
            if args[0] == 0 {
                E_POINTER
            } else {
                m.memory_write_u32(args[0], m.com_data(this, 0))?;
                S_OK
            }
        }
        ("IDirectMusicSegment8", "SetLength") => {
            m.com_set_data(this, 0, args[0]);
            S_OK
        }
        ("IDirectMusicSegment8", "GetRepeats") => {
            if args[0] == 0 {
                E_POINTER
            } else {
                m.memory_write_u32(args[0], m.com_data(this, 1))?;
                S_OK
            }
        }
        ("IDirectMusicSegment8", "SetRepeats") => {
            m.com_set_data(this, 1, args[0]);
            S_OK
        }
        ("IDirectMusicSegment8", "Download") | ("IDirectMusicSegment8", "Unload") => S_OK,
        ("IDirectMusicSegment8", "SetStartPoint") => {
            m.com_set_data(this, 4, args[0]);
            S_OK
        }
        ("IDirectMusicSegment8", "GetStartPoint") => {
            if args[0] == 0 {
                E_POINTER
            } else {
                m.memory_write_u32(args[0], m.com_data(this, 4))?;
                S_OK
            }
        }
        ("IDirectMusicSegment8", "Clone") => {
            if args[2] == 0 {
                E_POINTER
            } else {
                let data: Vec<u32> = (0..8).map(|i| m.com_data(this, i)).collect();
                let seg =
                    m.create_com_object("IDirectMusicSegment8", IDIRECTMUSICSEGMENT8, data)?;
                m.memory_write_u32(args[2], seg)?;
                S_OK
            }
        }
        ("IDirectMusicAudioPath", "Activate") => {
            m.com_set_data(this, 1, args[0]);
            S_OK
        }
        ("IDirectMusicAudioPath", "SetVolume") => {
            m.com_set_data(this, 0, args[0]);
            S_OK
        }
        ("IDirectMusicAudioPath", "ConvertPChannel") => {
            if args[1] == 0 {
                E_POINTER
            } else {
                m.memory_write_u32(args[1], args[0])?;
                S_OK
            }
        }
        _ => {
            eprintln!("[dmusic] STUB {kind}::{method} -> E_NOTIMPL");
            E_NOTIMPL
        }
    };
    Ok((result, n))
}

fn wav_ms(bytes: &[u8]) -> u64 {
    // Reaproveita o parse do winmm via cabeçalho mínimo.
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" {
        return 0;
    }
    let channels = u16::from_le_bytes(bytes[22..24].try_into().unwrap_or([0, 0])) as u64;
    let rate = u32::from_le_bytes(bytes[24..28].try_into().unwrap_or([0; 4])) as u64;
    let bits = u16::from_le_bytes(bytes[34..36].try_into().unwrap_or([0, 0])) as u64;
    if rate == 0 || channels == 0 || bits == 0 {
        return 0;
    }
    // Procura o chunk data (nem sempre no offset 36).
    let mut off = 12usize;
    while off + 8 <= bytes.len() {
        let size =
            u32::from_le_bytes(bytes[off + 4..off + 8].try_into().unwrap_or([0; 4])) as usize;
        if &bytes[off..off + 4] == b"data" {
            let frame = channels * (bits / 8);
            return (size as u64 / frame.max(1)) * 1000 / rate;
        }
        off += 8 + size + (size & 1);
    }
    0
}

fn play_wav_file(m: &mut Machine, path: &str, now_us: u64) {
    let h = m.file_open(path, false, false);
    if h == 0 {
        return;
    }
    let Some(bytes) = m.file_read_all(h) else {
        return;
    };
    m.file_close(h);
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" {
        return;
    }
    let channels = u16::from_le_bytes(bytes[22..24].try_into().unwrap_or([0, 0]));
    let rate = u32::from_le_bytes(bytes[24..28].try_into().unwrap_or([0; 4]));
    let bits = u16::from_le_bytes(bytes[34..36].try_into().unwrap_or([0, 0]));
    let mut off = 12usize;
    while off + 8 <= bytes.len() {
        let size =
            u32::from_le_bytes(bytes[off + 4..off + 8].try_into().unwrap_or([0; 4])) as usize;
        if &bytes[off..off + 4] == b"data" {
            let data = &bytes[off + 8..(off + 8 + size).min(bytes.len())];
            let ch = channels.max(1) as usize;
            let samples: Vec<i16> = match bits {
                16 => data
                    .chunks_exact(2 * ch)
                    .flat_map(|f| {
                        (0..ch).map(move |c| i16::from_le_bytes([f[c * 2], f[c * 2 + 1]]))
                    })
                    .collect(),
                8 => data
                    .chunks_exact(ch)
                    .flat_map(|f| (0..ch).map(move |c| (f[c] as i16 - 128) << 8))
                    .collect(),
                _ => Vec::new(),
            };
            if !samples.is_empty() && rate > 0 {
                let stream_id = 0xD000_0000u64
                    | path
                        .bytes()
                        .fold(0u64, |a, b| a.wrapping_mul(131) ^ b as u64)
                        & 0xFFFF_FFFF;
                emu_audio::mixer_push(stream_id, &samples, rate, channels, 0, now_us);
            }
            return;
        }
        off += 8 + size + (size & 1);
    }
}

/// Módulo `dmusic.dll`: só os 4 exports `Dll*` reais (DirectMusic é
/// COM puro; não existe `DirectMusicCreate`).
pub fn dmusic_module() -> emu_api::hle::HleModule {
    use emu_api::hle::{CallingConvention, HleFunction, HleModule};
    fn dll_can_unload_now(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
        Ok(S_FALSE)
    }
    fn dll_not_impl(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
        Ok(E_NOTIMPL)
    }
    let f = |name: &'static str, stack_args: u32, handler: emu_api::hle::HleHandler| HleFunction {
        dll: "dmusic.dll",
        name,
        convention: CallingConvention::Stdcall,
        stack_args,
        handler,
    };
    HleModule {
        dll: "dmusic.dll",
        functions: vec![
            f("DllCanUnloadNow", 0, dll_can_unload_now),
            f("DllGetClassObject", 3, dll_not_impl),
            f("DllRegisterServer", 0, dll_not_impl),
            f("DllUnregisterServer", 0, dll_not_impl),
        ],
    }
}
