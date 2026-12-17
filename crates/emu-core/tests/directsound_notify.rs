//! Teste de integração: `IDirectSoundNotify8` — o disparo dos eventos.
//!
//! `SetNotificationPositions` registra pares (offset, evento); o poll do
//! loop principal (`dsound_poll_notifications`) sinaliza o evento quando o
//! cursor VIRTUAL de reprodução cruza o offset. O cursor virtual avança
//! com o relógio virtual (`now_micros()`); o cursor visível do
//! `GetCurrentPosition` acompanha o virtual (ver
//! `directsound_playback.rs`).
//! O buffer de teste tem 44100 bytes, PCM 44100 Hz estéreo 16-bit
//! (176400 B/s): 1 volta = 250 ms; offset 22050 = 125 ms.
//! `get_position` devolve (play, write): tocando, o write cursor vai
//! ~20 ms à frente do play (3528 bytes a 176400 B/s — latência do
//! mixer, como no DirectSound real; código de streaming calcula a
//! região livre dessa diferença); parado, os dois coincidem.

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

const SCRATCH: u32 = 0x1000_0000;
const DESC_ADDR: u32 = SCRATCH + 0x100; // DSBUFFERDESC (20 bytes)
const FMT_ADDR: u32 = SCRATCH + 0x200; // WAVEFORMATEX (18 bytes)
const OUT_ADDR: u32 = SCRATCH + 0x300; // ponteiro de saída / struct de saída
const GUID_ADDR: u32 = SCRATCH + 0x500; // GUID de 16 bytes p/ QueryInterface
const NOTIFY_ADDR: u32 = SCRATCH + 0x600; // DSBPOSITIONNOTIFY[4] (32 bytes)

const DSERR_INVALIDPARAM: u32 = 0x8878_000A;
const DSERR_INVALIDCALL: u32 = 0x8878_0032;
const DSBPN_OFFSETSTOP: u32 = 0xFFFF_FFFF;

