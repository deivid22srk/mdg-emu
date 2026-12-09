//! Teste de integração: `gdi32.GetDeviceCaps` (tabela real de caps do
//! display virtual) e `user32.wsprintfW` (formatação wide, espelho do
//! `wsprintfA`).
//!
//! Segue o padrão de `user32_window.rs`: os argumentos vão na pilha
//! (stdcall) e o handler HLE é chamado via `m.hle.resolve`.

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

const SCRATCH: u32 = 0x1000_0000;
const STACK_TOP: u32 = 0x0030_0000;
const OUT_ADDR: u32 = SCRATCH + 0x100;
const FMT_ADDR: u32 = SCRATCH + 0x200;
const ARG_ADDR: u32 = SCRATCH + 0x300;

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
            0x1000,
            0x1000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        )
        .unwrap();
    m.mem.write(0x1000, &[0x90]).unwrap(); // nop
    m.mem
        .map_region(
            0x0020_0000,
            0x10_0000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, STACK_TOP);
    m
}

/// Chama uma função HLE com os argumentos na pilha (stdcall).
fn call_hle(m: &mut emu_core::Machine, dll: &str, func: &str, args: &[u32]) -> u32 {
    let mut sp = STACK_TOP;
    for v in args.iter().rev() {
        sp -= 4;
        m.mem.write_u32(sp, *v).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    let f = m.hle.resolve(dll, func).unwrap().handler;
    f(m).unwrap()
}

fn gdi32(m: &mut emu_core::Machine, func: &str, args: &[u32]) -> u32 {
    call_hle(m, "gdi32.dll", func, args)
}

fn user32(m: &mut emu_core::Machine, func: &str, args: &[u32]) -> u32 {
    call_hle(m, "user32.dll", func, args)
}

/// Escreve uma string wide (UTF-16 LE + NUL) na memória do guest.
fn write_wide(m: &mut emu_core::Machine, addr: u32, s: &str) {
    let mut bytes: Vec<u8> = Vec::new();
    for u in s.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    bytes.extend_from_slice(&[0, 0]);
    m.memory_write_buf(addr, &bytes).unwrap();
}

/// Lê uma string wide da memória do guest.
fn read_wide(m: &emu_core::Machine, addr: u32) -> String {
    let mut units = Vec::new();
    let mut p = addr;
    loop {
        let lo = m.mem.read_u8(p).unwrap() as u16;
        let hi = m.mem.read_u8(p + 1).unwrap() as u16;
        let u = lo | (hi << 8);
        if u == 0 {
            break;
        }
        units.push(u);
        p += 2;
    }
    String::from_utf16_lossy(&units)
}

fn caps(m: &mut emu_core::Machine, index: u32) -> u32 {
    gdi32(m, "GetDeviceCaps", &[0, index])
}

#[test]
fn get_device_caps_display_geometry() {
    let mut m = setup();
    // Display virtual 1024x768.
    assert_eq!(caps(&mut m, 8), 1024); // HORZRES
    assert_eq!(caps(&mut m, 10), 768); // VERTRES
    assert_eq!(caps(&mut m, 118), 1024); // DESKTOPHORZRES
    assert_eq!(caps(&mut m, 117), 768); // DESKTOPVERTRES
    assert_eq!(caps(&mut m, 4), 271); // HORZSIZE (mm, 1024px @ 96 DPI)
    assert_eq!(caps(&mut m, 6), 203); // VERTSIZE (mm, 768px @ 96 DPI)
}

#[test]
fn get_device_caps_color_and_metrics() {
    let mut m = setup();
    assert_eq!(caps(&mut m, 2), 1); // TECHNOLOGY: DT_RASDISPLAY
    assert_eq!(caps(&mut m, 12), 32); // BITSPIXEL
    assert_eq!(caps(&mut m, 14), 1); // PLANES
    assert_eq!(caps(&mut m, 88), 96); // LOGPIXELSX
    assert_eq!(caps(&mut m, 90), 96); // LOGPIXELSY
    assert_eq!(caps(&mut m, 24), 0xffff_ffff); // NUMCOLORS (-1: true color)
    assert_eq!(caps(&mut m, 108), 24); // COLORRES
    assert_eq!(caps(&mut m, 116), 60); // VREFRESH
    assert_eq!(caps(&mut m, 0), 0x300); // DRIVERVERSION
    assert_eq!(caps(&mut m, 38), 0x3ff); // RASTERCAPS
    assert_eq!(caps(&mut m, 36), 1); // CLIPCAPS: CP_RECTANGLE
    assert_eq!(caps(&mut m, 999), 0); // índice desconhecido
}

#[test]
fn wsprintf_w_simple_number() {
    let mut m = setup();
    write_wide(&mut m, FMT_ADDR, "Score: %d");
    let n = user32(&mut m, "wsprintfW", &[OUT_ADDR, FMT_ADDR, 42]);
    assert_eq!(n, 9);
    assert_eq!(read_wide(&m, OUT_ADDR), "Score: 42");
}

#[test]
fn wsprintf_w_wide_and_ansi_strings() {
    let mut m = setup();
    write_wide(&mut m, FMT_ADDR, "Hi %s!");
    write_wide(&mut m, ARG_ADDR, "Bob");
    let n = user32(&mut m, "wsprintfW", &[OUT_ADDR, FMT_ADDR, ARG_ADDR]);
    assert_eq!(n, 7);
    assert_eq!(read_wide(&m, OUT_ADDR), "Hi Bob!");
    // %S no W = string ANSI.
    write_wide(&mut m, FMT_ADDR, "Hi %S!");
    m.memory_write_buf(ARG_ADDR, b"Bob\0").unwrap();
    let n = user32(&mut m, "wsprintfW", &[OUT_ADDR, FMT_ADDR, ARG_ADDR]);
    assert_eq!(n, 7);
    assert_eq!(read_wide(&m, OUT_ADDR), "Hi Bob!");
}

#[test]
fn wsprintf_w_chars_hex_width_and_percent() {
    let mut m = setup();
    write_wide(&mut m, FMT_ADDR, "%c");
    let n = user32(&mut m, "wsprintfW", &[OUT_ADDR, FMT_ADDR, 0x41]);
    assert_eq!(n, 1);
    assert_eq!(read_wide(&m, OUT_ADDR), "A");
    // %C = char ANSI.
    write_wide(&mut m, FMT_ADDR, "%C");
    let n = user32(&mut m, "wsprintfW", &[OUT_ADDR, FMT_ADDR, 0x42]);
    assert_eq!(n, 1);
    assert_eq!(read_wide(&m, OUT_ADDR), "B");
    // %x minúsculo.
    write_wide(&mut m, FMT_ADDR, "%x");
    let n = user32(&mut m, "wsprintfW", &[OUT_ADDR, FMT_ADDR, 255]);
    assert_eq!(n, 2);
    assert_eq!(read_wide(&m, OUT_ADDR), "ff");
    // Largura com preenchimento à direita (espaços).
    write_wide(&mut m, FMT_ADDR, "%5d");
    let n = user32(&mut m, "wsprintfW", &[OUT_ADDR, FMT_ADDR, 42]);
    assert_eq!(n, 5);
    assert_eq!(read_wide(&m, OUT_ADDR), "   42");
    // %% literal.
    write_wide(&mut m, FMT_ADDR, "100%%");
    let n = user32(&mut m, "wsprintfW", &[OUT_ADDR, FMT_ADDR]);
    assert_eq!(n, 4);
    assert_eq!(read_wide(&m, OUT_ADDR), "100%");
    // %u e negativo.
    write_wide(&mut m, FMT_ADDR, "%u %d");
    let n = user32(
        &mut m,
        "wsprintfW",
        &[OUT_ADDR, FMT_ADDR, 0xffff_ffff, 0xffff_ffff],
    );
    assert_eq!(n, 13); // "4294967295" (10) + " " (1) + "-1" (2)
    assert_eq!(read_wide(&m, OUT_ADDR), "4294967295 -1");
}
