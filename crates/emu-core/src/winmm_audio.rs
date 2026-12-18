//! winmm de áudio: `waveOut*`, MCI (`mciSendCommandA`/`mciSendStringA`)
//! e `PlaySoundA`/`sndPlaySoundA` (ACHADO-054, Fase 6).
//!
//! Antes só existiam timers e `mmio*`: jogos da era com música de CD
//! via MCI ou efeitos via `waveOut` falhavam no boot com
//! `UnimplementedImport`. Agora:
//!
//! - **waveOut real**: um dispositivo virtual; `waveOutWrite` decodifica
//!   PCM 8/16 bits e empurra ao mixer global na posição da linha do
//!   tempo virtual em que o buffer toca (fila por dispositivo). O
//!   `WAVEHDR` só ganha `WHDR_DONE` quando o relógio virtual passa do
//!   fim do buffer (`poll`, chamado do loop principal) — com callback
//!   `MM_WOM_DONE` (função/janela/evento) como no Windows.
//!   Posição/pausa/reset/volume têm estado consultável.
//! - **MCI com estado**: `waveaudio` abre um WAV do VFS (comprimento
//!   real do arquivo), toca empurrando as amostras ao mixer e a
//!   posição avança com o relógio virtual; `cdaudio` mantém a máquina
//!   de estados (mode/position) mas **não extrai faixas de áudio do
//!   ISO** (parcial declarado: play é silencioso e o comprimento é
//!   desconhecido/0). Comandos e strings compartilham o mesmo núcleo.
//! - **PlaySound/sndPlaySound**: WAV do VFS (ou recurso — não
//!   suportado, devolve FALSE) empurrado ao mixer.
//!
//! O estado vive no `Machine` (`WinmmState`), não em statics. Não
//! entra no savestate (mesma classe dos globais Win32 declarados na
//! Fase 5): após um load, handles waveOut/MCI da trajetória
//! descartada podem não corresponder ao estado restaurado.

use emu_api::hle::{HleContext, MciDevice, WaveOutDevice, WavePending};
use emu_api::EmuResult;

use crate::Machine;

// MMSYSERR_*
const NOERROR: u32 = 0;
const BADDEVICEID: u32 = 2;
const ALLOCATED: u32 = 4;
const INVALHANDLE: u32 = 5;
const NODRIVER: u32 = 6;
const NOTSUPPORTED: u32 = 8;
const INVALPARAM: u32 = 11;
const WAVERR_BADFORMAT: u32 = 32;
const WAVERR_STILLPLAYING: u32 = 33;
const WAVERR_UNPREPARED: u32 = 34;

// WHDR_*
const WHDR_DONE: u32 = 0x1;
const WHDR_PREPARED: u32 = 0x2;
const WHDR_INQUEUE: u32 = 0x10;

// CALLBACK_* (fdwOpen & 0x70000)
const CALLBACK_WINDOW: u32 = 0x1_0000;
const CALLBACK_FUNCTION: u32 = 0x3_0000;
const CALLBACK_EVENT: u32 = 0x5_0000;
const WAVE_FORMAT_QUERY: u32 = 0x1;
const WAVE_ALLOWSYNC: u32 = 0x2;

// MM_WOM_*
#[allow(dead_code)]
const MM_WOM_OPEN: u32 = 0x3BB;
#[allow(dead_code)]
const MM_WOM_CLOSE: u32 = 0x3BC;
const MM_WOM_DONE: u32 = 0x3BD;

fn decode_pcm(raw: &[u8], channels: u16, bits: u16, volume: u32) -> Vec<i16> {
    let ch = channels.max(1) as usize;
    let mut out: Vec<i16> = match bits {
        16 => raw
            .chunks_exact(2 * ch)
            .flat_map(|f| (0..ch).map(move |c| i16::from_le_bytes([f[c * 2], f[c * 2 + 1]])))
            .collect(),
        8 => raw
            .chunks_exact(ch)
            .flat_map(|f| (0..ch).map(move |c| (f[c] as i16 - 128) << 8))
            .collect(),
        _ => return Vec::new(),
    };
    // Volume waveOut: 0xFFFF = máximo por canal.
    let vl = (volume & 0xFFFF) as i32;
    let vr = ((volume >> 16) & 0xFFFF) as i32;
    if vl != 0xFFFF || vr != 0xFFFF {
        for (i, s) in out.iter_mut().enumerate() {
            let v = if ch == 1 || i % ch == 0 { vl } else { vr };
            *s = ((*s as i32 * v) / 0xFFFF) as i16;
        }
    }
    out
}

/// Lê um WAV (RIFF/WAVE PCM) inteiro do VFS: `(rate, channels, bits, dados)`.
fn read_wav(ctx: &mut dyn HleContext, path: &str) -> Option<(u32, u16, u16, Vec<u8>)> {
    let h = ctx.file_open(path, false, false);
    if h == 0 {
        return None;
    }
    let bytes = ctx.file_read_all(h)?;
    ctx.file_close(h);
    parse_wav(&bytes)
}

fn parse_wav(bytes: &[u8]) -> Option<(u32, u16, u16, Vec<u8>)> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let (mut rate, mut channels, mut bits) = (0u32, 0u16, 0u16);
    let mut data: Option<Vec<u8>> = None;
    let mut off = 12usize;
    while off + 8 <= bytes.len() {
        let id = &bytes[off..off + 4];
        let size = u32::from_le_bytes(bytes[off + 4..off + 8].try_into().ok()?) as usize;
        let body = bytes.get(off + 8..(off + 8 + size).min(bytes.len()))?;
        match id {
            b"fmt " if body.len() >= 16 => {
                let tag = u16::from_le_bytes(body[0..2].try_into().ok()?);
                if tag != 1 {
                    return None; // só PCM
                }
                channels = u16::from_le_bytes(body[2..4].try_into().ok()?);
                rate = u32::from_le_bytes(body[4..8].try_into().ok()?);
                bits = u16::from_le_bytes(body[14..16].try_into().ok()?);
            }
            b"data" => data = Some(body.to_vec()),
            _ => {}
        }
        off += 8 + size + (size & 1);
    }
    let data = data?;
    if rate == 0 || channels == 0 || !(bits == 8 || bits == 16) {
        return None;
    }
    Some((rate, channels, bits, data))
}

