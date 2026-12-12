//! Testes de integração: ole32/winmm lote 6 — `CoInitialize`/
//! `CoUninitialize` (contador), `CoCreateInstance` (classes + erros),
//! `timeBeginPeriod`/`timeEndPeriod` (resolução pedida),
//! `mmioSetInfo` (validação).
//!
//! Os statics (`COM_INIT_COUNT`, `TIMER_PERIODS`) são globais por
//! processo — rodar com `--test-threads=1`, como nos testes de input.

use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000;

fn new_machine() -> emu_core::Machine {
    let mut m = emu_core::Machine::new().unwrap();
    m.mem
        .map_region(
            STACK,
            0x3000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.mem
        .map_region(
            SCRATCH,
            0x3000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, STACK);
    m
}

/// Chama um handler HLE com os argumentos na pilha ([ret][args...]).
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

const CLSID_EAX: [u8; 16] = [
    0x71, 0x5E, 0x98, 0xEF, 0xC7, 0xD5, 0xD4, 0x42, 0xBA, 0x4D, 0x2D, 0x07, 0x3E, 0x2E, 0x96, 0xF4,
];
const CLSID_DIRECTSOUND: [u8; 16] = [
    0x46, 0xD9, 0xD4, 0x47, 0xE8, 0x62, 0xCF, 0x11, 0x93, 0xBC, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const CLSID_FILTER_GRAPH: [u8; 16] = [
    0xB3, 0xEB, 0x36, 0xE4, 0x4F, 0x52, 0xCE, 0x11, 0x9F, 0x53, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70,
];
const IID_IGRAPHBUILDER: [u8; 16] = [
    0xA9, 0x68, 0xA8, 0x56, 0xD4, 0x0A, 0xCE, 0x11, 0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70,
];
const IID_IUNKNOWN: [u8; 16] = [
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

#[test]
fn co_initialize_uninitialize_counts() {
    let mut m = new_machine();
    assert_eq!(call(&mut m, "ole32.dll", "CoInitialize", &[0]), 0); // S_OK (primeira)
    assert_eq!(call(&mut m, "ole32.dll", "CoInitialize", &[0]), 1); // S_FALSE (já iniciado)
    assert_eq!(call(&mut m, "ole32.dll", "CoInitialize", &[0x1234]), 0x8007_0057); // E_INVALIDARG
    assert_eq!(call(&mut m, "ole32.dll", "CoUninitialize", &[]), 0);
    assert_eq!(call(&mut m, "ole32.dll", "CoUninitialize", &[]), 0);
    assert_eq!(call(&mut m, "ole32.dll", "CoUninitialize", &[]), 0); // satura em 0
    assert_eq!(call(&mut m, "ole32.dll", "CoInitialize", &[0]), 0); // de novo a primeira
    assert_eq!(call(&mut m, "ole32.dll", "CoUninitialize", &[]), 0);
}

#[test]
fn co_create_instance_classes_and_errors() {
    let mut m = new_machine();
    // CoCreateInstance(rclsid, pUnkOuter, dwClsContext, riid, ppv).
    let mut create = |m: &mut emu_core::Machine, clsid: &[u8; 16], riid: &[u8; 16], outer: u32| -> (u32, u32) {
        m.mem.write(SCRATCH, clsid).unwrap();
        m.mem.write(SCRATCH + 0x20, riid).unwrap();
        let hr = call(
            m,
            "ole32.dll",
            "CoCreateInstance",
            &[SCRATCH, outer, 1, SCRATCH + 0x20, SCRATCH + 0x40],
        );
        (hr, m.mem.read_u32(SCRATCH + 0x40).unwrap())
    };
    let (hr, obj) = create(&mut m, &CLSID_EAX, &IID_IUNKNOWN, 0);
    assert_eq!(hr, 0);
    assert_ne!(obj, 0);
    let (hr, obj) = create(&mut m, &CLSID_DIRECTSOUND, &IID_IUNKNOWN, 0);
    assert_eq!(hr, 0);
    assert_ne!(obj, 0);
    // FilterGraph com riid válido (IGraphBuilder) -> S_OK.
    let (hr, obj) = create(&mut m, &CLSID_FILTER_GRAPH, &IID_IGRAPHBUILDER, 0);
    assert_eq!(hr, 0);
    assert_ne!(obj, 0);
    // FilterGraph com riid desconhecido -> E_NOINTERFACE.
    let (hr, obj) = create(&mut m, &CLSID_FILTER_GRAPH, &[0u8; 16], 0);
    assert_eq!(hr, 0x8000_0402);
    assert_eq!(obj, 0);
    // Classe desconhecida -> REGDB_E_CLASSNOTREG.
    let (hr, obj) = create(&mut m, &[0u8; 16], &IID_IUNKNOWN, 0);
    assert_eq!(hr, 0x8004_0154);
    assert_eq!(obj, 0);
    // pUnkOuter != 0 -> CLASS_E_NOAGGREGATION.
    let (hr, obj) = create(&mut m, &CLSID_EAX, &IID_IUNKNOWN, 0x1111_2222);
    assert_eq!(hr, 0x8004_0110);
    assert_eq!(obj, 0);
}

#[test]
fn time_begin_end_period_tracks_requests() {
    let mut m = new_machine();
    assert_eq!(call(&mut m, "winmm.dll", "timeBeginPeriod", &[5]), 0);
    assert_eq!(call(&mut m, "winmm.dll", "timeBeginPeriod", &[5]), 0); // 2º pedido
    assert_eq!(call(&mut m, "winmm.dll", "timeBeginPeriod", &[0]), 97); // fora de 1..1000
    assert_eq!(call(&mut m, "winmm.dll", "timeBeginPeriod", &[1001]), 97);
    assert_eq!(call(&mut m, "winmm.dll", "timeBeginPeriod", &[1000]), 0);
    assert_eq!(call(&mut m, "winmm.dll", "timeEndPeriod", &[5]), 0);
    assert_eq!(call(&mut m, "winmm.dll", "timeEndPeriod", &[5]), 0);
    assert_eq!(call(&mut m, "winmm.dll", "timeEndPeriod", &[5]), 97); // já encerrado
    assert_eq!(call(&mut m, "winmm.dll", "timeEndPeriod", &[7]), 97); // nunca pedido
    assert_eq!(call(&mut m, "winmm.dll", "timeEndPeriod", &[1000]), 0);
}

#[test]
fn mmio_set_info_validates() {
    let mut m = new_machine();
    assert_eq!(call(&mut m, "winmm.dll", "mmioSetInfo", &[0, SCRATCH, 0]), 5); // INVALHANDLE
    assert_eq!(call(&mut m, "winmm.dll", "mmioSetInfo", &[1, 0, 0]), 11); // INVALPARAM
    assert_eq!(call(&mut m, "winmm.dll", "mmioSetInfo", &[1, 0xFFFF_F000, 0]), 11); // ilegível
    assert_eq!(call(&mut m, "winmm.dll", "mmioSetInfo", &[1, SCRATCH, 0]), 0);
}

/// Lote SpongeBob (winmm): `waveOut*` do binkw32.dll — abrir grava o
/// handle sintético fixo e devolve NOERROR; escrever marca WHDR_DONE
/// (dwFlags bit 0); handles/ponteiros inválidos devolvem os
/// MMSYSERR documentados (5/11).
#[test]
fn spongebob_waveout_sink() {
    let mut m = new_machine();
    let hwo_out = SCRATCH + 0x100;
    let hdr = SCRATCH + 0x200;
    m.mem.write_u32(hdr + 16, 0).unwrap(); // dwFlags
    assert_eq!(
        call(&mut m, "winmm.dll", "waveOutOpen", &[hwo_out, 0xFFFF_FFFF, 0, 0, 0, 0]),
        0
    );
    assert_eq!(m.mem.read_u32(hwo_out).unwrap(), 0x574F_0001);
    assert_eq!(call(&mut m, "winmm.dll", "waveOutOpen", &[0, 0, 0, 0, 0, 0]), 11);
    assert_eq!(call(&mut m, "winmm.dll", "waveOutWrite", &[0x574F_0001, hdr, 0xB0]), 0);
    assert_eq!(m.mem.read_u32(hdr + 16).unwrap(), 1); // WHDR_DONE
    assert_eq!(call(&mut m, "winmm.dll", "waveOutWrite", &[0, hdr, 0xB0]), 5);
    assert_eq!(call(&mut m, "winmm.dll", "waveOutPrepareHeader", &[0x574F_0001, 0, 0]), 11);
    assert_eq!(call(&mut m, "winmm.dll", "waveOutPause", &[0x574F_0001]), 0);
    assert_eq!(call(&mut m, "winmm.dll", "waveOutClose", &[0]), 5);
}

/// Lote SpongeBob (shell32): `SHGetSpecialFolderPathA` (BOOL) escreve a
/// mesma pasta do `SHGetFolderPathA` no buffer do chamador.
#[test]
fn spongebob_sh_get_special_folder_path() {
    let mut m = new_machine();
    let out = SCRATCH + 0x300;
    assert_eq!(
        call(&mut m, "shell32.dll", "SHGetSpecialFolderPathA", &[0, out, 0x1A, 0]),
        1
    );
    let bytes = m.mem.read_cstr(out, 128).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&bytes),
        "C:\\WINDOWS\\Application Data"
    );
    assert_eq!(
        call(&mut m, "shell32.dll", "SHGetSpecialFolderPathA", &[0, 0, 0x1A, 0]),
        0
    );
}