const IID_DSNOTIFY: [u8; 16] = [
    0x83, 0x07, 0x21, 0xB0, 0xCD, 0x89, 0xD0, 0x11, 0xAF, 0x08, 0x00, 0xA0, 0xC9, 0x25,
    0xCD, 0x16,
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

fn notify_call(
    m: &mut emu_core::Machine,
    index: usize,
    this: u32,
    args: [u32; 8],
) -> (u32, u32) {
    emu_core::d3d8::dispatch(m, "IDirectSoundNotify8", index, this, &args).unwrap()
}

/// Cria um buffer com DSBUFFERDESC (PCM 44100 Hz estéreo 16-bit, 44100
/// bytes) e devolve o `this`.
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

/// `QueryInterface` do buffer para `IDirectSoundNotify8`.
fn qi_notify(m: &mut emu_core::Machine, buf: u32) -> u32 {
    m.memory_write_buf(GUID_ADDR, &IID_DSNOTIFY).unwrap();
    m.memory_write_u32(OUT_ADDR, 0).unwrap();
    let (ret, _) = dsbuf(m, 0, buf, [GUID_ADDR, OUT_ADDR, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0, "QueryInterface(IDirectSoundNotify8) deve retornar S_OK");
    let notify = m.mem.read_u32(OUT_ADDR).unwrap();
    assert_ne!(notify, 0, "QueryInterface deve devolver um objeto");
    notify
}

fn read_u32(m: &emu_core::Machine, addr: u32) -> u32 {
    m.mem.read_u32(addr).unwrap()
}

/// Escreve `entries` em NOTIFY_ADDR e chama `SetNotificationPositions`.
fn set_positions(
    m: &mut emu_core::Machine,
    notify: u32,
    entries: &[(u32, u32)],
) -> (u32, u32) {
    let mut arr = [0u8; 32];
    for (i, (offset, event)) in entries.iter().enumerate() {
        arr[i * 8..i * 8 + 4].copy_from_slice(&offset.to_le_bytes());
        arr[i * 8 + 4..i * 8 + 8].copy_from_slice(&event.to_le_bytes());
    }
    m.memory_write_buf(NOTIFY_ADDR, &arr).unwrap();
    notify_call(
        m,
        3,
        notify,
        [entries.len() as u32, NOTIFY_ADDR, 0, 0, 0, 0, 0, 0],
    )
}

/// Cria um evento Win32 (`manual_reset`, estado inicial 0) e devolve o handle.
fn create_event(m: &mut emu_core::Machine, manual_reset: bool) -> u32 {
    let h = m.create_event(manual_reset, 0);
    assert_ne!(h, 0);
    assert_eq!(m.sync_count(h), Some(0), "evento nasce não sinalizado");
    h
}

/// `true` se o evento está sinalizado (sem consumir — só para eventos
/// manual-reset; para auto-reset use `try_acquire`).
fn is_signaled(m: &emu_core::Machine, event: u32) -> bool {
    m.sync_count(event).unwrap_or(0) != 0
}

fn play(m: &mut emu_core::Machine, buf: u32, looping: bool) {
    let flags = if looping { 1 } else { 0 };
    assert_eq!(dsbuf(m, 12, buf, [0, 0, flags, 0, 0, 0, 0, 0]), (0, 3));
}

fn stop(m: &mut emu_core::Machine, buf: u32) {
    assert_eq!(dsbuf(m, 18, buf, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 0));
}

fn get_status(m: &mut emu_core::Machine, buf: u32) -> u32 {
    let (ret, n) = dsbuf(m, 9, buf, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 1));
    read_u32(m, OUT_ADDR)
}

fn get_position(m: &mut emu_core::Machine, buf: u32) -> (u32, u32) {
    let (ret, n) = dsbuf(m, 4, buf, [OUT_ADDR, OUT_ADDR + 4, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 2));
    (read_u32(m, OUT_ADDR), read_u32(m, OUT_ADDR + 4))
}

/// Avança o relógio virtual e roda o poll de notificações.
fn advance_and_poll(m: &mut emu_core::Machine, micros: u64) {
    m.advance_clock(micros);
    emu_core::d3d8::dsound_poll_notifications(m);
}

#[test]
fn dsnotify_dispara_ao_cruzar_offset() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);
    let notify = qi_notify(&mut m, buf);
    let ev = create_event(&mut m, true);
    assert_eq!(set_positions(&mut m, notify, &[(22050, ev)]), (0, 2));

    play(&mut m, buf, false);
    // 100 ms = 17640 bytes: o offset 22050 ainda não foi cruzado.
    advance_and_poll(&mut m, 100_000);
    assert!(!is_signaled(&m, ev), "offset 22050 não cruzado em 100 ms");
    // +30 ms = 130 ms = 22932 bytes: cruzou.
    advance_and_poll(&mut m, 30_000);
    assert!(is_signaled(&m, ev), "offset 22050 cruzado em 130 ms");
    // O cursor VISÍVEL acompanha o virtual: 130 ms a 176400 B/s.
    assert_eq!(get_position(&mut m, buf), (22932, 26460));
}

#[test]
fn dsnotify_offset_zero_e_multiplas_posicoes() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);
    let notify = qi_notify(&mut m, buf);
    let ev0 = create_event(&mut m, true);
    let ev1 = create_event(&mut m, true);
    let ev2 = create_event(&mut m, true);
    assert_eq!(
        set_positions(&mut m, notify, &[(0, ev0), (11025, ev1), (22050, ev2)]),
        (0, 2)
    );

    play(&mut m, buf, false);
    // 10 ms = 1764 bytes: só o offset 0 foi cruzado.
    advance_and_poll(&mut m, 10_000);
    assert!(is_signaled(&m, ev0), "offset 0 dispara no 1º avanço");
    assert!(!is_signaled(&m, ev1), "offset 11025 não cruzado em 10 ms");
    assert!(!is_signaled(&m, ev2), "offset 22050 não cruzado em 10 ms");
    // +190 ms = 200 ms = 35280 bytes: 11025 (62,5 ms) e 22050 (125 ms).
    advance_and_poll(&mut m, 190_000);
    assert!(is_signaled(&m, ev1), "offset 11025 cruzado em 200 ms");
    assert!(is_signaled(&m, ev2), "offset 22050 cruzado em 200 ms");
}