fn wav_duration_ms(rate: u32, channels: u16, bits: u16, data_len: usize) -> u64 {
    let frame = (channels as u64) * (bits as u64 / 8);
    if rate == 0 || frame == 0 {
        return 0;
    }
    (data_len as u64 / frame) * 1000 / rate as u64
}

// ---------------------------------------------------------------- waveOut

pub fn wave_out_get_num_devs(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

pub fn wave_out_get_dev_caps_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // waveOutGetDevCapsA(uDeviceID, pwoc, cbwoc): WAVEOUTCAPSA (52 B).
    let dev = ctx.arg32(0)?;
    let out = ctx.arg32(1)?;
    let size = ctx.arg32(2)?;
    if dev != 0 && dev != 0xFFFF_FFFF {
        return Ok(BADDEVICEID);
    }
    if out == 0 || size < 52 {
        return Ok(INVALPARAM);
    }
    let mut caps = [0u8; 52];
    caps[0..2].copy_from_slice(&0xFFFFu16.to_le_bytes()); // wMid (não-registrado)
    caps[2..4].copy_from_slice(&0xFFFFu16.to_le_bytes()); // wPid
    caps[4..8].copy_from_slice(&0x0100u32.to_le_bytes()); // vDriverVersion 1.0
    let name = b"mdg-emu waveOut";
    caps[8..8 + name.len()].copy_from_slice(name);
    // dwFormats: WAVE_FORMAT_1M08..4S16 (bits 0..11).
    caps[40..44].copy_from_slice(&0x0FFFu32.to_le_bytes());
    caps[44..46].copy_from_slice(&2u16.to_le_bytes()); // wChannels
                                                       // dwSupport: WAVECAPS_VOLUME|LRVOLUME|PLAYBACKRATE? volume+LR = 0x1|0x8.
    caps[48..52].copy_from_slice(&0x9u32.to_le_bytes());
    ctx.memory_write_buf(out, &caps)?;
    Ok(NOERROR)
}

fn valid_format(tag: u16, channels: u16, rate: u32, bits: u16) -> bool {
    tag == 1
        && (1..=2).contains(&channels)
        && (1000..=192_000).contains(&rate)
        && (bits == 8 || bits == 16)
}

pub fn wave_out_open(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // waveOutOpen(phwo, uDeviceID, pwfx, dwCallback, dwInstance, fdwOpen)
    let phwo = ctx.arg32(0)?;
    let dev = ctx.arg32(1)?;
    let pwfx = ctx.arg32(2)?;
    let callback = ctx.arg32(3)?;
    let instance = ctx.arg32(4)?;
    let flags = ctx.arg32(5)?;
    if pwfx == 0 {
        return Ok(INVALPARAM);
    }
    if dev != 0 && dev != 0xFFFF_FFFF {
        return Ok(BADDEVICEID);
    }
    let mut fmt = [0u8; 18];
    if ctx.memory_read_buf(pwfx, &mut fmt).is_err() {
        return Ok(INVALPARAM);
    }
    let tag = u16::from_le_bytes(fmt[0..2].try_into().unwrap());
    let channels = u16::from_le_bytes(fmt[2..4].try_into().unwrap());
    let rate = u32::from_le_bytes(fmt[4..8].try_into().unwrap());
    let bits = u16::from_le_bytes(fmt[14..16].try_into().unwrap());
    if !valid_format(tag, channels, rate, bits) {
        return Ok(WAVERR_BADFORMAT);
    }
    if flags & WAVE_FORMAT_QUERY != 0 {
        return Ok(NOERROR); // só consulta: não abre
    }
    if phwo == 0 {
        return Ok(INVALPARAM);
    }
    let Some(state) = ctx.winmm_state() else {
        return Ok(NODRIVER);
    };
    // Um dispositivo só: segundo open sem WAVE_ALLOWSYNC é ALLOCATED.
    if !state.wave.is_empty() && flags & WAVE_ALLOWSYNC == 0 {
        return Ok(ALLOCATED);
    }
    state.next_wave_handle += 1;
    let handle = 0x7000_0000 + state.next_wave_handle;
    state.wave.push(WaveOutDevice {
        handle,
        rate,
        channels,
        bits,
        volume: 0xFFFF_FFFF,
        callback,
        callback_kind: flags & 0x7_0000,
        instance,
        ..Default::default()
    });
    ctx.memory_write_u32(phwo, handle)?;
    Ok(NOERROR)
}

fn wave_dev<'a>(ctx: &'a mut dyn HleContext, handle: u32) -> Option<&'a mut WaveOutDevice> {
    ctx.winmm_state()?
        .wave
        .iter_mut()
        .find(|d| d.handle == handle)
}

pub fn wave_out_prepare_header(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // waveOutPrepareHeader(hwo, pwh, cbwh)
    let (hwo, pwh) = (ctx.arg32(0)?, ctx.arg32(1)?);
    if wave_dev(ctx, hwo).is_none() {
        return Ok(INVALHANDLE);
    }
    if pwh == 0 {
        return Ok(INVALPARAM);
    }
    let flags = ctx.memory_read_u32(pwh + 16)?;
    ctx.memory_write_u32(pwh + 16, flags | WHDR_PREPARED)?;
    Ok(NOERROR)
}

