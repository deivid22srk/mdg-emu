//! Contrato de saída de áudio do emulador.
//!
//! O DirectSound HLE (`emu-core`) decodifica o PCM do guest para amostras
//! `i16` intercaladas e empurra para cá através de [`push_global`]. Quando
//! nenhum sink está instalado o push é um no-op barato (comportamento
//! histórico: emulador mudo) — instalar um sink é opt-in:
//!
//! * [`NullSink`] — conta frames/amostras e descarta (diagnóstico/testes);
//! * [`WavFileSink`] — grava WAV PCM 16-bit (validação headless via
//!   `EMU_AUDIO_WAV=<caminho>`, instalado por [`install_from_env`]);
//! * `AAudioSink` (crate `emu-android-jni`, só `cfg(target_os="android")`)
//!   — empurra para um ring buffer drenado pelo callback do AAudio.
//!
//! Sinks que exigem formato fixo (WAV, AAudio) convertem o que recebem com
//! [`convert_format`] (canais + resample linear) para o formato deles.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// Reexport dos contratos compartilhados (mantém a dependência em uso).
pub use emu_api as api;

// ---------------------------------------------------------------------------
// Helpers puros de amostras (sem estado)
// ---------------------------------------------------------------------------

/// Saturação `i16`: soma com clamp em [-32768, 32767].
pub fn saturating_add_i16(a: i16, b: i16) -> i16 {
    a.saturating_add(b)
}

/// Mistura `src` sobre `dst` (soma saturante), até o menor dos comprimentos.
pub fn mix_into(dst: &mut [i16], src: &[i16]) {
    for (d, s) in dst.iter_mut().zip(src.iter()) {
        *d = saturating_add_i16(*d, *s);
    }
}

/// Aplica ganho em centibéis (`DSBVOLUME_*`: 0 = máximo, -10000 = -100 dB).
/// Fator = 10^(cb/2000); arredonda e satura em `i16`.
pub fn apply_gain_db(samples: &mut [i16], centibels: i32) {
    if centibels == 0 {
        return;
    }
    let gain = 10f32.powf(centibels as f32 / 2000.0);
    for s in samples.iter_mut() {
        let v = (*s as f32 * gain).round();
        *s = v.clamp(i16::MIN as f32, i16::MAX as f32) as i16;
    }
}

/// Pan estéreo linear: `pan` em centibéis de equilíbrio (-10000 esquerda …
/// +10000 direita). Para a esquerda, só o canal direito perde; centro é
/// identidade. Só age em amostras estéreo intercaladas.
pub fn apply_pan(samples: &mut [i16], channels: u16, pan: i32) {
    if channels != 2 || pan == 0 {
        return;
    }
    let pan = pan.clamp(-10_000, 10_000) as f32 / 10_000.0;
    let (gl, gr) = if pan < 0.0 {
        (1.0, 1.0 + pan)
    } else {
        (1.0 - pan, 1.0)
    };
    for frame in samples.chunks_exact_mut(2) {
        frame[0] = (frame[0] as f32 * gl)
            .round()
            .clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        frame[1] = (frame[1] as f32 * gr)
            .round()
            .clamp(i16::MIN as f32, i16::MAX as f32) as i16;
    }
}

/// Converte o número de canais de amostras intercaladas.
/// * para 1 canal: média dos canais de origem (truncada);
/// * para 2 canais: mono é duplicado; ≥2 mantém os dois primeiros;
/// * outros destinos ≥3: repete/trunca a partir do 1º canal.
pub fn convert_channels(samples: &[i16], src_channels: u16, dst_channels: u16) -> Vec<i16> {
    if src_channels == 0 || dst_channels == 0 {
        return Vec::new();
    }
    let src = src_channels as usize;
    let frames = samples.len() / src;
    if frames == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(frames * dst_channels as usize);
    for f in 0..frames {
        let frame = &samples[f * src..(f + 1) * src];
        if dst_channels == 1 {
            let sum: i32 = frame.iter().map(|&s| s as i32).sum();
            out.push((sum / src as i32) as i16);
        } else {
            for ch in 0..dst_channels as usize {
                let v = if src == 1 {
                    frame[0]
                } else if ch < src {
                    frame[ch]
                } else {
                    frame[src - 1]
                };
                out.push(v);
            }
        }
    }
    out
}

/// Pan linear de um canal mono para estéreo: `pan` em centibéis de
/// equilíbrio (-10000 esquerda … +10000 direita), a mesma lei do
/// [`apply_pan`] (centro é identidade).
pub fn place_mono_pan(sample: i16, pan: i32) -> (i16, i16) {
    let pan = pan.clamp(-10_000, 10_000) as f32 / 10_000.0;
    let (gl, gr) = if pan < 0.0 {
        (1.0, 1.0 + pan)
    } else {
        (1.0 - pan, 1.0)
    };
    let l = (sample as f32 * gl)
        .round()
        .clamp(i16::MIN as f32, i16::MAX as f32) as i16;
    let r = (sample as f32 * gr)
        .round()
        .clamp(i16::MIN as f32, i16::MAX as f32) as i16;
    (l, r)
}

/// Conversão de canais com pan: como [`convert_channels`], mas um push
/// mono para saída estéreo respeita o pan do buffer (um buffer mono com
/// pan à esquerda só soa no canal esquerdo — sem isto dois buffers mono
/// com o mesmo conteúdo e pans opostos virariam dual-mono somado nos dois
/// canais). Para saída mono o pan é irrelevante (o downmix é a soma).
pub fn convert_channels_pan(
    samples: &[i16],
    src_channels: u16,
    dst_channels: u16,
    pan: i32,
) -> Vec<i16> {
    if src_channels == 0 || dst_channels == 0 || samples.is_empty() {
        return Vec::new();
    }
    if src_channels == 1 && dst_channels == 2 {
        let mut out = Vec::with_capacity(samples.len() * 2);
        for &s in samples {
            let (l, r) = place_mono_pan(s, pan);
            out.push(l);
            out.push(r);
        }
        return out;
    }
    if src_channels == 2 && dst_channels == 2 {
        let mut out = samples.to_vec();
        apply_pan(&mut out, 2, pan);
        return out;
    }
    convert_channels(samples, src_channels, dst_channels)
}
/// `out_frames = in_frames * dst_rate / src_rate` (piso); a última posição
/// segura o último frame (sem extrapolar). Taxas zeradas → cópia/vazio.
pub fn resample_linear(samples: &[i16], channels: u16, src_rate: u32, dst_rate: u32) -> Vec<i16> {
    if channels == 0 || samples.is_empty() || src_rate == 0 || dst_rate == 0 {
        return samples.to_vec();
    }
    if src_rate == dst_rate {
        return samples.to_vec();
    }
    let ch = channels as usize;
    let in_frames = samples.len() / ch;
    if in_frames == 0 {
        return Vec::new();
    }
    let out_frames = ((in_frames as u64 * dst_rate as u64) / src_rate as u64) as usize;
    let mut out = Vec::with_capacity(out_frames * ch);
    for i in 0..out_frames {
        // Posição de origem em frames (f64 não estoura nos tamanhos de som).
        let pos = i as f64 * src_rate as f64 / dst_rate as f64;
        let i0 = (pos.floor() as usize).min(in_frames - 1);
        let i1 = (i0 + 1).min(in_frames - 1);
        let frac = (pos - i0 as f64) as f32;
        for c in 0..ch {
            let a = samples[i0 * ch + c] as f32;
            let b = samples[i1 * ch + c] as f32;
            let v = a + (b - a) * frac;
            out.push(v.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16);
        }
    }
    out
}