#[test]
fn dsnotify_offsetstop_no_stop() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);
    let notify = qi_notify(&mut m, buf);
    let ev_pos = create_event(&mut m, true);
    let ev_stop = create_event(&mut m, true);
    assert_eq!(
        set_positions(&mut m, notify, &[(22050, ev_pos), (DSBPN_OFFSETSTOP, ev_stop)]),
        (0, 2)
    );

    play(&mut m, buf, false);
    // 50 ms: nem o offset foi cruzado, nem houve parada.
    advance_and_poll(&mut m, 50_000);
    assert!(!is_signaled(&m, ev_pos));
    assert!(!is_signaled(&m, ev_stop), "OFFSETSTOP não dispara tocando");
    // Stop: só o OFFSETSTOP dispara (o offset 22050 não foi cruzado).
    stop(&mut m, buf);
    assert!(!is_signaled(&m, ev_pos), "offset 22050 não cruzado");
    assert!(is_signaled(&m, ev_stop), "OFFSETSTOP dispara no Stop");
    // Um 2º Stop (já parado) não dispara de novo.
    m.reset_sync(ev_stop);
    stop(&mut m, buf);
    assert!(!is_signaled(&m, ev_stop), "Stop sem transição não re-dispara");
}

#[test]
fn dsnotify_offsetstop_no_fim_sem_loop() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);
    let notify = qi_notify(&mut m, buf);
    let ev_stop = create_event(&mut m, true);
    assert_eq!(
        set_positions(&mut m, notify, &[(DSBPN_OFFSETSTOP, ev_stop)]),
        (0, 2)
    );

    // Sem loop: 1 volta = 250 ms; avançar 300 ms passa do fim.
    play(&mut m, buf, false);
    assert_eq!(get_status(&mut m, buf), 0x1);
    advance_and_poll(&mut m, 300_000);
    assert!(
        is_signaled(&m, ev_stop),
        "OFFSETSTOP dispara no fim do buffer sem loop"
    );
    assert_eq!(
        get_status(&mut m, buf),
        0,
        "sem loop o buffer para sozinho no fim (GetStatus perde PLAYING)"
    );
    // Parado, o poll não re-dispara.
    m.reset_sync(ev_stop);
    advance_and_poll(&mut m, 100_000);
    assert!(!is_signaled(&m, ev_stop), "OFFSETSTOP não re-dispara parado");
}

#[test]
fn dsnotify_loop_dispara_a_cada_volta() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);
    let notify = qi_notify(&mut m, buf);
    // Evento AUTO-reset (o padrão do streaming): cada disparo é consumido
    // por um único Wait; sem consumo, o 2º disparo seria indistinguível.
    let ev = create_event(&mut m, false);
    assert_eq!(set_positions(&mut m, notify, &[(22050, ev)]), (0, 2));

    play(&mut m, buf, true);
    // 130 ms = 22932 bytes: 1º cruzamento (125 ms).
    advance_and_poll(&mut m, 130_000);
    assert!(m.try_acquire_sync(ev), "1º disparo (volta 1)");
    assert_eq!(m.sync_count(ev), Some(0), "auto-reset consome o sinal");
    // +250 ms = 380 ms = 67032 bytes: 2º cruzamento (375 ms, volta 2).
    advance_and_poll(&mut m, 250_000);
    assert!(m.try_acquire_sync(ev), "2º disparo (volta 2)");
    // +10 ms = 390 ms: nenhum cruzamento novo (o próximo é aos 625 ms).
    advance_and_poll(&mut m, 10_000);
    assert!(!m.try_acquire_sync(ev), "sem cruzamento, sem disparo");
    assert_eq!(get_status(&mut m, buf), 0x3, "loop continua tocando");
}

#[test]
fn dsnotify_limpa_com_count_zero() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);
    let notify = qi_notify(&mut m, buf);
    let ev = create_event(&mut m, true);
    assert_eq!(set_positions(&mut m, notify, &[(22050, ev)]), (0, 2));
    assert_eq!(m.com_data(notify, 0), 1);
    // cPositionNotifies = 0, ponteiro NULL: limpa (MSDN).
    assert_eq!(
        notify_call(&mut m, 3, notify, [0, 0, 0, 0, 0, 0, 0, 0]),
        (0, 2)
    );
    assert_eq!(m.com_data(notify, 0), 0);
    play(&mut m, buf, false);
    advance_and_poll(&mut m, 200_000);
    assert!(!is_signaled(&m, ev), "nada dispara depois de limpar");
}