pub fn wave_out_unprepare_header(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let (hwo, pwh) = (ctx.arg32(0)?, ctx.arg32(1)?);
    if wave_dev(ctx, hwo).is_none() {
        return Ok(INVALHANDLE);
    }
    if pwh == 0 {
        return Ok(INVALPARAM);
    }
    let flags = ctx.memory_read_u32(pwh + 16)?;
    if flags & WHDR_INQUEUE != 0 {
        return Ok(WAVERR_STILLPLAYING);
    }
    ctx.memory_write_u32(pwh + 16, flags & !WHDR_PREPARED)?;
    Ok(NOERROR)
}

pub fn wave_out_write(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // waveOutWrite(hwo, pwh, cbwh): enfileira o buffer com as
    // amostras decodificadas RETIDAS na fila do dispositivo. Quem
    // empurra ao mixer é o `poll`, só a parte já vencida na linha
    // do tempo virtual e nunca durante pausa — empurrar tudo aqui
    // (como antes) fazia o áudio tocar durante `waveOutPause` e
    // buffers escritos na pausa soarem na hora errada, sem como
    // recolher amostras já misturadas.
    let (hwo, pwh) = (ctx.arg32(0)?, ctx.arg32(1)?);
    if pwh == 0 {
        return Ok(INVALPARAM);
    }
    let data_ptr = ctx.memory_read_u32(pwh)?;
    let data_len = ctx.memory_read_u32(pwh + 4)?;
    let hdr_flags = ctx.memory_read_u32(pwh + 16)?;
    if hdr_flags & WHDR_PREPARED == 0 {
        return Ok(WAVERR_UNPREPARED);
    }
    // Decodifica antes de emprestar o estado (precisa do formato).
    let (channels, bits, volume) = {
        let Some(dev) = wave_dev(ctx, hwo) else {
            return Ok(INVALHANDLE);
        };
        (dev.channels, dev.bits, dev.volume)
    };
    let samples = if data_ptr != 0 && data_len > 0 {
        let len = (data_len as usize).min(8 * 1024 * 1024);
        let mut raw = vec![0u8; len];
        let _ = ctx.memory_read_buf(data_ptr, &mut raw);
        decode_pcm(&raw, channels, bits, volume)
    } else {
        Vec::new()
    };
    let now = ctx.now_micros();
    {
        let Some(dev) = wave_dev(ctx, hwo) else {
            return Ok(INVALHANDLE);
        };
        let frame_bytes = (dev.channels as u64) * (dev.bits as u64 / 8);
        let frames = if frame_bytes > 0 {
            data_len as u64 / frame_bytes
        } else {
            0
        };
        let dur_us = frames.saturating_mul(1_000_000) / dev.rate.max(1) as u64;
        // Início na linha do tempo do dispositivo: fim da fila, ou
        // agora se a fila esgotou. Pausado com fila vazia: congela
        // no instante da pausa (o restart desloca p/ o instante da
        // retomada) — nunca "agora", que já passou quando retomar.
        let start = if dev.pending.is_empty() {
            match dev.pause_start_us {
                Some(pause_start) => pause_start,
                None => now,
            }
        } else {
            dev.queued_until_us.max(now)
        };
        if dev.pending.is_empty() {
            // Fila nova: a posição recomeça aqui. Pausado, a época é
            // recuada do total pausado p/ a posição ficar 0 na pausa.
            dev.epoch_us = Some(start.saturating_sub(dev.paused_total_us));
            if dev.pause_start_us.is_none() {
                dev.paused_total_us = 0;
                dev.epoch_us = Some(start);
            }
        }
        let end = start + dur_us;
        dev.queued_until_us = end;
        dev.pending.push(WavePending {
            hdr: pwh,
            start_us: start,
            end_us: end,
            samples,
            released_frames: 0,
        });
    }
    ctx.memory_write_u32(pwh + 16, (hdr_flags | WHDR_INQUEUE) & !WHDR_DONE)?;
    Ok(NOERROR)
}

fn wave_position_ms(dev: &WaveOutDevice, now_us: u64) -> u64 {
    let Some(epoch) = dev.epoch_us else {
        return 0;
    };
    let effective_now = dev.pause_start_us.unwrap_or(now_us);
    let played_us = effective_now
        .saturating_sub(epoch)
        .saturating_sub(dev.paused_total_us);
    let queued_us = dev
        .queued_until_us
        .saturating_sub(epoch)
        .saturating_sub(dev.paused_total_us);
    played_us.min(queued_us) / 1000
}

pub fn wave_out_get_position(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // waveOutGetPosition(hwo, pmmt, cbmmt): MMTIME {wType, u}.
    let (hwo, pmmt) = (ctx.arg32(0)?, ctx.arg32(1)?);
    if pmmt == 0 {
        return Ok(INVALPARAM);
    }
    let want = ctx.memory_read_u32(pmmt)? & 0xFFFF;
    let now = ctx.now_micros();
    let Some(dev) = wave_dev(ctx, hwo) else {
        return Ok(INVALHANDLE);
    };
    let ms = wave_position_ms(dev, now);
    // TIME_MS=1, TIME_SAMPLES=2, TIME_BYTES=4; outro pedido cai p/ ms.
    let (ty, value) = match want {
        2 => (2, (ms * dev.rate as u64 / 1000) as u32),
        4 => (
            4,
            (ms * dev.rate as u64 / 1000 * dev.channels as u64 * (dev.bits as u64 / 8)) as u32,
        ),
        _ => (1, ms as u32),
    };
    ctx.memory_write_u32(pmmt, ty)?;
    ctx.memory_write_u32(pmmt + 4, value)?;
    Ok(NOERROR)
}

pub fn wave_out_pause(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hwo = ctx.arg32(0)?;
    let now = ctx.now_micros();
    let Some(dev) = wave_dev(ctx, hwo) else {
        return Ok(INVALHANDLE);
    };
    if dev.pause_start_us.is_none() {
        dev.pause_start_us = Some(now);
    }
    Ok(NOERROR)
}