/// Conversão completa de formato: canais primeiro, depois resample.
/// É o que sinks de formato fixo (WAV/AAudio) aplicam em cada push.
pub fn convert_format(
    samples: &[i16],
    src_rate: u32,
    src_channels: u16,
    dst_rate: u32,
    dst_channels: u16,
) -> Vec<i16> {
    if src_channels == 0 || dst_channels == 0 || samples.is_empty() {
        return Vec::new();
    }
    let ch = convert_channels(samples, src_channels, dst_channels);
    resample_linear(&ch, dst_channels, src_rate, dst_rate)
}

/// Conversão completa de formato com pan (ver [`convert_channels_pan`]).
pub fn convert_format_pan(
    samples: &[i16],
    src_rate: u32,
    src_channels: u16,
    pan: i32,
    dst_rate: u32,
    dst_channels: u16,
) -> Vec<i16> {
    if src_channels == 0 || dst_channels == 0 || samples.is_empty() {
        return Vec::new();
    }
    let ch = convert_channels_pan(samples, src_channels, dst_channels, pan);
    resample_linear(&ch, dst_channels, src_rate, dst_rate)
}

/// Resampler linear **com estado** para sinks de taxa fixa (AAudio/Pull).
///
/// O [`convert_format`] acima é stateless: resampleia cada push como se
/// fosse um stream independente. No caminho Android o dreno do mixer
/// empurra fatias de ~1 ms (dezenas de frames), então o arredondamento
/// `floor(in_frames * dst_rate / src_rate)` perdia uma fração de frame a
/// cada push (o stream saía ~2% mais curto/agudo que o AudioTrack/AAudio
/// consumia, causando underruns constantes) e a interpolação reiniciava a
/// fase em zero em cada push — descontinuidade a cada ~1 ms, ouvida como
/// chiadeira contínua. Este conversor preserva a fase fracionária e o
/// último frame entre chamadas: o stream de saída é contínuo e a taxa
/// média é exata, independente do tamanho dos chunks.
///
/// `convert` recebe PCM no formato de origem (já com pan aplicado pelo
/// mixer) e devolve no formato de destino (`dst_rate`, `dst_channels`).
/// Trocar taxa/canais de origem zera o estado (novo stream).
pub struct StreamConverter {
    dst_rate: u32,
    dst_channels: u16,
    src_rate: u32,
    src_channels: u16,
    /// Janela de frames de origem já convertidos para `dst_channels`.
    buf: Vec<i16>,
    /// Posição (em frames de origem, relativa a `buf[0]`) do próximo frame
    /// de saída a emitir.
    pos: f64,
}