#[test]
fn dsnotify_parametros_invalidos() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);
    let notify = qi_notify(&mut m, buf);
    let ev = create_event(&mut m, true);
    assert_eq!(set_positions(&mut m, notify, &[(22050, ev)]), (0, 2));

    // Offset == dwBufferBytes (44100) e além: DSERR_INVALIDPARAM.
    assert_eq!(
        set_positions(&mut m, notify, &[(44100, ev)]).0,
        DSERR_INVALIDPARAM
    );
    assert_eq!(
        set_positions(&mut m, notify, &[(99999, ev)]).0,
        DSERR_INVALIDPARAM
    );
    // Ponteiro NULL com count > 0: DSERR_INVALIDPARAM.
    assert_eq!(
        notify_call(&mut m, 3, notify, [2, 0, 0, 0, 0, 0, 0, 0]).0,
        DSERR_INVALIDPARAM
    );
    // Evento NULL: DSERR_INVALIDPARAM.
    assert_eq!(
        set_positions(&mut m, notify, &[(1000, 0)]).0,
        DSERR_INVALIDPARAM
    );
    // Array não mapeado no guest: DSERR_INVALIDPARAM.
    assert_eq!(
        notify_call(&mut m, 3, notify, [1, 0x7777_0000, 0, 0, 0, 0, 0, 0]).0,
        DSERR_INVALIDPARAM
    );
    // A chamada inválida é atômica: o array antigo continua guardado.
    assert_eq!(m.com_data(notify, 0), 1);
    let copy = m.com_data(notify, 1);
    assert_eq!(read_u32(&m, copy), 22050);
    assert_eq!(read_u32(&m, copy + 4), ev);

    // Com o buffer tocando: DSERR_INVALIDCALL (MSDN: o buffer tem que
    // estar parado); depois do Stop, a mesma chamada passa.
    play(&mut m, buf, false);
    assert_eq!(
        set_positions(&mut m, notify, &[(11025, ev)]).0,
        DSERR_INVALIDCALL
    );
    assert_eq!(m.com_data(notify, 0), 1, "array antigo intacto");
    stop(&mut m, buf);
    assert_eq!(set_positions(&mut m, notify, &[(11025, ev)]), (0, 2));
    assert_eq!(m.com_data(notify, 0), 1);
}

#[test]
fn dsnotify_setcurrentposition_reancora_e_volta() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);
    let notify = qi_notify(&mut m, buf);
    let ev = create_event(&mut m, true);
    assert_eq!(set_positions(&mut m, notify, &[(1000, ev)]), (0, 2));

    play(&mut m, buf, true);
    // Pula o cursor para 40000 com o buffer tocando (loop): o cursor
    // virtual pula junto — os offsets entre o ponto antigo e o novo não
    // disparam.
    assert_eq!(dsbuf(&mut m, 13, buf, [40000, 0, 0, 0, 0, 0, 0, 0]), (0, 1));
    // 10 ms = 1764 bytes: [40000, 41764) — sem volta, sem disparo.
    advance_and_poll(&mut m, 10_000);
    assert!(!is_signaled(&m, ev));
    // +30 ms = 7056 bytes desde o salto: 47056 passa do fim (44100) e
    // volta: o offset 1000 é cruzado na volta.
    advance_and_poll(&mut m, 30_000);
    assert!(is_signaled(&m, ev), "offset 1000 cruzado após a volta");
}

#[test]
fn dsnotify_evento_auto_reset_consome_e_manual_nao() {
    let mut m = setup();
    // Auto-reset: o sinal é consumido por um único acquire.
    let auto_ev = create_event(&mut m, false);
    m.release_sync(auto_ev, 1);
    assert_eq!(m.sync_count(auto_ev), Some(1));
    assert!(m.try_acquire_sync(auto_ev));
    assert_eq!(m.sync_count(auto_ev), Some(0), "auto-reset consome");
    assert!(!m.try_acquire_sync(auto_ev));
    // Manual-reset: o sinal permanece até ResetEvent.
    let manual_ev = create_event(&mut m, true);
    m.release_sync(manual_ev, 1);
    assert!(m.try_acquire_sync(manual_ev));
    assert_eq!(m.sync_count(manual_ev), Some(1), "manual-reset permanece");
    assert!(m.try_acquire_sync(manual_ev));
    assert!(m.reset_sync(manual_ev));
    assert_eq!(m.sync_count(manual_ev), Some(0));
}