pub fn wave_out_restart(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hwo = ctx.arg32(0)?;
    let now = ctx.now_micros();
    let Some(dev) = wave_dev(ctx, hwo) else {
        return Ok(INVALHANDLE);
    };
    if let Some(start) = dev.pause_start_us.take() {
        let paused = now.saturating_sub(start);
        dev.paused_total_us += paused;
        dev.queued_until_us += paused;
        for p in dev.pending.iter_mut() {
            p.start_us += paused;
            p.end_us += paused;
        }
    }
    Ok(NOERROR)
}

pub fn wave_out_reset(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // waveOutReset: para tudo, devolve os buffers (WHDR_DONE via poll
    // imediato no próximo loop) e zera a posição.
    let hwo = ctx.arg32(0)?;
    let now = ctx.now_micros();
    let Some(dev) = wave_dev(ctx, hwo) else {
        return Ok(INVALHANDLE);
    };
    for p in dev.pending.iter_mut() {
        p.end_us = now;
        // Amostras ainda retidas são descartadas: reset silencia o
        // que não tocou (só a parte já vencida e misturada soa).
        p.samples.clear();
        p.released_frames = 0;
    }
    dev.epoch_us = None;
    dev.queued_until_us = now;
    dev.paused_total_us = 0;
    dev.pause_start_us = None;
    Ok(NOERROR)
}

pub fn wave_out_close(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hwo = ctx.arg32(0)?;
    let Some(state) = ctx.winmm_state() else {
        return Ok(NODRIVER);
    };
    let Some(pos) = state.wave.iter().position(|d| d.handle == hwo) else {
        return Ok(INVALHANDLE);
    };
    if !state.wave[pos].pending.is_empty() {
        return Ok(WAVERR_STILLPLAYING);
    }
    state.wave.remove(pos);
    Ok(NOERROR)
}

pub fn wave_out_get_volume(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let (hwo, out) = (ctx.arg32(0)?, ctx.arg32(1)?);
    if out == 0 {
        return Ok(INVALPARAM);
    }
    let Some(dev) = wave_dev(ctx, hwo) else {
        return Ok(INVALHANDLE);
    };
    let v = dev.volume;
    ctx.memory_write_u32(out, v)?;
    Ok(NOERROR)
}

pub fn wave_out_set_volume(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let (hwo, v) = (ctx.arg32(0)?, ctx.arg32(1)?);
    let Some(dev) = wave_dev(ctx, hwo) else {
        return Ok(INVALHANDLE);
    };
    dev.volume = v;
    Ok(NOERROR)
}

pub fn wave_out_unsupported(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // waveOutGet/SetPitch, Get/SetPlaybackRate, BreakLoop: o
    // dispositivo virtual não os suporta (resposta honesta do Win32).
    Ok(NOTSUPPORTED)
}

/// Conclui buffers waveOut cujo fim virtual passou: `WHDR_DONE`,
/// limpa `WHDR_INQUEUE` e dispara o callback `MM_WOM_DONE`.
/// Chamado do loop principal junto de `fire_due_timers`.
pub fn poll(m: &mut Machine) {
    let now = m.now_micros();
    let mut done: Vec<(u32, u32, u32, u32, u32)> = Vec::new(); // (hdr, handle, cb, kind, instance)
                                                               // Amostras vencidas a empurrar: (samples, rate, channels, start_us).
    let mut release: Vec<(u64, Vec<i16>, u32, u16, u64)> = Vec::new();
    for dev in m.winmm.wave.iter_mut() {
        if dev.pause_start_us.is_some() {
            // Pausado: nada é liberado ao mixer nem concluído — o
            // áudio retido na fila espera o restart.
            continue;
        }
        let ch = dev.channels.max(1) as usize;
        for p in dev.pending.iter_mut() {
            if p.samples.is_empty() || now <= p.start_us {
                continue;
            }
            // Frames vencidos até agora (teto: o buffer inteiro).
            let total_frames = p.samples.len() / ch;
            let due_us = now.min(p.end_us).saturating_sub(p.start_us);
            let due_frames =
                ((due_us.saturating_mul(dev.rate as u64) / 1_000_000) as usize).min(total_frames);
            if due_frames > p.released_frames {
                let from = p.released_frames * ch;
                let to = due_frames * ch;
                let start_us = p.start_us
                    + (p.released_frames as u64).saturating_mul(1_000_000) / dev.rate.max(1) as u64;
                release.push((
                    dev.handle as u64 | 0xA000_0000,
                    p.samples[from..to].to_vec(),
                    dev.rate,
                    dev.channels,
                    start_us,
                ));
                p.released_frames = due_frames;
            }
        }
        let mut i = 0;
        while i < dev.pending.len() {
            if dev.pending[i].end_us <= now {
                let p = dev.pending.remove(i);
                done.push((
                    p.hdr,
                    dev.handle,
                    dev.callback,
                    dev.callback_kind,
                    dev.instance,
                ));
            } else {
                i += 1;
            }
        }
    }
    if emu_audio::has_global_sink() {
        for (stream_id, samples, rate, channels, start_us) in release {
            emu_audio::mixer_push(stream_id, &samples, rate, channels, 0, start_us);
        }
    }
    for (hdr, handle, callback, kind, instance) in done {
        if let Ok(flags) = m.memory_read_u32(hdr + 16) {
            let _ = m.memory_write_u32(hdr + 16, (flags | WHDR_DONE) & !WHDR_INQUEUE);
        }
        match kind {
            CALLBACK_FUNCTION if callback != 0 => {
                let _ = m.call_guest(callback, &[handle, MM_WOM_DONE, instance, hdr, 0]);
            }
            CALLBACK_WINDOW if callback != 0 => {
                m.post_msg(callback, MM_WOM_DONE, handle, hdr);
            }
            CALLBACK_EVENT if callback != 0 => {
                let _ = m.release_sync(callback, 1);
            }
            _ => {}
        }
    }
    // MCI: play que chegou ao fim vira stop na posição final.
    for dev in m.winmm.mci.iter_mut() {
        if dev.mode == MCI_MODE_PLAY {
            let pos = mci_position_ms(dev, now);
            let end = dev.play_to_ms.unwrap_or(dev.length_ms);
            if end > 0 && pos >= end {
                dev.mode = MCI_MODE_STOP;
                dev.position_base_ms = end;
                dev.play_start_us = None;
            }
        }
    }
}

