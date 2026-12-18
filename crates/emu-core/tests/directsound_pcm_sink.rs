//! Teste de integração: o PCM que o jogo escreve via `Lock`/`Unlock` do
//! DirectSound chega ao sink `emu-audio`, o `GetCurrentPosition` avança
//! com o relógio virtual e o `DuplicateSoundBuffer` toca sem Lock/Unlock.
//!
//! Ao contrário de `directsound_playback.rs` (que testa o estado guardado
//! pelos métodos), aqui o sink é o objeto do teste (`NullSink`, que conta
//! frames) e a posição anda com `advance_clock` + poll — o modelo do
//! celular (cursor virtual no buffer, sem engine). Um único `#[test]`
//! sequencial — o sink global é compartilhado no processo.

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

const SCRATCH: u32 = 0x1000_0000;
const DESC_ADDR: u32 = SCRATCH + 0x100; // DSBUFFERDESC (20 bytes)
const FMT_ADDR: u32 = SCRATCH + 0x200; // WAVEFORMATEX (18 bytes)
const OUT_ADDR: u32 = SCRATCH + 0x300; // ponteiro de saída / struct de saída
const OUT2_ADDR: u32 = SCRATCH + 0x400; // segundo ponteiro de saída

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

fn get_position(m: &mut emu_core::Machine, buf: u32) -> (u32, u32) {
    let (ret, n) = dsbuf(m, 4, buf, [OUT_ADDR, OUT2_ADDR, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 2));
    (read_u32(m, OUT_ADDR), read_u32(m, OUT2_ADDR))
}

fn get_status(m: &mut emu_core::Machine, buf: u32) -> u32 {
    let (ret, n) = dsbuf(m, 9, buf, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 1));
    read_u32(m, OUT_ADDR)
}

/// Avança o relógio virtual e roda o poll de notificações/posição.
fn advance_and_poll(m: &mut emu_core::Machine, micros: u64) {
    m.advance_clock(micros);
    emu_core::d3d8::dsound_poll_notifications(m);
}