#[test]
fn dsnotify_reregistro_libera_copia_guest_antiga() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);
    let notify = qi_notify(&mut m, buf);
    let ev1 = create_event(&mut m, true);
    let ev2 = create_event(&mut m, true);
    let ev3 = create_event(&mut m, true);

    // 1º registro: 2 entradas (16 bytes de cópia guest).
    assert_eq!(
        set_positions(&mut m, notify, &[(22050, ev1), (11025, ev2)]),
        (0, 2)
    );
    let block1 = m.com_data(notify, 1);
    assert_ne!(block1, 0, "1º registro guarda a cópia guest");
    assert!(m.is_live_alloc(block1), "cópia do 1º registro está viva");

    // Re-registro: a cópia antiga é liberada e a nova a substitui.
    assert_eq!(set_positions(&mut m, notify, &[(11025, ev3)]), (0, 2));
    let block2 = m.com_data(notify, 1);
    assert_ne!(block2, 0, "re-registro guarda a cópia nova");
    assert!(!m.is_live_alloc(block1), "cópia do 1º registro foi liberada");
    assert!(m.is_live_alloc(block2), "cópia do re-registro está viva");
    assert_eq!(m.com_data(notify, 0), 1);
    assert_eq!(read_u32(&m, block2), 11025);
    assert_eq!(read_u32(&m, block2 + 4), ev3);

    // Só o array novo dispara (o antigo foi substituído, não apenas
    // esquecido): 200 ms cruza 11025 e 22050.
    play(&mut m, buf, false);
    advance_and_poll(&mut m, 200_000);
    assert!(!is_signaled(&m, ev1), "array antigo não dispara mais");
    assert!(!is_signaled(&m, ev2), "array antigo não dispara mais");
    assert!(is_signaled(&m, ev3), "só o array novo dispara");
    stop(&mut m, buf);

    // count==0: limpa e libera a cópia do re-registro.
    assert_eq!(
        notify_call(&mut m, 3, notify, [0, 0, 0, 0, 0, 0, 0, 0]),
        (0, 2)
    );
    assert_eq!(m.com_data(notify, 0), 0);
    assert_eq!(m.com_data(notify, 1), 0, "slot da cópia zerado ao limpar");
    assert!(!m.is_live_alloc(block2), "cópia do re-registro foi liberada");
}

#[test]
fn dsnotify_qi_reutiliza_objeto() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);
    let n1 = qi_notify(&mut m, buf);
    let n2 = qi_notify(&mut m, buf);
    assert_eq!(n1, n2, "2º QueryInterface devolve o mesmo Notify");
    let refcount = m
        .com
        .objects
        .iter()
        .find(|o| o.this == n1)
        .map(|o| o.refcount);
    assert_eq!(refcount, Some(2), "QI dá AddRef no objeto reutilizado");
    // Um único array: o 2º SetNotificationPositions substitui o 1º.
    let ev1 = create_event(&mut m, true);
    let ev2 = create_event(&mut m, true);
    assert_eq!(set_positions(&mut m, n1, &[(22050, ev1)]), (0, 2));
    assert_eq!(set_positions(&mut m, n2, &[(11025, ev2)]), (0, 2));
    assert_eq!(m.com_data(n1, 0), 1);
    play(&mut m, buf, false);
    advance_and_poll(&mut m, 200_000);
    assert!(!is_signaled(&m, ev1), "array antigo substituído");
    assert!(is_signaled(&m, ev2), "só o array novo dispara");
}