impl StreamConverter {
    pub fn new(dst_rate: u32, dst_channels: u16) -> Self {
        Self {
            dst_rate,
            dst_channels,
            src_rate: 0,
            src_channels: 0,
            buf: Vec::new(),
            pos: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.src_rate = 0;
        self.src_channels = 0;
        self.buf.clear();
        self.pos = 0.0;
    }

    /// Converte um chunk de entrada; mantém fase/último frame entre pushes.
    pub fn convert(&mut self, samples: &[i16], src_rate: u32, src_channels: u16) -> Vec<i16> {
        if samples.is_empty()
            || src_rate == 0
            || src_channels == 0
            || self.dst_rate == 0
            || self.dst_channels == 0
        {
            return Vec::new();
        }
        if src_rate != self.src_rate || src_channels != self.src_channels {
            self.buf.clear();
            self.pos = 0.0;
            self.src_rate = src_rate;
            self.src_channels = src_channels;
        }
        let ch = self.dst_channels as usize;
        let converted = convert_channels(samples, src_channels, self.dst_channels);
        if converted.is_empty() {
            return Vec::new();
        }
        if src_rate == self.dst_rate {
            // Sem resample: o chunk inteiro sai direto (mantém o caminho
            // idêntico ao convert_format quando a taxa já bate).
            return converted;
        }
        self.buf.extend_from_slice(&converted);
        let frames = self.buf.len() / ch;
        let step = src_rate as f64 / self.dst_rate as f64;
        let mut out = Vec::with_capacity(((frames as f64 / step).ceil() as usize + 2) * ch);
        loop {
            let i0 = self.pos.floor() as usize;
            if i0 + 1 >= frames {
                break;
            }
            let frac = (self.pos - i0 as f64) as f32;
            let base0 = i0 * ch;
            let base1 = (i0 + 1) * ch;
            for c in 0..ch {
                let a = self.buf[base0 + c] as f32;
                let b = self.buf[base1 + c] as f32;
                let v = a + (b - a) * frac;
                out.push(v.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16);
            }
            self.pos += step;
        }
        // Descarta os frames já consumidos, mantendo o frame em
        // `floor(pos)` para interpolar o primeiro frame do próximo chunk.
        let keep = (self.pos.floor() as usize).min(frames.saturating_sub(1));
        if keep > 0 {
            self.buf.drain(..keep * ch);
            self.pos -= keep as f64;
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Mixer por tempo virtual
// ---------------------------------------------------------------------------

/// Teto de silêncio preenchido com zeros entre o fim da linha do tempo e
/// um push que chega muito depois (em frames de saída): sem ele, uma
/// fase silenciosa longa do jogo (ex.: 30 s virtuais entre a música e o
/// próximo SFX) inflaria a linha do tempo com megabytes de zeros — o
/// silêncio entre pushes é comprimido, como no caminho antigo (que
/// empurrava os pushes em sequência no sink sem representar o intervalo).
const MIXER_MAX_GAP_FRAMES: u64 = 5 * 48000;

/// Mixer por tempo virtual: soma (saturante) os pushes de todos os
/// buffers DirectSound numa única linha do tempo, no formato do primeiro
/// push — a semântica do DirectSound real, onde os buffers que tocam
/// juntos são SOMADOS pelo mixer do driver, não serializados.
///
/// Cada push chega com o instante virtual em que a sua reprodução começa
/// (`start_us`, relógio virtual do jogo) e é somado na posição
/// correspondente da linha do tempo; pushes do mesmo instante (ex.: o
/// jogo toca o mesmo loop em 2 buffers com 2 frames de diferença) se
/// somam em vez de saírem um depois do outro — sem isto a música sai em
/// metade do tempo e cada SFX sai 2×, e o sink recebe 2× o áudio que
/// deveria (o anel de 2 s do celular descarta ~94% do que recebe).
///
/// A linha do tempo é drenada em ordem por [`mixer_drain_until`] (o
/// poll do DirectSound drena até ~10 ms atrás do relógio virtual, para
/// que pushes duplicados do mesmo instante — que chegam com microssegundos
/// de diferença — caiam na mesma mistura antes da emissão). Sem sink
/// instalado o mixer descarta tudo (áudio mudo, como antes).
pub struct Mixer {
    rate: u32,
    channels: u16,
    timeline: VecDeque<i16>,
    /// Índice absoluto (em frames de saída) da amostra 0 da linha do
    /// tempo: o frame `f` toca no instante virtual `f * 1e6 / rate`. A
    /// posição absoluta evita deriva (cada push é posicionado pelo seu
    /// `start_us`, nunca por soma de avanços).
    start_frame: u64,
    started: bool,
}

impl Mixer {
    pub fn new() -> Self {
        Self {
            rate: 0,
            channels: 0,
            timeline: VecDeque::new(),
            start_frame: 0,
            started: false,
        }
    }

    pub fn is_started(&self) -> bool {
        self.started
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Frames ainda não drenados na linha do tempo.
    pub fn pending_frames(&self) -> u64 {
        (self.timeline.len() / self.channels.max(1) as usize) as u64
    }

    fn clear(&mut self) {
        self.timeline.clear();
        self.start_frame = 0;
        self.started = false;
        self.rate = 0;
        self.channels = 0;
    }

    /// Soma `samples` (já no formato de saída) na posição `frame`
    /// (absoluta) da linha do tempo, estendendo com zeros quando preciso.
    /// Pushes atrás do início (já drenados) perdem o prefixo sobreposto.
    /// Devolve os frames efetivamente somados.
    fn mix_at(&mut self, frame: u64, samples: &[i16]) -> u64 {
        if samples.is_empty() || self.channels == 0 {
            return 0;
        }
        let ch = self.channels as usize;
        let mut frames = samples.len() / ch;
        let mut off = 0usize; // amostras puladas no início de `samples`
        let mut frame = frame;
        if frame < self.start_frame {
            let skip = (self.start_frame - frame).min(frames as u64) as usize;
            off = skip * ch;
            frame = self.start_frame;
            frames -= skip;
            if frames == 0 {
                return 0;
            }
        }
        let rel = (frame - self.start_frame) as usize;
        // Estende com zeros até o push (capado: silêncio longo é
        // comprimido — ver MIXER_MAX_GAP_FRAMES).
        let have = self.timeline.len() / ch;
        if rel > have {
            let gap = (rel - have) as u64;
            let fill = gap.min(MIXER_MAX_GAP_FRAMES) as usize;
            self.timeline.resize((have + fill) * ch, 0);
            if gap > MIXER_MAX_GAP_FRAMES {
                // O push cai depois do preenchimento: ele é posicionado
                // no fim do trecho preenchido (o silêncio além do teto
                // é comprimido, como no caminho antigo).
                let rel = have + fill;
                let need = rel + frames;
                self.timeline.resize(need * ch, 0);
                mix_into(
                    &mut self.timeline.make_contiguous()[rel * ch..(rel + frames) * ch],
                    &samples[off..off + frames * ch],
                );
                return frames as u64;
            }
        }
        let need = rel + frames;
        if need * ch > self.timeline.len() {
            self.timeline.resize(need * ch, 0);
        }
        mix_into(
            &mut self.timeline.make_contiguous()[rel * ch..(rel + frames) * ch],
            &samples[off..off + frames * ch],
        );
        frames as u64
    }

    /// Drena os frames com instante virtual `< watermark_us` (em ordem) e
    /// devolve `(start_us, amostras)` — `None` se não há nada a drenar.
    /// O instante inicial é o da amostra 0 drenada (para o traço de áudio).
    fn drain_until(&mut self, watermark_us: u64) -> Option<(u64, Vec<i16>)> {
        if !self.started || self.rate == 0 || self.channels == 0 {
            return None;
        }
        let wm_frame = watermark_us.saturating_mul(self.rate as u64) / 1_000_000;
        if wm_frame <= self.start_frame {
            return None;
        }
        let avail = self.pending_frames();
        let take = (wm_frame - self.start_frame).min(avail);
        if take == 0 {
            return None;
        }
        let start_us = self.start_frame * 1_000_000 / self.rate as u64;
        let n = (take as usize) * self.channels as usize;
        let out: Vec<i16> = self.timeline.drain(..n).collect();
        self.start_frame += take;
        Some((start_us, out))
    }
}

static GLOBAL_MIXER: Mutex<Mixer> = Mutex::new(Mixer {
    rate: 0,
    channels: 0,
    timeline: VecDeque::new(),
    start_frame: 0,
    started: false,
});

/// Empurra amostras no mixer global, somando-as na posição do instante
/// virtual `start_us`. Sem sink instalado, descarta (mudo). Devolve os
/// frames aceitos na linha do tempo (0 se inválido/sem sink).
pub fn mixer_push(
    samples: &[i16],
    sample_rate: u32,
    channels: u16,
    pan: i32,
    start_us: u64,
) -> u64 {
    if sample_rate == 0 || channels == 0 || samples.is_empty() || !has_global_sink() {
        return 0;
    }
    let mut mixer = GLOBAL_MIXER.lock().unwrap_or_else(|e| e.into_inner());
    if !mixer.started {
        mixer.rate = sample_rate;
        mixer.channels = channels;
        mixer.start_frame = start_us.saturating_mul(sample_rate as u64) / 1_000_000;
        mixer.started = true;
    }
    let converted = convert_format_pan(
        samples,
        sample_rate,
        channels,
        pan,
        mixer.rate,
        mixer.channels,
    );
    if converted.is_empty() {
        return 0;
    }
    // Linha do tempo vazia: o próximo push ancora o início (o silêncio
    // antes dele — ex.: o título mudo — não vira zeros no WAV). Nunca
    // volta no tempo: um push atrasado (atrás do início já drenado) é
    // descartado pelo `mix_at`, não reancora a linha do tempo.
    let frame = start_us.saturating_mul(mixer.rate as u64) / 1_000_000;
    if mixer.timeline.is_empty() && frame >= mixer.start_frame {
        mixer.start_frame = frame;
    }
    mixer.mix_at(frame, &converted)
}

/// Drena do mixer global o áudio misturado com instante virtual
/// `< watermark_us` e devolve `(start_us, amostras)` — `None` se não há
/// nada a drenar. O chamador empurra as amostras ao sink (em chunks) e
/// atualiza os contadores/traço.
pub fn mixer_drain_until(watermark_us: u64) -> Option<(u64, Vec<i16>)> {
    GLOBAL_MIXER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .drain_until(watermark_us)
}

/// Drena TUDO o que está no mixer (fim de execução / troca de sink).
pub fn mixer_drain_all() -> Option<(u64, Vec<i16>)> {
    GLOBAL_MIXER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .drain_until(u64::MAX)
}

/// Formato atual do mixer (`None` antes do primeiro push).
pub fn mixer_format() -> Option<(u32, u16)> {
    let mixer = GLOBAL_MIXER.lock().unwrap_or_else(|e| e.into_inner());
    if mixer.started {
        Some((mixer.rate, mixer.channels))
    } else {
        None
    }
}

/// Frames ainda não drenados no mixer.
pub fn mixer_pending_frames() -> u64 {
    GLOBAL_MIXER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .pending_frames()
}

// ---------------------------------------------------------------------------
// Ring buffer (produtor = thread do emulador, consumidor = callback AAudio)
// ---------------------------------------------------------------------------

/// Fila circular simples de amostras `i16` intercaladas, com teto.
///
/// `push` aceita só o que cabe (o resto conta como amostra descartada);
/// `pop_into` drena até `dst.len()` amostras e zera o resto do destino
/// (silêncio) — exatamente o que um callback de áudio precisa.
pub struct RingBuffer {
    state: Mutex<RingState>,
    capacity: usize,
}

struct RingState {
    queue: VecDeque<i16>,
    dropped_samples: u64,
}

impl RingBuffer {
    pub fn new(capacity_samples: usize) -> Self {
        Self {
            state: Mutex::new(RingState {
                queue: VecDeque::with_capacity(capacity_samples),
                dropped_samples: 0,
            }),
            capacity: capacity_samples,
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len_samples(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .queue
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len_samples() == 0
    }

    pub fn dropped_samples(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .dropped_samples
    }

    pub fn clear(&self) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .queue
            .clear();
    }

    /// Empurra amostras; devolve quantas foram aceitas (o excedente é
    /// descartado e contado em [`Self::dropped_samples`]).
    pub fn push(&self, samples: &[i16]) -> usize {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let free = self.capacity.saturating_sub(st.queue.len());
        let take = samples.len().min(free);
        st.dropped_samples += (samples.len() - take) as u64;
        st.queue.extend(&samples[..take]);
        take
    }

    /// Drena até `dst.len()` amostras para `dst`; o restante é zerado.
    /// Devolve quantas amostras vieram da fila.
    pub fn pop_into(&self, dst: &mut [i16]) -> usize {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let n = dst.len().min(st.queue.len());
        for (i, s) in dst[..n].iter_mut().enumerate() {
            *s = st.queue[i];
        }
        st.queue.drain(..n);
        for s in dst[n..].iter_mut() {
            *s = 0;
        }
        n
    }
}

// ---------------------------------------------------------------------------
// Trait de sink
// ---------------------------------------------------------------------------

/// Destino de áudio do emulador em amostras PCM `i16` intercaladas.
///
/// `push_i16` pode ser chamado de qualquer thread do host (emulador); sinks
/// concretos sincronizam o próprio estado. `channels` é 1 ou 2 nos usos do
/// DirectSound HLE; `sample_rate` é a taxa de reprodução efetiva (formato
/// do buffer, ajustada por `SetFrequency`).
pub trait AudioSink: Send {
    fn push_i16(&mut self, samples: &[i16], sample_rate: u32, channels: u16);
    /// Frames (amostras por canal) aceitos desde a criação.
    fn frames_pushed(&self) -> u64 {
        0
    }
    /// Chamadas de `push_i16` com pelo menos 1 frame recebidas.
    fn pushes(&self) -> u64 {
        0
    }
    /// Persiste estado pendente (ex.: header do WAV). Default: nada.
    fn flush(&mut self) {}
}

/// Sink que conta e descarta — prova de que o caminho HLE empurra, sem saída.
#[derive(Debug, Default)]
pub struct NullSink {
    frames: u64,
    samples: u64,
    pushes: u64,
    peak: u32,
}

impl NullSink {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn samples_pushed(&self) -> u64 {
        self.samples
    }
    /// Maior |amostra| já empurrada (0 = só silêncio até agora).
    pub fn peak(&self) -> u32 {
        self.peak
    }
}

impl AudioSink for NullSink {
    fn push_i16(&mut self, samples: &[i16], sample_rate: u32, channels: u16) {
        let _ = sample_rate;
        if channels == 0 || samples.is_empty() {
            return;
        }
        self.frames += (samples.len() / channels as usize) as u64;
        self.samples += samples.len() as u64;
        self.pushes += 1;
        for &s in samples {
            let a = (s as i32).unsigned_abs();
            if a > self.peak {
                self.peak = a;
            }
        }
    }
    fn frames_pushed(&self) -> u64 {
        self.frames
    }
    fn pushes(&self) -> u64 {
        self.pushes
    }
}

// ---------------------------------------------------------------------------
// WavFileSink
// ---------------------------------------------------------------------------

fn wav_header(sample_rate: u32, channels: u16, data_bytes: u64) -> [u8; 44] {
    let mut h = [0u8; 44];
    let data32 = data_bytes.min(u32::MAX as u64) as u32;
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36u32.wrapping_add(data32)).to_le_bytes());
    h[8..12].copy_from_slice(b"WAVE");
    h[12..16].copy_from_slice(b"fmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    h[22..24].copy_from_slice(&channels.to_le_bytes());
    h[24..28].copy_from_slice(&sample_rate.to_le_bytes());
    let byte_rate = sample_rate
        .saturating_mul(channels as u32)
        .saturating_mul(2);
    h[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    h[32..34].copy_from_slice(&(channels.saturating_mul(2)).to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data32.to_le_bytes());
    h
}

/// Sink que grava WAV PCM 16-bit num arquivo (validação headless).
///
/// O formato do arquivo é o do *primeiro* push; pushes seguintes com outra
/// taxa/canais são convertidos com [`convert_format`]. O header é
/// reescrito (com os tamanhos atuais) a cada push e o arquivo é aberto sem
/// buffer, então mesmo um processo que termina sem `flush`/drop deixa um
/// WAV válido no disco. Falha de abertura/escrita vira sink mudo (conta
/// nada, não propaga erro ao guest/host).
pub struct WavFileSink {
    path: PathBuf,
    file: Option<File>,
    sample_rate: u32,
    channels: u16,
    frames: u64,
    data_bytes: u64,
    pushes: u64,
    failed: bool,
}

impl WavFileSink {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            file: None,
            sample_rate: 0,
            channels: 0,
            frames: 0,
            data_bytes: 0,
            pushes: 0,
            failed: false,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn channels(&self) -> u16 {
        self.channels
    }
    pub fn data_bytes(&self) -> u64 {
        self.data_bytes
    }
    pub fn failed(&self) -> bool {
        self.failed
    }

    fn open(&mut self) {
        match std::fs::File::create(&self.path) {
            Ok(mut f) => {
                if f.write_all(&[0u8; 44]).is_err() {
                    self.failed = true;
                    return;
                }
                let _ = f.flush();
                self.file = Some(f);
            }
            Err(_) => self.failed = true,
        }
    }

    fn patch_header(&mut self) {
        if let Some(f) = self.file.as_mut() {
            if self.sample_rate == 0 {
                return;
            }
            if f.seek(SeekFrom::Start(0)).is_ok() {
                let h = wav_header(self.sample_rate, self.channels, self.data_bytes);
                let _ = f.write_all(&h);
            }
            // Volta para o fim dos dados: o próximo push escreve em seguida.
            let _ = f.seek(SeekFrom::Start(44 + self.data_bytes));
            let _ = f.flush();
        }
    }
}

impl AudioSink for WavFileSink {
    fn push_i16(&mut self, samples: &[i16], sample_rate: u32, channels: u16) {
        if self.failed || sample_rate == 0 || channels == 0 || samples.is_empty() {
            return;
        }
        if self.file.is_none() {
            self.sample_rate = sample_rate;
            self.channels = channels;
            self.open();
            if self.failed {
                return;
            }
        }
        let converted = if sample_rate == self.sample_rate && channels == self.channels {
            samples.to_vec()
        } else {
            convert_format(
                samples,
                sample_rate,
                channels,
                self.sample_rate,
                self.channels,
            )
        };
        if converted.is_empty() {
            return;
        }
        let mut bytes = Vec::with_capacity(converted.len() * 2);
        for s in &converted {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        let Some(f) = self.file.as_mut() else {
            self.failed = true;
            return;
        };
        if f.write_all(&bytes).is_err() {
            self.failed = true;
            return;
        }
        self.data_bytes += bytes.len() as u64;
        self.frames += (converted.len() / self.channels as usize) as u64;
        self.pushes += 1;
        self.patch_header();
    }
    fn frames_pushed(&self) -> u64 {
        self.frames
    }
    fn pushes(&self) -> u64 {
        self.pushes
    }
    fn flush(&mut self) {
        self.patch_header();
    }
}

impl Drop for WavFileSink {
    fn drop(&mut self) {
        self.patch_header();
    }
}

// ---------------------------------------------------------------------------
// Sink global
// ---------------------------------------------------------------------------

static GLOBAL_SINK: Mutex<Option<Box<dyn AudioSink>>> = Mutex::new(None);
static GLOBAL_FRAMES: AtomicU64 = AtomicU64::new(0);
static GLOBAL_SAMPLES: AtomicU64 = AtomicU64::new(0);
static GLOBAL_PUSHES: AtomicU64 = AtomicU64::new(0);

/// Instala `sink` como destino global (substituindo o anterior, que é
/// descartado após `flush`). A troca de sink zera o mixer (o áudio
/// misturado pendente pertencia ao sink antigo).
pub fn set_global_sink(sink: Box<dyn AudioSink>) {
    GLOBAL_MIXER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    let old = GLOBAL_SINK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .replace(sink);
    if let Some(mut old) = old {
        old.flush();
    }
}

/// Remove e devolve o sink global (com `flush` aplicado), se houver.
/// O mixer é drenado antes (todo o áudio misturado vai ao sink) e zerado.
pub fn take_global_sink() -> Option<Box<dyn AudioSink>> {
    let fmt = mixer_format();
    if let (Some((rate, channels)), Some((_, samples))) = (fmt, mixer_drain_all()) {
        push_global(&samples, rate, channels);
    }
    GLOBAL_MIXER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    let mut sink = GLOBAL_SINK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()?;
    sink.flush();
    Some(sink)
}

pub fn has_global_sink() -> bool {
    GLOBAL_SINK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some()
}

/// Empurra amostras para o sink global. Devolve os frames de entrada
/// (0 se não há sink ou a entrada é inválida) e acumula os contadores
/// globais ([`global_frames`]/[`global_samples`]/[`global_pushes`]).
pub fn push_global(samples: &[i16], sample_rate: u32, channels: u16) -> u64 {
    if sample_rate == 0 || channels == 0 || samples.is_empty() {
        return 0;
    }
    let frames = (samples.len() / channels as usize) as u64;
    if frames == 0 {
        return 0;
    }
    let pushed = {
        let mut guard = GLOBAL_SINK.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_mut() {
            Some(sink) => {
                sink.push_i16(samples, sample_rate, channels);
                true
            }
            None => false,
        }
    };
    if !pushed {
        return 0;
    }
    GLOBAL_FRAMES.fetch_add(frames, Ordering::Relaxed);
    GLOBAL_SAMPLES.fetch_add(samples.len() as u64, Ordering::Relaxed);
    GLOBAL_PUSHES.fetch_add(1, Ordering::Relaxed);
    frames
}

/// Aplica `flush` ao sink global (ex.: no encerramento limpo): drena o
/// mixer antes, para que o áudio misturado pendente chegue ao sink.
pub fn flush_global_sink() {
    let fmt = mixer_format();
    if let (Some((rate, channels)), Some((_, samples))) = (fmt, mixer_drain_all()) {
        push_global(&samples, rate, channels);
    }
    if let Some(sink) = GLOBAL_SINK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_mut()
    {
        sink.flush();
    }
}

pub fn global_frames() -> u64 {
    GLOBAL_FRAMES.load(Ordering::Relaxed)
}
pub fn global_samples() -> u64 {
    GLOBAL_SAMPLES.load(Ordering::Relaxed)
}
pub fn global_pushes() -> u64 {
    GLOBAL_PUSHES.load(Ordering::Relaxed)
}

/// Instala um [`WavFileSink`] se `EMU_AUDIO_WAV` estiver definido e nenhum
/// sink estiver instalado. Devolve `true` se há sink ao final. Idempotente
/// (não substitui um sink já instalado) — é a fiação do `Machine::new` e do
/// caminho headless do `emu-cli` (que não precisa conhecer o crate).
pub fn install_from_env() -> bool {
    if has_global_sink() {
        return true;
    }
    let Ok(path) = std::env::var("EMU_AUDIO_WAV") else {
        return false;
    };
    let path = path.trim();
    if path.is_empty() {
        return false;
    }
    set_global_sink(Box::new(WavFileSink::new(path)));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64 as TestCounter;

    static UNIQUE: TestCounter = TestCounter::new(0);

    fn temp_wav(name: &str) -> PathBuf {
        let n = UNIQUE.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir().join(format!(
            "emu_audio_test_{}_{}_{}.wav",
            std::process::id(),
            name,
            n
        ))
    }

    #[test]
    fn null_sink_conta_frames_amostras_e_pico() {
        let mut s = NullSink::new();
        s.push_i16(&[100, -200, 300, -400], 44100, 2); // 2 frames
        assert_eq!(s.frames_pushed(), 2);
        assert_eq!(s.samples_pushed(), 4);
        assert_eq!(s.pushes(), 1);
        assert_eq!(s.peak(), 400);
        s.push_i16(&[7], 22050, 1); // 1 frame mono
        assert_eq!(s.frames_pushed(), 3);
        // Entradas inválidas não contam.
        s.push_i16(&[], 44100, 2);
        s.push_i16(&[1, 2], 44100, 0);
        assert_eq!(s.frames_pushed(), 3);
        assert_eq!(s.pushes(), 2);
    }

    #[test]
    fn helpers_mix_gain_pan() {
        assert_eq!(saturating_add_i16(30000, 10000), 32767);
        assert_eq!(saturating_add_i16(-30000, -10000), -32768);
        assert_eq!(saturating_add_i16(5, -3), 2);

        let mut dst = [30000i16, -30000, 10];
        mix_into(&mut dst, &[10000, -10000, 5, 999]);
        assert_eq!(dst, [32767, -32768, 15]);

        let mut g = [1000i16, -1000, 0];
        apply_gain_db(&mut g, 0);
        assert_eq!(g, [1000, -1000, 0]);
        apply_gain_db(&mut g, -2000); // -20 dB = fator 0.1
        assert_eq!(g, [100, -100, 0]);
        // +6 dB sobre near-max satura, não estoura.
        let mut hot = [30000i16];
        apply_gain_db(&mut hot, 600);
        assert_eq!(hot, [32767]);

        let mut st = [1000i16, 1000, 1000, 1000];
        apply_pan(&mut st, 2, -10000); // tudo à esquerda: direita zera
        assert_eq!(st, [1000, 0, 1000, 0]);
        apply_pan(&mut st, 1, -10000); // mono: não age
        assert_eq!(st, [1000, 0, 1000, 0]);
    }

    #[test]
    fn resample_e_conversao_de_canais() {
        // 4 Hz -> 2 Hz: pega frames 0 e 2.
        assert_eq!(resample_linear(&[0, 100, 200, 300], 1, 4, 2), vec![0, 200]);
        // 2 Hz -> 4 Hz: interpola e segura o último frame.
        assert_eq!(resample_linear(&[0, 100], 1, 2, 4), vec![0, 50, 100, 100]);
        assert_eq!(resample_linear(&[9, 8], 1, 44100, 44100), vec![9, 8]);

        assert_eq!(convert_channels(&[5, -7], 1, 2), vec![5, 5, -7, -7]);
        assert_eq!(convert_channels(&[100, -100, 101, 100], 2, 1), vec![0, 100]);
        assert_eq!(convert_channels(&[1, 2, 3], 0, 2), Vec::<i16>::new());

        // convert_format: mono 22050 -> estéreo 44100 (2 frames viram 4).
        let out = convert_format(&[0, 100], 22050, 1, 44100, 2);
        assert_eq!(out, vec![0, 0, 50, 50, 100, 100, 100, 100]);
    }

    #[test]
    fn ring_buffer_push_pop_overflow() {
        let ring = RingBuffer::new(4);
        assert_eq!(ring.push(&[1, 2, 3, 4, 5, 6]), 4);
        assert_eq!(ring.dropped_samples(), 2);
        assert_eq!(ring.len_samples(), 4);
        let mut dst = [9i16; 3];
        assert_eq!(ring.pop_into(&mut dst), 3);
        assert_eq!(dst, [1, 2, 3]);
        let mut dst2 = [9i16; 4];
        assert_eq!(ring.pop_into(&mut dst2), 1);
        assert_eq!(dst2, [4, 0, 0, 0]); // resto zerado (silêncio)
        assert!(ring.is_empty());
        ring.clear();
    }

    #[test]
    fn wav_file_sink_header_e_amostras() {
        let path = temp_wav("basico");
        let _ = std::fs::remove_file(&path);
        {
            let mut sink = WavFileSink::new(&path);
            sink.push_i16(&[1000, -1000, 2000, -2000], 22050, 2);
            assert_eq!(sink.frames_pushed(), 2);
            sink.flush();
        }
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(bytes.len(), 44 + 8);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 36 + 8);
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[12..16], b"fmt ");
        assert_eq!(u32::from_le_bytes(bytes[16..20].try_into().unwrap()), 16);
        assert_eq!(u16::from_le_bytes(bytes[20..22].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(bytes[22..24].try_into().unwrap()), 2);
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 22050);
        assert_eq!(
            u32::from_le_bytes(bytes[28..32].try_into().unwrap()),
            22050 * 4
        );
        assert_eq!(u16::from_le_bytes(bytes[32..34].try_into().unwrap()), 4);
        assert_eq!(u16::from_le_bytes(bytes[34..36].try_into().unwrap()), 16);
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 8);
        let samples: Vec<i16> = bytes[44..]
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(samples, vec![1000, -1000, 2000, -2000]);
    }

    #[test]
    fn wav_file_sink_converte_formato_diferente() {
        let path = temp_wav("conversao");
        let _ = std::fs::remove_file(&path);
        {
            let mut sink = WavFileSink::new(&path);
            // Primeiro push fixa: estéreo 22050 Hz.
            sink.push_i16(&[10, -10], 22050, 2);
            // Mono 44100 Hz, 4 frames -> 2 frames estéreo 22050 Hz.
            sink.push_i16(&[100, 200, 300, 400], 44100, 1);
            sink.flush();
            assert_eq!(sink.frames_pushed(), 3);
            assert_eq!(sink.sample_rate(), 22050);
            assert_eq!(sink.channels(), 2);
        }
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(bytes.len(), 44 + 3 * 4);
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 12);
        let samples: Vec<i16> = bytes[44..]
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(samples, vec![10, -10, 100, 100, 300, 300]);
    }

    #[test]
    fn stream_converter_preserva_taxa_e_fase_em_chunks_pequenos() {
        // O caminho Android empurra ~1 ms por vez (22 frames mono a
        // 22050 Hz). O conversor precisa manter a fase entre chunks:
        // DC constante não pode virar ruído e a taxa média tem que ser
        // 48000 Hz (o antigo convert_format por chunk perdia ~2%).
        let mut conv = StreamConverter::new(48000, 2);
        let mut out = Vec::new();
        let chunk = vec![1000i16; 22];
        let iters = 22050 * 10 / 22;
        for _ in 0..iters {
            out.extend(conv.convert(&chunk, 22050, 1));
        }
        assert!(out.iter().all(|&s| s == 1000), "DC constante não pode oscilar");
        let in_frames = (iters * 22) as i64;
        let expected = in_frames * 48000 / 22050;
        let frames = out.len() / 2;
        assert!(
            (frames as i64 - expected).abs() <= 4,
            "taxa média 48 kHz: {frames} frames estéreo (esperado ~{expected} para {in_frames} de entrada)"
        );
        // Mono vira estéreo com os dois canais iguais.
        for f in out.chunks_exact(2) {
            assert_eq!(f[0], f[1]);
        }
    }

    #[test]
    fn stream_converter_chunked_igual_ao_bloco_inteiro() {
        let input: Vec<i16> = (0..4410).map(|i| ((i % 100) * 200) as i16).collect();
        let mut whole = StreamConverter::new(48000, 2);
        let out_whole = whole.convert(&input, 22050, 1);
        let mut chunked = StreamConverter::new(48000, 2);
        let mut out_chunks = Vec::new();
        for part in input.chunks(22) {
            out_chunks.extend(chunked.convert(part, 22050, 1));
        }
        assert_eq!(out_whole, out_chunks);
        // Estéreo 44100 -> estéreo 48000 também mantém a fase entre chunks.
        let stereo: Vec<i16> = (0..4410).flat_map(|i| [((i % 50) * 100) as i16, -((i % 50) * 100) as i16]).collect();
        let mut a = StreamConverter::new(48000, 2);
        let whole = a.convert(&stereo, 44100, 2);
        let mut b = StreamConverter::new(48000, 2);
        let mut chunked = Vec::new();
        for part in stereo.chunks(44) {
            chunked.extend(b.convert(part, 44100, 2));
        }
        assert_eq!(whole, chunked);
    }

    #[test]
    fn stream_converter_reseta_ao_trocar_formato_de_origem() {
        let mut conv = StreamConverter::new(48000, 2);
        let first = conv.convert(&[100, 100, 100, 100], 22050, 1);
        assert!(!first.is_empty());
        // Mudar taxa/canais começa um stream novo (não mistura fase antiga).
        let second = conv.convert(&[500, 500, 500, 500], 44100, 2);
        assert_eq!(second.len(), 4);
        assert!(second.iter().all(|&s| s == 500));
    }

    /// Serializa os testes que tocam o sink global / mixer global (estado
    /// compartilhado do processo): sem isto dois testes em paralelo roubam
    /// o sink um do outro e o mixer mistura os pushes dos dois.
    static GLOBAL_STATE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn mixer_soma_pushes_do_mesmo_instante_e_drena_em_ordem() {
        let _g = GLOBAL_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = take_global_sink();
        set_global_sink(Box::new(NullSink::new()));
        // Dois pushes idênticos no mesmo instante virtual (o caso do
        // Antz: o mesmo loop em 2 buffers) somam — não saem em sequência.
        assert_eq!(
            mixer_push(&[1000, -1000, 2000, 0], 22050, 1, 0, 1_000_000),
            4
        );
        assert_eq!(
            mixer_push(&[1000, -1000, 2000, 0], 22050, 1, 0, 1_000_000),
            4
        );
        // Nada drena antes do watermark.
        assert!(mixer_drain_until(1_000_000).is_none());
        // Drena os 4 frames somados (saturante: 2000+2000=4000, sem clip).
        let (start_us, out) = mixer_drain_until(2_000_000).expect("dreno");
        assert_eq!(start_us, 1_000_000);
        assert_eq!(out, vec![2000, -2000, 4000, 0]);
        // Saturação: 30000+30000 trava em 32767.
        assert_eq!(mixer_push(&[30000, 30000], 22050, 1, 0, 2_000_000), 2);
        assert_eq!(mixer_push(&[30000, 30000], 22050, 1, 0, 2_000_000), 2);
        let (_, out) = mixer_drain_until(3_000_000).expect("dreno 2");
        assert_eq!(out, vec![32767, 32767]);
        // Push atrasado (atrás do início já drenado) é descartado.
        assert_eq!(mixer_push(&[9, 9], 22050, 1, 0, 1_000_000), 0);
        assert!(mixer_drain_until(4_000_000).is_none());
        let _ = take_global_sink();
    }

    #[test]
    fn mixer_posiciona_push_posterior_com_silencio_entre_eles() {
        let _g = GLOBAL_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = take_global_sink();
        set_global_sink(Box::new(NullSink::new()));
        // Push em t=0 (2 frames @22050Hz = ~91 us) e outro em t=1 s: o
        // segundo cai 22050 frames depois, com zeros entre eles.
        assert_eq!(mixer_push(&[100, 200], 22050, 1, 0, 0), 2);
        assert_eq!(mixer_push(&[300, 400], 22050, 1, 0, 1_000_000), 2);
        let (start_us, out) = mixer_drain_until(2_000_000).expect("dreno");
        assert_eq!(start_us, 0);
        assert_eq!(out.len(), 22052);
        assert_eq!(&out[..2], &[100, 200]);
        assert_eq!(&out[22050..], &[300, 400]);
        assert!(out[2..22050].iter().all(|&s| s == 0));
        let _ = take_global_sink();
    }

    #[test]
    fn mixer_pan_mono_para_estereo_e_resample() {
        let _g = GLOBAL_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = take_global_sink();
        set_global_sink(Box::new(NullSink::new()));
        // Primeiro push estéreo fixa o formato; um push mono com pan
        // total à esquerda só soa no canal esquerdo.
        assert_eq!(mixer_push(&[1000, 1000, 1000, 1000], 22050, 2, 0, 0), 2);
        assert_eq!(mixer_push(&[500, 500], 22050, 1, -10000, 0), 2);
        let (_, out) = mixer_drain_until(1_000_000).expect("dreno");
        // [1000+500, 1000+0, 1000+500, 1000+0]
        assert_eq!(out, vec![1500, 1000, 1500, 1000]);
        // Resample: push a 44100 Hz cai no formato 22050 Hz (metade).
        assert_eq!(mixer_push(&[10, 20, 30, 40], 44100, 1, 0, 2_000_000), 2);
        let _ = take_global_sink();
    }

    #[test]
    fn sink_global_set_push_take_e_env() {
        let _g = GLOBAL_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Único teste que toca o sink global (os demais usam instâncias).
        let _ = take_global_sink();
        let frames0 = global_frames();
        assert_eq!(push_global(&[1, 2], 44100, 1), 0, "sem sink: no-op");

        set_global_sink(Box::new(NullSink::new()));
        assert!(has_global_sink());
        assert_eq!(push_global(&[10, -20, 30], 44100, 1), 3);
        assert_eq!(global_frames(), frames0 + 3);
        let sink = take_global_sink().expect("sink instalado");
        assert_eq!(sink.frames_pushed(), 3);
        assert!(!has_global_sink());

        // EMU_AUDIO_WAV instala WavFileSink e limpa na retirada.
        let path = temp_wav("env");
        let _ = std::fs::remove_file(&path);
        std::env::set_var("EMU_AUDIO_WAV", &path);
        let installed = install_from_env();
        assert_eq!(push_global(&[1234], 22050, 1), 1);
        let taken = take_global_sink();
        std::env::remove_var("EMU_AUDIO_WAV");
        assert!(installed);
        assert!(taken.is_some());
        drop(taken);
        let meta = std::fs::metadata(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(meta.len(), 44 + 2);
        // Sem env e sem sink: não instala nada.
        assert!(!install_from_env());
    }
}

/// Savestate (ACHADO-045): linha do tempo do mixer global (formato,
/// posição absoluta e amostras ainda não drenadas). As posições são
/// no relógio virtual do guest, que o load restaura junto — o áudio
/// pendente toca no instante certo, sem salto nem repetição.
impl emu_api::snapshot::Snapshot for Mixer {
    fn snapshot_version(&self) -> u32 {
        1
    }

    fn save(
        &self,
        w: &mut dyn emu_api::snapshot::SnapshotWriter,
    ) -> emu_api::EmuResult<()> {
        w.write_u8(self.started as u8)?;
        w.write_u32(self.rate)?;
        w.write_u16(self.channels)?;
        w.write_u64(self.start_frame)?;
        w.write_u32(self.timeline.len() as u32)?;
        for s in &self.timeline {
            w.write_u16(*s as u16)?;
        }
        Ok(())
    }

    fn load(
        &mut self,
        r: &mut dyn emu_api::snapshot::SnapshotReader,
    ) -> emu_api::EmuResult<()> {
        let started = r.read_u8()? != 0;
        let rate = r.read_u32()?;
        let channels = r.read_u16()?;
        let start_frame = r.read_u64()?;
        let n = r.read_u32()?;
        // Teto: ~2 s a 48 kHz estéreo são 192k amostras; 16M é folga
        // larga p/ qualquer linha do tempo real sem aceitar absurdo.
        if n > 16 * 1024 * 1024 {
            return Err(emu_api::EmuError::Io(format!(
                "savestate: timeline do mixer absurda: {n}"
            )));
        }
        let mut timeline = VecDeque::with_capacity(n as usize);
        for _ in 0..n {
            timeline.push_back(r.read_u16()? as i16);
        }
        *self = Mixer {
            rate,
            channels,
            timeline,
            start_frame,
            started,
        };
        Ok(())
    }
}

/// Grava o mixer global (ver `impl Snapshot for Mixer`).
pub fn mixer_snapshot_save(
    w: &mut dyn emu_api::snapshot::SnapshotWriter,
) -> emu_api::EmuResult<()> {
    use emu_api::snapshot::Snapshot;
    GLOBAL_MIXER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .save(w)
}

/// Restaura o mixer global. Decodifica num mixer temporário primeiro:
/// payload inválido não apaga o áudio pendente vivo.
pub fn mixer_snapshot_load(
    r: &mut dyn emu_api::snapshot::SnapshotReader,
) -> emu_api::EmuResult<()> {
    use emu_api::snapshot::Snapshot;
    let mut tmp = Mixer::new();
    tmp.load(r)?;
    *GLOBAL_MIXER.lock().unwrap_or_else(|e| e.into_inner()) = tmp;
    Ok(())
}

/// Limpa o mixer global (pressão de memória / troca de sessão).
pub fn mixer_clear() {
    GLOBAL_MIXER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}