// ------------------------------------------------------------------- MCI

// mciapi.h: MCI_MODE_* = MCI_STRING_OFFSET (512) + n. (Os valores
// antigos, 0x20A..0x20D, eram na verdade os MCI_DEVTYPE_*.)
const MCI_MODE_NOT_READY: u32 = 512 + 12; // 524
const MCI_MODE_STOP: u32 = 512 + 13; // 525
const MCI_MODE_PLAY: u32 = 512 + 14; // 526
const MCI_MODE_PAUSE: u32 = 512 + 17; // 529

// mciapi.h: MCI_DEVTYPE_* (lpstrDeviceType com MCI_OPEN_TYPE_ID).
const MCI_DEVTYPE_CD_AUDIO: u32 = 516;
const MCI_DEVTYPE_WAVEFORM_AUDIO: u32 = 522;
const MCI_DEVTYPE_SEQUENCER: u32 = 523;

const MCIERR_INVALID_DEVICE_ID: u32 = 257;
const MCIERR_UNRECOGNIZED_KEYWORD: u32 = 259;
const MCIERR_FILE_NOT_FOUND: u32 = 256 + 19; // MCIERR_BASE + 19
const MCIERR_DEVICE_NOT_READY: u32 = 256 + 20; // MCIERR_BASE + 20

fn mci_position_ms(dev: &MciDevice, now_us: u64) -> u64 {
    match dev.play_start_us {
        Some(start) if dev.mode == MCI_MODE_PLAY => {
            let pos = dev.position_base_ms + now_us.saturating_sub(start) / 1000;
            let end = dev.play_to_ms.unwrap_or(dev.length_ms);
            if end > 0 {
                pos.min(end)
            } else {
                pos
            }
        }
        _ => dev.position_base_ms,
    }
}

fn mci_open(
    ctx: &mut dyn HleContext,
    device_type: &str,
    element: &str,
    alias: &str,
) -> Result<u32, u32> {
    let kind = if !device_type.is_empty() {
        device_type.to_ascii_lowercase()
    } else if element.to_ascii_lowercase().ends_with(".wav") {
        "waveaudio".to_string()
    } else if element.to_ascii_lowercase().ends_with(".mid")
        || element.to_ascii_lowercase().ends_with(".rmi")
    {
        "sequencer".to_string()
    } else if element.is_empty() {
        return Err(MCIERR_INVALID_DEVICE_ID);
    } else {
        "waveaudio".to_string()
    };
    let (mut length_ms, mut rate, mut channels, mut bits) = (0u64, 0u32, 0u16, 0u16);
    if kind == "waveaudio" && !element.is_empty() {
        match read_wav(ctx, element) {
            Some((r, ch, b, data)) => {
                length_ms = wav_duration_ms(r, ch, b, data.len());
                rate = r;
                channels = ch;
                bits = b;
            }
            None => return Err(MCIERR_FILE_NOT_FOUND),
        }
    }
    let Some(state) = ctx.winmm_state() else {
        return Err(MCIERR_DEVICE_NOT_READY);
    };
    state.next_mci_id += 1;
    let id = state.next_mci_id;
    state.mci.push(MciDevice {
        id,
        alias: if alias.is_empty() {
            id.to_string()
        } else {
            alias.to_string()
        },
        kind,
        element: element.to_string(),
        mode: MCI_MODE_STOP,
        length_ms,
        wav_rate: rate,
        wav_channels: channels,
        wav_bits: bits,
        ..Default::default()
    });
    Ok(id)
}

fn mci_find<'a>(ctx: &'a mut dyn HleContext, name: &str) -> Option<&'a mut MciDevice> {
    let state = ctx.winmm_state()?;
    let by_id = name
        .parse::<u32>()
        .ok()
        .and_then(|id| state.mci.iter().position(|d| d.id == id));
    let idx = by_id.or_else(|| {
        state
            .mci
            .iter()
            .position(|d| d.alias.eq_ignore_ascii_case(name))
    })?;
    state.mci.get_mut(idx)
}

fn mci_play(ctx: &mut dyn HleContext, name: &str, from_ms: Option<u64>, to_ms: Option<u64>) -> u32 {
    let now = ctx.now_micros();
    // Coleta o que tocar antes de emprestar o estado de novo.
    let (element, kind, rate, channels, bits, from, to) = {
        let Some(dev) = mci_find(ctx, name) else {
            return MCIERR_INVALID_DEVICE_ID;
        };
        let from = from_ms.unwrap_or_else(|| mci_position_ms(dev, now));
        dev.position_base_ms = from;
        dev.play_start_us = Some(now);
        dev.play_to_ms = to_ms;
        dev.mode = MCI_MODE_PLAY;
        (
            dev.element.clone(),
            dev.kind.clone(),
            dev.wav_rate,
            dev.wav_channels,
            dev.wav_bits,
            from,
            to_ms,
        )
    };
    // waveaudio toca de verdade: empurra o trecho ao mixer.
    if kind == "waveaudio" && rate > 0 && emu_audio::has_global_sink() {
        if let Some((r, ch, b, data)) = read_wav(ctx, &element) {
            let frame = (ch as u64) * (b as u64 / 8);
            let start_byte = (from * r as u64 / 1000 * frame) as usize;
            let end_byte = to
                .map(|t| (t * r as u64 / 1000 * frame) as usize)
                .unwrap_or(data.len())
                .min(data.len());
            if start_byte < end_byte {
                let samples = decode_pcm(&data[start_byte..end_byte], ch, b, 0xFFFF_FFFF);
                if !samples.is_empty() {
                    let stream_id = 0xB000_0000u64
                        | name
                            .bytes()
                            .fold(0u64, |a, b| a.wrapping_mul(131) ^ b as u64)
                            & 0xFFFF_FFFF;
                    emu_audio::mixer_push(stream_id, &samples, r, ch, 0, now);
                }
            }
            let _ = (channels, bits);
        }
    }
    0
}