#[test]
fn dsound_posicao_avanca_sem_notify_e_congela_no_stop() {
    // O cursor avança mesmo sem nenhum Notify registrado: o vpos vive no
    // buffer, não no Notify. Sem sink instalado o áudio continua mudo.
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);

    assert_eq!(get_position(&mut m, buf), (0, 0));
    play(&mut m, buf, false);
    // 100 ms = 17640 bytes a 176400 B/s.
    advance_and_poll(&mut m, 100_000);
    assert_eq!(get_position(&mut m, buf), (17640, 21168));
    // +30 ms = 130 ms = 22932 bytes.
    advance_and_poll(&mut m, 30_000);
    assert_eq!(get_position(&mut m, buf), (22932, 26460));
    // Stop congela onde parou; o relógio andando não move mais nada.
    stop(&mut m, buf);
    assert_eq!(get_position(&mut m, buf), (22932, 22932));
    advance_and_poll(&mut m, 100_000);
    assert_eq!(get_position(&mut m, buf), (22932, 22932));
    // SetCurrentPosition(0) + Play recomeça do zero.
    assert_eq!(dsbuf(&mut m, 13, buf, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 1));
    assert_eq!(get_position(&mut m, buf), (0, 0));
    play(&mut m, buf, false);
    advance_and_poll(&mut m, 10_000);
    assert_eq!(get_position(&mut m, buf), (1764, 5292));
}

#[test]
fn dsound_posicao_em_loop_volta_no_fim() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);

    play(&mut m, buf, true);
    // 1 volta = 250 ms = 44100 bytes; 300 ms = 52920 bytes -> volta em 8820.
    advance_and_poll(&mut m, 300_000);
    assert_eq!(get_position(&mut m, buf), (8820, 12348));
    assert_eq!(get_status(&mut m, buf), 0x3, "loop continua tocando");
}

#[test]
fn dsound_posicao_para_no_fim_sem_loop() {
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);

    play(&mut m, buf, false);
    // 300 ms passa do fim (250 ms): o cursor trava em dwBufferBytes e
    // o buffer para sozinho.
    advance_and_poll(&mut m, 300_000);
    assert_eq!(get_position(&mut m, buf), (44100, 44100));
    assert_eq!(get_status(&mut m, buf), 0, "sem loop o buffer para no fim");
    // Parado, o relógio andando não move mais nada.
    advance_and_poll(&mut m, 100_000);
    assert_eq!(get_position(&mut m, buf), (44100, 44100));
}

#[test]
fn dsound_posicao_preserva_resto_sub_byte() {
    // Formato mono 8-bit 1000 Hz (1000 B/s): 1500 us = 1,5 bytes. O poll
    // avança 1 byte e guarda o resto na âncora; no próximo poll de
    // 1500 us o avanço é 2 bytes — total 3 em 3000 us, não 2 (o resto
    // não pode ser descartado a cada poll).
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let mut fmt = [0u8; 18];
    fmt[0..2].copy_from_slice(&1u16.to_le_bytes());
    fmt[2..4].copy_from_slice(&1u16.to_le_bytes());
    fmt[4..8].copy_from_slice(&1000u32.to_le_bytes());
    fmt[8..12].copy_from_slice(&1000u32.to_le_bytes());
    fmt[12..14].copy_from_slice(&1u16.to_le_bytes());
    fmt[14..16].copy_from_slice(&8u16.to_le_bytes());
    m.memory_write_buf(FMT_ADDR, &fmt).unwrap();
    m.memory_write_u32(DESC_ADDR, 20).unwrap();
    m.memory_write_u32(DESC_ADDR + 4, 0xE0).unwrap();
    m.memory_write_u32(DESC_ADDR + 8, 44100).unwrap();
    m.memory_write_u32(DESC_ADDR + 12, 0).unwrap();
    m.memory_write_u32(DESC_ADDR + 16, FMT_ADDR).unwrap();
    m.memory_write_u32(OUT_ADDR, 0).unwrap();
    let (ret, _) = ds8(&mut m, 3, ds, [DESC_ADDR, OUT_ADDR, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    let buf = m.mem.read_u32(OUT_ADDR).unwrap();

    play(&mut m, buf, false);
    advance_and_poll(&mut m, 1500);
    assert_eq!(get_position(&mut m, buf), (1, 21));
    advance_and_poll(&mut m, 1500);
    assert_eq!(get_position(&mut m, buf), (3, 23));
}

#[test]
fn dsound_posicao_sub_frame_exata_no_seek() {
    // SetCurrentPosition com byte que não é múltiplo do block_align
    // (3, num formato estéreo 16-bit de align 4): a posição não pode
    // ser arredondada para frame — o cursor é byte-exato.
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);

    assert_eq!(dsbuf(&mut m, 13, buf, [3, 0, 0, 0, 0, 0, 0, 0]), (0, 1));
    assert_eq!(get_position(&mut m, buf), (3, 3));
    play(&mut m, buf, false);
    // 1 ms = 176,4 bytes -> 176; posição exata 3 + 176 = 179.
    advance_and_poll(&mut m, 1000);
    assert_eq!(get_position(&mut m, buf), (179, 3707));
}

#[test]
fn dsound_loop_streaming_respeita_teto_de_escrita() {
    // Pré-preenchimento parcial (metade) + Play em loop = padrão
    // streaming (MSS/Madagascar): o cursor não passa dos bytes escritos
    // até o refill (Unlock tocando) escrever mais. Buffer estático em
    // loop, ao contrário, gira sem teto (testes acima).
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);

    // Lock(0, 22050) + Unlock parado: pré-preenche metade do buffer.
    let (ret, n) = dsbuf(
        &mut m,
        11,
        buf,
        [0, 22050, OUT_ADDR, OUT_ADDR + 4, OUT_ADDR + 8, OUT_ADDR + 12, 0, 0],
    );
    assert_eq!((ret, n), (0, 7));
    let p1 = read_u32(&m, OUT_ADDR);
    assert_eq!(dsbuf(&mut m, 19, buf, [p1, 22050, 0, 0, 0, 0, 0, 0]), (0, 4));

    play(&mut m, buf, true);
    // 200 ms = 35280 bytes > 22050 escritos: o cursor trava no teto.
    advance_and_poll(&mut m, 200_000);
    assert_eq!(get_position(&mut m, buf), (22050, 25578));
    // Sem refill, o relógio andando não move o cursor além do teto.
    advance_and_poll(&mut m, 100_000);
    assert_eq!(get_position(&mut m, buf), (22050, 25578));

    // Refill tocando: +22050 escritos (teto acumulado 44100).
    let (ret, n) = dsbuf(
        &mut m,
        11,
        buf,
        [22050, 22050, OUT_ADDR, OUT_ADDR + 4, OUT_ADDR + 8, OUT_ADDR + 12, 0, 0],
    );
    assert_eq!((ret, n), (0, 7));
    let p1 = read_u32(&m, OUT_ADDR);
    assert_eq!(dsbuf(&mut m, 19, buf, [p1, 22050, 0, 0, 0, 0, 0, 0]), (0, 4));
    // 100 ms = 17640 bytes a partir do teto: 22050 + 17640 = 39690.
    advance_and_poll(&mut m, 100_000);
    assert_eq!(get_position(&mut m, buf), (39690, 43218));
}