#[test]
fn dsound_pcm_chega_ao_sink_e_posicao_avanca() {
    let _ = emu_audio::take_global_sink();
    emu_audio::set_global_sink(Box::new(emu_audio::NullSink::new()));

    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);

    // --- Lock(0, 4096) → escreve 1024 frames de rampa no bloco ---
    let (ret, n) = dsbuf(
        &mut m,
        11,
        buf,
        [0, 4096, OUT_ADDR, OUT2_ADDR, OUT_ADDR + 8, OUT2_ADDR + 8, 0, 0],
    );
    assert_eq!((ret, n), (0, 7));
    let p1 = read_u32(&m, OUT_ADDR);
    assert_ne!(p1, 0);
    assert_eq!(read_u32(&m, OUT2_ADDR), 4096);

    let mut pcm = Vec::with_capacity(4096);
    for i in 0..1024i16 {
        pcm.extend_from_slice(&(1000 + i).to_le_bytes()); // L
        pcm.extend_from_slice(&(-(1000 + i)).to_le_bytes()); // R
    }
    m.memory_write_buf(p1, &pcm).unwrap();

    // --- Unlock entrega o PCM ao snapshot (sem Play, nada é empurrado) ---
    assert_eq!(dsbuf(&mut m, 19, buf, [p1, 4096, 0, 0, 0, 0, 0, 0]), (0, 4));
    assert_eq!(m.audio_frames_pushed, 0);
    assert_eq!(m.audio_pushes, 0);
    assert_eq!(get_position(&mut m, buf), (0, 0));

    // --- Play: os 1024 frames chegam ao sink (via dreno do mixer) ---
    assert_eq!(dsbuf(&mut m, 12, buf, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 3));
    emu_core::d3d8::dsbuf_flush_mixer(&mut m);
    assert_eq!(m.audio_frames_pushed, 1024);
    assert_eq!(m.audio_pushes, 1);

    // --- A posição avança com o relógio virtual: 11610 us = 2048 bytes ---
    advance_and_poll(&mut m, 11_610);
    assert_eq!(get_position(&mut m, buf), (2048, 5576));
    advance_and_poll(&mut m, 11_610);
    assert_eq!(get_position(&mut m, buf), (4096, 7624));

    // --- Sem loop, o buffer para sozinho no fim (44100 bytes) ---
    advance_and_poll(&mut m, 300_000);
    assert_eq!(get_position(&mut m, buf), (44100, 44100));
    assert_eq!(get_status(&mut m, buf), 0, "sem loop o buffer para no fim");
    advance_and_poll(&mut m, 100_000);
    assert_eq!(get_position(&mut m, buf), (44100, 44100));

    // --- DuplicateSoundBuffer: o duplicado toca sem Lock/Unlock ---
    // (o original parou no fim: o duplicado herda a posição 44100, então
    // volta o cursor a 0 antes do Play, como o jogo faria).
    let (ret, _) = ds8(&mut m, 5, ds, [buf, OUT_ADDR, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let dup = read_u32(&m, OUT_ADDR);
    assert_ne!(dup, 0);
    assert_ne!(dup, buf);
    assert_eq!(dsbuf(&mut m, 13, dup, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 1));
    assert_eq!(dsbuf(&mut m, 12, dup, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 3));
    emu_core::d3d8::dsbuf_flush_mixer(&mut m);
    assert_eq!(m.audio_frames_pushed, 2048);
    assert_eq!(m.audio_pushes, 2);

    // --- Stop congela: mesmo com o relógio andando, a posição não anda ---
    // O relógio avança 30 ms entre o Play do duplicado e o replay do
    // original: sem isto os dois Plays cairiam no mesmo instante virtual
    // e o mixer os somaria (o correto para dois buffers tocando juntos),
    // e o replay não contaria como 1024 frames separados.
    advance_and_poll(&mut m, 30_000);
    assert_eq!(dsbuf(&mut m, 13, buf, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 1));
    assert_eq!(dsbuf(&mut m, 12, buf, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 3));
    advance_and_poll(&mut m, 10_000);
    assert_eq!(get_position(&mut m, buf), (1764, 5292));
    assert_eq!(dsbuf(&mut m, 18, buf, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 0));
    assert_eq!(get_position(&mut m, buf), (1764, 1764));
    advance_and_poll(&mut m, 100_000);
    assert_eq!(get_position(&mut m, buf), (1764, 1764));

    // --- Loop: a volta depois da primeira volta volta ao sink ---
    // (a música do Antz é um loop de 10,77 s: sem o re-push, o sink só
    // recebia o Play e a música tocava uma vez e calava — o resto da
    // corrida ficava só com SFX esparsos e o ring do celular esvaziava.)
    let loop_buf = create_buffer(&mut m, ds);
    let (ret, n) = dsbuf(
        &mut m,
        11,
        loop_buf,
        [0, 44100, OUT_ADDR, OUT2_ADDR, OUT_ADDR + 8, OUT2_ADDR + 8, 0, 0],
    );
    assert_eq!((ret, n), (0, 7));
    let p1 = read_u32(&m, OUT_ADDR);
    assert_eq!(read_u32(&m, OUT2_ADDR), 44100);
    let mut pcm = Vec::with_capacity(44100);
    for i in 0..11025i16 {
        pcm.extend_from_slice(&(2000 + (i % 1000)).to_le_bytes());
        pcm.extend_from_slice(&(-(2000 + (i % 1000))).to_le_bytes());
    }
    m.memory_write_buf(p1, &pcm).unwrap();
    assert_eq!(
        dsbuf(&mut m, 19, loop_buf, [p1, 44100, 0, 0, 0, 0, 0, 0]),
        (0, 4)
    );
    // Play com DSBPLAY_LOOPING: empurra a janela de lookahead (150 ms);
    // o flush de fim de execução completa a volta corrente (11025).
    assert_eq!(
        dsbuf(&mut m, 12, loop_buf, [0, 0, 1, 0, 0, 0, 0, 0]),
        (0, 3)
    );
    emu_core::d3d8::dsbuf_flush_mixer(&mut m);
    assert_eq!(m.audio_frames_pushed, 3072 + 11025);
    // 5 pushes: os 3 Plays (1 cada) + o Play do loop em 2 chunks (o
    // dreno fatia em 8192 frames; 11025 frames = 8192 + 2833).
    assert_eq!(m.audio_pushes, 5);
    // 30 polls de 10 ms = 300 ms: o poll empurra até vpos+150 ms de
    // lookahead e o dreno emite com pré-buffer de 120 ms — a 2ª volta
    // inteira (11025 frames) acaba empurrada (lookahead + flush de
    // fim de execução completa a volta corrente). Antes (dreno 10 ms
    // atrás, sem lookahead) só 2205 frames da 2ª volta chegavam.
    for _ in 0..30 {
        advance_and_poll(&mut m, 10_000);
    }
    assert_eq!(get_position(&mut m, loop_buf), (8820, 12348));
    emu_core::d3d8::dsbuf_flush_mixer(&mut m);
    assert_eq!(m.audio_frames_pushed, 3072 + 11025 + 11025);
    assert_eq!(m.audio_pushes, 23); // 5 + drenos do pré-buffer/flush

    // O sink recebeu os 3 Plays (1024 frames cada) + 2 voltas do loop.
    let sink = emu_audio::take_global_sink().expect("sink do teste");
    assert_eq!(sink.frames_pushed(), 3072 + 11025 + 11025);

    // --- SetFrequency manda no cursor (H4): metade da taxa, metade
    // dos bytes em 100 ms (8820, não 17640 do formato). ---
    emu_audio::set_global_sink(Box::new(emu_audio::NullSink::new()));
    // Para o loop da seção anterior p/ não poluir as contagens abaixo.
    assert_eq!(
        dsbuf(&mut m, 18, loop_buf, [0, 0, 0, 0, 0, 0, 0, 0]),
        (0, 0)
    );
    let freq_buf = create_buffer(&mut m, ds);
    assert_eq!(
        dsbuf(&mut m, 17, freq_buf, [22050, 0, 0, 0, 0, 0, 0, 0]),
        (0, 1)
    );
    assert_eq!(
        dsbuf(&mut m, 12, freq_buf, [0, 0, 1, 0, 0, 0, 0, 0]),
        (0, 3)
    );
    advance_and_poll(&mut m, 100_000);
    let (pos, _) = get_position(&mut m, freq_buf);
    assert_eq!(
        pos, 8820,
        "cursor devia andar na frequência do SetFrequency"
    );
    assert_eq!(
        dsbuf(&mut m, 18, freq_buf, [0, 0, 0, 0, 0, 0, 0, 0]),
        (0, 0)
    );

    // --- Stop recolhe o futuro (H2): depois do Stop, no máximo o
    // lookahead já empurrado (150 ms = 6615 frames) ainda drena —
    // não o buffer inteiro tocando por cima do próximo som. ---
    let stop_buf = create_buffer(&mut m, ds);
    let (ret, _) = dsbuf(
        &mut m,
        11,
        stop_buf,
        [
            0,
            44100,
            OUT_ADDR,
            OUT2_ADDR,
            OUT_ADDR + 8,
            OUT2_ADDR + 8,
            0,
            0,
        ],
    );
    assert_eq!(ret, 0);
    let p1 = read_u32(&m, OUT_ADDR);
    m.memory_write_buf(p1, &vec![7u8; 44100]).unwrap();
    assert_eq!(
        dsbuf(&mut m, 19, stop_buf, [p1, 44100, 0, 0, 0, 0, 0, 0]),
        (0, 4)
    );
    assert_eq!(
        dsbuf(&mut m, 12, stop_buf, [0, 0, 1, 0, 0, 0, 0, 0]),
        (0, 3)
    );
    for _ in 0..10 {
        advance_and_poll(&mut m, 10_000);
    }
    assert_eq!(
        dsbuf(&mut m, 18, stop_buf, [0, 0, 0, 0, 0, 0, 0, 0]),
        (0, 0)
    );
    let frames_at_stop = m.audio_frames_pushed;
    for _ in 0..100 {
        advance_and_poll(&mut m, 10_000);
    }
    let tail = m.audio_frames_pushed - frames_at_stop;
    assert!(
        tail <= 6615 + 441,
        "rabo pós-Stop devia ser ≤~150 ms, foi {tail} frames"
    );

    // --- Lock por buffer (H4): dois buffers travados ao mesmo tempo
    // têm blocos distintos e o Unlock do primeiro não é invalidado
    // pelo Lock maior do segundo. ---
    let lock_a = create_buffer(&mut m, ds);
    let lock_b = create_buffer(&mut m, ds);
    assert_eq!(
        dsbuf(
            &mut m,
            11,
            lock_a,
            [
                0,
                4096,
                OUT_ADDR,
                OUT2_ADDR,
                OUT_ADDR + 8,
                OUT2_ADDR + 8,
                0,
                0
            ]
        )
        .0,
        0
    );
    let pa = read_u32(&m, OUT_ADDR);
    assert_eq!(
        dsbuf(
            &mut m,
            11,
            lock_b,
            [
                0,
                8192,
                OUT_ADDR,
                OUT2_ADDR,
                OUT_ADDR + 8,
                OUT2_ADDR + 8,
                0,
                0
            ]
        )
        .0,
        0
    );
    let pb = read_u32(&m, OUT_ADDR);
    assert_ne!(pa, pb, "bloco de Lock não pode ser compartilhado");
    assert_eq!(
        dsbuf(&mut m, 19, lock_a, [pa, 4096, 0, 0, 0, 0, 0, 0]),
        (0, 4)
    );
    assert_eq!(
        dsbuf(&mut m, 19, lock_b, [pb, 8192, 0, 0, 0, 0, 0, 0]),
        (0, 4)
    );

    let _ = emu_audio::take_global_sink();
}