fn mci_simple(ctx: &mut dyn HleContext, name: &str, op: &str) -> u32 {
    let now = ctx.now_micros();
    if op == "close" {
        let Some(state) = ctx.winmm_state() else {
            return MCIERR_INVALID_DEVICE_ID;
        };
        let pos = state
            .mci
            .iter()
            .position(|d| d.alias.eq_ignore_ascii_case(name) || d.id.to_string() == name);
        return match pos {
            Some(i) => {
                state.mci.remove(i);
                0
            }
            None => MCIERR_INVALID_DEVICE_ID,
        };
    }
    let Some(dev) = mci_find(ctx, name) else {
        return MCIERR_INVALID_DEVICE_ID;
    };
    match op {
        "pause" => {
            dev.position_base_ms = mci_position_ms(dev, now);
            dev.play_start_us = None;
            dev.mode = MCI_MODE_PAUSE;
        }
        "resume" => {
            dev.play_start_us = Some(now);
            dev.mode = MCI_MODE_PLAY;
        }
        "stop" => {
            dev.position_base_ms = mci_position_ms(dev, now);
            dev.play_start_us = None;
            dev.mode = MCI_MODE_STOP;
        }
        _ => return MCIERR_UNRECOGNIZED_KEYWORD,
    }
    0
}

fn mci_status(ctx: &mut dyn HleContext, name: &str, item: &str) -> Result<String, u32> {
    let now = ctx.now_micros();
    let Some(dev) = mci_find(ctx, name) else {
        return Err(MCIERR_INVALID_DEVICE_ID);
    };
    // Atualiza fim de play antes de responder.
    if dev.mode == MCI_MODE_PLAY {
        let pos = mci_position_ms(dev, now);
        let end = dev.play_to_ms.unwrap_or(dev.length_ms);
        if end > 0 && pos >= end {
            dev.mode = MCI_MODE_STOP;
            dev.position_base_ms = end;
            dev.play_start_us = None;
        }
    }
    Ok(match item {
        "mode" => match dev.mode {
            MCI_MODE_PLAY => "playing".to_string(),
            MCI_MODE_PAUSE => "paused".to_string(),
            MCI_MODE_NOT_READY => "not ready".to_string(),
            _ => "stopped".to_string(),
        },
        "position" => mci_position_ms(dev, now).to_string(),
        "length" => dev.length_ms.to_string(),
        "ready" => "true".to_string(),
        "time format" => {
            if dev.time_format == 0 {
                "milliseconds".to_string()
            } else {
                dev.time_format.to_string()
            }
        }
        "number of tracks" => "1".to_string(),
        "current track" => "1".to_string(),
        _ => return Err(MCIERR_UNRECOGNIZED_KEYWORD),
    })
}

/// `mciSendStringA(lpszCommand, lpszReturnString, cchReturn, hwndCallback)`
pub fn mci_send_string_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let cmd_ptr = ctx.arg32(0)?;
    let ret_ptr = ctx.arg32(1)?;
    let ret_size = ctx.arg32(2)?;
    if cmd_ptr == 0 {
        return Ok(MCIERR_UNRECOGNIZED_KEYWORD);
    }
    let raw = ctx.memory_read_cstr(cmd_ptr, 1024)?;
    let cmd = String::from_utf8_lossy(&raw).into_owned();
    let (code, ret) = mci_string_command(ctx, &cmd);
    if ret_ptr != 0 && ret_size > 0 {
        let bytes = ret.as_bytes();
        let n = bytes.len().min(ret_size.saturating_sub(1) as usize);
        ctx.memory_write_buf(ret_ptr, &bytes[..n])?;
        ctx.memory_write_buf(ret_ptr + n as u32, &[0])?;
    }
    Ok(code)
}