/// Lock(offset, size) + Unlock(size): escreve `size` bytes no buffer
/// (parado = pré-preenchimento; tocando = refill/reescrita).
fn lock_unlock(m: &mut emu_core::Machine, buf: u32, offset: u32, size: u32) {
    let (ret, n) = dsbuf(
        m,
        11,
        buf,
        [offset, size, OUT_ADDR, OUT_ADDR + 4, OUT_ADDR + 8, OUT_ADDR + 12, 0, 0],
    );
    assert_eq!((ret, n), (0, 7), "Lock");
    let p1 = read_u32(m, OUT_ADDR);
    assert_eq!(dsbuf(m, 19, buf, [p1, size, 0, 0, 0, 0, 0, 0]), (0, 4), "Unlock");
}

#[test]
fn dsound_loop_estatico_unlock_tocando_nao_congela() {
    // Buraco (a) da heurística: buffer estático em loop que recebe um
    // Unlock tocando DEPOIS de já ter girado além do total escrito
    // virava "streaming" com teto (44100+1000) muito atrás do vpos —
    // o poll congelava e a posição visível saltava para trás. Quem já
    // tocou além do escrito provou que o conteúdo gira sozinho:
    // continua estático, sem teto.
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);

    play(&mut m, buf, true); // sem pré-preenchimento: estático
    // 600 ms = 105840 bytes = 2 voltas + 17640.
    advance_and_poll(&mut m, 600_000);
    assert_eq!(get_position(&mut m, buf), (17640, 21168));
    // Reescrita pequena tocando (ex.: o jogo retoca um trecho).
    lock_unlock(&mut m, buf, 0, 1000);
    // +300 ms: total 158760 bytes -> volta em 26460. Sem o fix o
    // cursor congelava/saltava para o teto (45100 % 44100 = 1000).
    advance_and_poll(&mut m, 300_000);
    assert_eq!(get_position(&mut m, buf), (26460, 29988));
    // +250 ms = mais uma volta inteira: mesma posição, continua tocando.
    advance_and_poll(&mut m, 250_000);
    assert_eq!(get_position(&mut m, buf), (26460, 29988));
    assert_eq!(get_status(&mut m, buf), 0x3, "loop estático segue tocando");
}