fn tokenize(cmd: &str) -> Vec<String> {
    // Tokens separados por espaço; aspas agrupam (nomes de arquivo).
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in cmd.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn mci_string_command(ctx: &mut dyn HleContext, cmd: &str) -> (u32, String) {
    let toks = tokenize(cmd);
    if toks.is_empty() {
        return (MCIERR_UNRECOGNIZED_KEYWORD, String::new());
    }
    let verb = toks[0].to_ascii_lowercase();
    let arg = |i: usize| toks.get(i).cloned().unwrap_or_default();
    let kw = |name: &str| -> Option<String> {
        toks.windows(2)
            .find(|w| w[0].eq_ignore_ascii_case(name))
            .map(|w| w[1].clone())
    };
    match verb.as_str() {
        "open" => {
            // open <elemento|tipo> [type <tipo>] [alias <nome>]
            let target = arg(1);
            let ty = kw("type").unwrap_or_default();
            let alias = kw("alias").unwrap_or_default();
            let (device_type, element) = if ty.is_empty()
                && matches!(
                    target.to_ascii_lowercase().as_str(),
                    "cdaudio" | "waveaudio" | "sequencer" | "avivideo" | "mpegvideo"
                ) {
                (target.clone(), String::new())
            } else {
                (ty, target)
            };
            match mci_open(ctx, &device_type, &element, &alias) {
                Ok(id) => (0, id.to_string()),
                Err(e) => (e, String::new()),
            }
        }
        "play" => {
            let from = kw("from").and_then(|s| s.parse::<u64>().ok());
            let to = kw("to").and_then(|s| s.parse::<u64>().ok());
            (mci_play(ctx, &arg(1), from, to), String::new())
        }
        "pause" | "resume" | "stop" | "close" => (mci_simple(ctx, &arg(1), &verb), String::new()),
        "seek" => {
            let name = arg(1);
            let now = ctx.now_micros();
            let _ = now;
            let Some(dev) = mci_find(ctx, &name) else {
                return (MCIERR_INVALID_DEVICE_ID, String::new());
            };
            let pos = if toks.iter().any(|t| t.eq_ignore_ascii_case("start")) {
                0
            } else if toks.iter().any(|t| t.eq_ignore_ascii_case("end")) {
                dev.length_ms
            } else {
                kw("to").and_then(|s| s.parse::<u64>().ok()).unwrap_or(0)
            };
            dev.position_base_ms = pos;
            if dev.mode == MCI_MODE_PLAY {
                dev.play_start_us = Some(now);
            }
            (0, String::new())
        }
        "status" => {
            // status <dev> <item...> (item pode ter espaços)
            let item = toks[2..].join(" ").to_ascii_lowercase();
            match mci_status(ctx, &arg(1), &item) {
                Ok(s) => (0, s),
                Err(e) => (e, String::new()),
            }
        }
        "set" => {
            // set <dev> time format milliseconds|...
            let name = arg(1);
            let Some(dev) = mci_find(ctx, &name) else {
                return (MCIERR_INVALID_DEVICE_ID, String::new());
            };
            if cmd
                .to_ascii_lowercase()
                .contains("time format milliseconds")
            {
                dev.time_format = 0;
                (0, String::new())
            } else if cmd.to_ascii_lowercase().contains("time format") {
                // Outros formatos (tmsf/msf/hms): aceitos como estado,
                // mas posição/comprimento continuam em ms (parcial).
                dev.time_format = 1;
                (0, String::new())
            } else {
                (0, String::new()) // set audio/video on/off etc.: estado ignorado
            }
        }
        "capability" => (0, "true".to_string()),
        "info" => (0, String::new()),
        _ => (MCIERR_UNRECOGNIZED_KEYWORD, String::new()),
    }
}

/// `mciSendCommandA(IDDevice, uMsg, fdwCommand, dwParam)`
pub fn mci_send_command_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let id = ctx.arg32(0)?;
    let msg = ctx.arg32(1)?;
    let flags = ctx.arg32(2)?;
    let param = ctx.arg32(3)?;
    const MCI_OPEN: u32 = 0x803;
    const MCI_CLOSE: u32 = 0x804;
    const MCI_PLAY: u32 = 0x806;
    const MCI_SEEK: u32 = 0x807;
    const MCI_STOP: u32 = 0x808;
    const MCI_PAUSE: u32 = 0x809;
    const MCI_INFO: u32 = 0x80A;
    const MCI_GETDEVCAPS: u32 = 0x80B;
    const MCI_STATUS: u32 = 0x814;
    const MCI_SET: u32 = 0x80D;
    const MCI_RESUME: u32 = 0x855;
    let read_cstr = |ctx: &mut dyn HleContext, ptr: u32| -> String {
        if ptr == 0 {
            String::new()
        } else {
            ctx.memory_read_cstr(ptr, 512)
                .map(|s| String::from_utf8_lossy(&s).into_owned())
                .unwrap_or_default()
        }
    };
    match msg {
        MCI_OPEN => {
            // MCI_OPEN_PARMS {dwCallback, wDeviceID, lpstrDeviceType,
            // lpstrElementName, lpstrAlias}
            if param == 0 {
                return Ok(MCIERR_INVALID_DEVICE_ID);
            }
            let ty_ptr = ctx.memory_read_u32(param + 8)?;
            let el_ptr = ctx.memory_read_u32(param + 12)?;
            let al_ptr = ctx.memory_read_u32(param + 16)?;
            // MCI_OPEN_TYPE_ID: lpstrDeviceType é um id numérico, não string.
            let ty = if flags & 0x1000 != 0 {
                match ty_ptr {
                    MCI_DEVTYPE_CD_AUDIO => "cdaudio".to_string(),
                    MCI_DEVTYPE_WAVEFORM_AUDIO => "waveaudio".to_string(),
                    MCI_DEVTYPE_SEQUENCER => "sequencer".to_string(),
                    _ => String::new(),
                }
            } else {
                read_cstr(ctx, ty_ptr)
            };
            let element = read_cstr(ctx, el_ptr);
            let alias = read_cstr(ctx, al_ptr);
            match mci_open(ctx, &ty, &element, &alias) {
                Ok(new_id) => {
                    ctx.memory_write_u32(param + 4, new_id)?;
                    Ok(0)
                }
                Err(e) => Ok(e),
            }
        }
        MCI_PLAY => {
            // MCI_PLAY_PARMS {dwCallback, dwFrom, dwTo}; flags MCI_FROM/TO.
            let from = if flags & 0x4 != 0 && param != 0 {
                Some(ctx.memory_read_u32(param + 4)? as u64)
            } else {
                None
            };
            let to = if flags & 0x8 != 0 && param != 0 {
                Some(ctx.memory_read_u32(param + 8)? as u64)
            } else {
                None
            };
            Ok(mci_play(ctx, &id.to_string(), from, to))
        }
        MCI_PAUSE => Ok(mci_simple(ctx, &id.to_string(), "pause")),
        MCI_RESUME => Ok(mci_simple(ctx, &id.to_string(), "resume")),
        MCI_STOP => Ok(mci_simple(ctx, &id.to_string(), "stop")),
        MCI_CLOSE => Ok(mci_simple(ctx, &id.to_string(), "close")),
        MCI_SEEK => {
            // MCI_SEEK_PARMS {dwCallback, dwTo}; MCI_SEEK_TO_START/END.
            let to = if param != 0 {
                ctx.memory_read_u32(param + 4)? as u64
            } else {
                0
            };
            let now = ctx.now_micros();
            let Some(dev) = mci_find(ctx, &id.to_string()) else {
                return Ok(MCIERR_INVALID_DEVICE_ID);
            };
            dev.position_base_ms = if flags & 0x100 != 0 {
                0
            } else if flags & 0x200 != 0 {
                dev.length_ms
            } else {
                to
            };
            if dev.mode == MCI_MODE_PLAY {
                dev.play_start_us = Some(now);
            }
            Ok(0)
        }
        MCI_STATUS => {
            // MCI_STATUS_PARMS {dwCallback, dwReturn, dwItem, dwTrack}
            if param == 0 {
                return Ok(MCIERR_INVALID_DEVICE_ID);
            }
            let item = ctx.memory_read_u32(param + 8)?;
            let name = match item {
                1 => "length",
                2 => "position",
                3 => "number of tracks",
                4 => "mode",
                5 => "ready", // media present ~ ready aqui
                6 => "time format",
                7 => "ready",
                8 => "current track",
                _ => return Ok(MCIERR_UNRECOGNIZED_KEYWORD),
            };
            match mci_status(ctx, &id.to_string(), name) {
                Ok(s) => {
                    let v = if name == "mode" {
                        match s.as_str() {
                            "playing" => MCI_MODE_PLAY,
                            "paused" => MCI_MODE_PAUSE,
                            "not ready" => MCI_MODE_NOT_READY,
                            _ => MCI_MODE_STOP,
                        }
                    } else if name == "ready" {
                        1
                    } else if name == "time format" {
                        0
                    } else {
                        s.parse::<u32>().unwrap_or(0)
                    };
                    ctx.memory_write_u32(param + 4, v)?;
                    Ok(0)
                }
                Err(e) => Ok(e),
            }
        }
        MCI_SET => {
            // MCI_SET_PARMS {dwCallback, dwTimeFormat, dwAudio}
            if flags & 0x400 != 0 && param != 0 {
                let fmt = ctx.memory_read_u32(param + 4)?;
                if let Some(dev) = mci_find(ctx, &id.to_string()) {
                    dev.time_format = fmt;
                }
            }
            Ok(0)
        }
        MCI_GETDEVCAPS | MCI_INFO => Ok(0),
        _ => Ok(MCIERR_UNRECOGNIZED_KEYWORD),
    }
}

pub fn mci_get_error_string_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // mciGetErrorStringA(fdwError, lpszErrorText, cchErrorText) -> BOOL
    let err = ctx.arg32(0)?;
    let buf = ctx.arg32(1)?;
    let size = ctx.arg32(2)?;
    if buf == 0 || size == 0 {
        return Ok(0);
    }
    let text = match err {
        0 => "No error",
        MCIERR_INVALID_DEVICE_ID => "Invalid device ID",
        MCIERR_UNRECOGNIZED_KEYWORD => "Unrecognized keyword",
        MCIERR_FILE_NOT_FOUND => "File not found",
        MCIERR_DEVICE_NOT_READY => "Device not ready",
        _ => "MCI error",
    };
    let bytes = text.as_bytes();
    let n = bytes.len().min(size.saturating_sub(1) as usize);
    ctx.memory_write_buf(buf, &bytes[..n])?;
    ctx.memory_write_buf(buf + n as u32, &[0])?;
    Ok(1)
}

// ------------------------------------------------------------- PlaySound

pub fn play_sound_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // PlaySoundA(pszSound, hmod, fdwSound): arquivo WAV do VFS toca no
    // mixer; recurso (hmod != 0 / SND_RESOURCE) não é suportado.
    let name_ptr = ctx.arg32(0)?;
    let flags = ctx.arg32(2)?;
    if name_ptr == 0 {
        return Ok(1); // parar som corrente: nada a fazer
    }
    if flags & 0x4_0004 != 0 {
        return Ok(0); // SND_RESOURCE|SND_MEMORY: não suportado
    }
    let raw = ctx.memory_read_cstr(name_ptr, 512)?;
    let path = String::from_utf8_lossy(&raw).into_owned();
    let Some((rate, ch, bits, data)) = read_wav(ctx, &path) else {
        return Ok(0);
    };
    if emu_audio::has_global_sink() {
        let samples = decode_pcm(&data, ch, bits, 0xFFFF_FFFF);
        if !samples.is_empty() {
            let stream_id = 0xC000_0000u64
                | path
                    .bytes()
                    .fold(0u64, |a, b| a.wrapping_mul(131) ^ b as u64)
                    & 0xFFFF_FFFF;
            emu_audio::mixer_push(stream_id, &samples, rate, ch, 0, ctx.now_micros());
        }
    }
    Ok(1)
}

pub fn snd_play_sound_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // sndPlaySoundA(pszSound, fuSound): PlaySound sem hmod.
    let name_ptr = ctx.arg32(0)?;
    let flags = ctx.arg32(1)?;
    if name_ptr == 0 {
        return Ok(1);
    }
    if flags & 0x4_0004 != 0 {
        return Ok(0);
    }
    let raw = ctx.memory_read_cstr(name_ptr, 512)?;
    let path = String::from_utf8_lossy(&raw).into_owned();
    let Some((rate, ch, bits, data)) = read_wav(ctx, &path) else {
        return Ok(0);
    };
    if emu_audio::has_global_sink() {
        let samples = decode_pcm(&data, ch, bits, 0xFFFF_FFFF);
        if !samples.is_empty() {
            let stream_id = 0xC000_0000u64
                | path
                    .bytes()
                    .fold(0u64, |a, b| a.wrapping_mul(131) ^ b as u64)
                    & 0xFFFF_FFFF;
            emu_audio::mixer_push(stream_id, &samples, rate, ch, 0, ctx.now_micros());
        }
    }
    Ok(1)
}

pub fn aux_get_num_devs(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0) // sem dispositivos auxiliares/mixer (honesto)
}