#[test]
fn dsound_unlock_tocando_na_primeira_volta_converte_para_streaming() {
    // Decisão aceita, pinada: um Unlock tocando ainda na 1ª volta
    // (cursor aquém do total escrito) converte o buffer para
    // streaming e o teto passa a valer — é indistinguível de um
    // streaming pré-preenchido inteiro refazendo a primeira metade, e
    // esperar um 2º refill deixaria o cursor sem teto justamente
    // durante o lag do decodificador (o bug original do Madagascar).
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);

    play(&mut m, buf, true);
    advance_and_poll(&mut m, 100_000); // 17640 bytes
    lock_unlock(&mut m, buf, 0, 1000); // teto vira 44100 + 1000
    // 200 ms a mais levariam a 52920; o cursor trava no teto 45100.
    advance_and_poll(&mut m, 200_000);
    assert_eq!(get_position(&mut m, buf), (1000, 4528));
    advance_and_poll(&mut m, 100_000);
    assert_eq!(get_position(&mut m, buf), (1000, 4528), "sem refill, fica no teto");
}

#[test]
fn dsound_streaming_replay_stop_play_sem_prefill_mantem_teto() {
    // Buraco (b): streaming em replay Stop->Play sem novo
    // pré-preenchimento girava SEM teto até o 1º refill (o Play
    // reclassificava como estático porque o Stop zerou o wcap). A
    // natureza streaming sobrevive ao Stop; só um pré-preenchimento
    // inteiro novo reclassifica como estático.
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);

    lock_unlock(&mut m, buf, 0, 22050); // pré-preenche metade: streaming
    play(&mut m, buf, true);
    advance_and_poll(&mut m, 100_000); // 17640
    lock_unlock(&mut m, buf, 22050, 22050); // refill: teto 44100
    advance_and_poll(&mut m, 100_000); // 35280
    assert_eq!(get_position(&mut m, buf), (35280, 38808));

    stop(&mut m, buf);
    assert_eq!(dsbuf(&mut m, 13, buf, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 1));
    play(&mut m, buf, true); // replay SEM pré-preenchimento
    // 400 ms = 70560 bytes: com teto (1 volta = 44100) trava em 0;
    // sem teto (bug) estaria em 26460.
    advance_and_poll(&mut m, 400_000);
    assert_eq!(get_position(&mut m, buf), (0, 3528));
    advance_and_poll(&mut m, 100_000);
    assert_eq!(get_position(&mut m, buf), (0, 3528), "sem refill, fica no teto");
    // Refill retoma do teto: +22050 escritos, +100 ms = 17640 tocados.
    lock_unlock(&mut m, buf, 0, 22050);
    advance_and_poll(&mut m, 100_000);
    assert_eq!(get_position(&mut m, buf), (17640, 21168));
}

#[test]
fn dsound_streaming_replay_apos_fim_natural_mantem_teto() {
    // Variante do (b) sem Stop: a sessão streaming termina sozinha
    // (sem loop) com wcap acumulado > buffer; o replay em loop
    // continua streaming com o teto resetado para uma volta.
    let mut m = setup();
    let ds = create_ds8(&mut m);
    let buf = create_buffer(&mut m, ds);

    lock_unlock(&mut m, buf, 0, 22050);
    play(&mut m, buf, false);
    lock_unlock(&mut m, buf, 22050, 22050); // teto 44100
    lock_unlock(&mut m, buf, 0, 22050); // teto acumulado 66150
    advance_and_poll(&mut m, 300_000); // passa do fim: para sozinho
    assert_eq!(get_status(&mut m, buf) & 0x1, 0, "parou no fim sem loop");

    assert_eq!(dsbuf(&mut m, 13, buf, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 1));
    play(&mut m, buf, true);
    advance_and_poll(&mut m, 400_000); // 70560 bytes se girasse livre
    assert_eq!(get_position(&mut m, buf), (0, 3528), "teto de uma volta no replay");
}
