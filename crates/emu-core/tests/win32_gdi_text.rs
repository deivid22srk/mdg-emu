//! Testes de integração: GDI32 texto — `GetTextExtentPointA/W`
//! (e `GetTextExtentPoint32A/W`), `GetTextMetricsA/W`, `TextOutA/W`,
//! `ExtTextOutA/W`.
//!
//! O HLE não carrega fontes reais: as medidas usam as métricas fixas
//! da fonte padrão do sistema (largura média 8px/caractere, altura
//! 16px). Os testes fixam esse contrato: largura cresce com o tamanho,
//! altura é constante, string vazia tem largura 0, `cbString = -1`
//! lê até o NUL.
//!
//! Segue o padrão de `win32_gdi_wsprintf.rs`: os argumentos vão na
//! pilha (stdcall) e o handler HLE é chamado via `m.hle.resolve`.

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

const SCRATCH: u32 = 0x1000_0000;
const STACK_TOP: u32 = 0x0030_0000;
const STR_ADDR: u32 = SCRATCH + 0x100;
const OUT_ADDR: u32 = SCRATCH + 0x200;
const TM_ADDR: u32 = SCRATCH + 0x300;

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

fn write_ansi(m: &mut emu_core::Machine, addr: u32, s: &str) {
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    m.mem.write(addr, &b).unwrap();
}

fn write_wide(m: &mut emu_core::Machine, addr: u32, s: &str) {
    let mut b = Vec::new();
    for u in s.encode_utf16() {
        b.extend_from_slice(&u.to_le_bytes());
    }
    b.extend_from_slice(&[0, 0]);
    m.mem.write(addr, &b).unwrap();
}

/// Lê um SIZE {cx, cy} (dois LONGs) de `addr`.
fn read_size(m: &mut emu_core::Machine, addr: u32) -> (i32, i32) {
    (
        m.mem.read_u32(addr).unwrap() as i32,
        m.mem.read_u32(addr + 4).unwrap() as i32,
    )
}

fn extent_a(m: &mut emu_core::Machine, func: &str, s: u32, cb: i32) -> (u32, (i32, i32)) {
    let r = call_hle(m, "gdi32.dll", func, &[1, s, cb as u32, OUT_ADDR]);
    (r, read_size(m, OUT_ADDR))
}

#[test]
fn get_text_extent_point_a_basico() {
    let mut m = setup();
    write_ansi(&mut m, STR_ADDR, "Antz");
    // 4 caracteres * 8px = 32 de largura; altura 16.
    assert_eq!(extent_a(&mut m, "GetTextExtentPointA", STR_ADDR, 4), (1, (32, 16)));
    // O 32 é o mesmo handler.
    assert_eq!(
        extent_a(&mut m, "GetTextExtentPoint32A", STR_ADDR, 4),
        (1, (32, 16))
    );
}

#[test]
fn get_text_extent_point_a_vazia_e_nul() {
    let mut m = setup();
    // cbString = 0: largura 0, altura continua a da fonte.
    assert_eq!(extent_a(&mut m, "GetTextExtentPointA", STR_ADDR, 0), (1, (0, 16)));
    // cbString = -1: lê até o NUL.
    write_ansi(&mut m, STR_ADDR, "Hello");
    assert_eq!(
        extent_a(&mut m, "GetTextExtentPointA", STR_ADDR, -1),
        (1, (40, 16))
    );
    // String vazia com -1: largura 0.
    write_ansi(&mut m, STR_ADDR, "");
    assert_eq!(
        extent_a(&mut m, "GetTextExtentPointA", STR_ADDR, -1),
        (1, (0, 16))
    );
}

#[test]
fn get_text_extent_point_a_cresce_com_o_tamanho() {
    let mut m = setup();
    write_ansi(&mut m, STR_ADDR, "abcdefgh");
    let (_, (w1, _)) = extent_a(&mut m, "GetTextExtentPointA", STR_ADDR, 1);
    let (_, (w8, _)) = extent_a(&mut m, "GetTextExtentPointA", STR_ADDR, 8);
    assert_eq!(w1, 8);
    assert_eq!(w8, 64);
    assert!(w8 > w1);
}

#[test]
fn get_text_extent_point_a_falha_com_hdc_ou_saida_null() {
    let mut m = setup();
    write_ansi(&mut m, STR_ADDR, "Antz");
    // hdc NULL.
    let r = call_hle(
        &mut m,
        "gdi32.dll",
        "GetTextExtentPointA",
        &[0, STR_ADDR, 4, OUT_ADDR],
    );
    assert_eq!(r, 0);
    // lpSize NULL.
    let r = call_hle(
        &mut m,
        "gdi32.dll",
        "GetTextExtentPointA",
        &[1, STR_ADDR, 4, 0],
    );
    assert_eq!(r, 0);
}

#[test]
fn get_text_extent_point_w_basico() {
    let mut m = setup();
    write_wide(&mut m, STR_ADDR, "Antz");
    // 4 unidades UTF-16 * 8px = 32; altura 16.
    let r = call_hle(
        &mut m,
        "gdi32.dll",
        "GetTextExtentPointW",
        &[1, STR_ADDR, 4, OUT_ADDR],
    );
    assert_eq!(r, 1);
    assert_eq!(read_size(&mut m, OUT_ADDR), (32, 16));
    // O 32 é o mesmo handler.
    let r = call_hle(
        &mut m,
        "gdi32.dll",
        "GetTextExtentPoint32W",
        &[1, STR_ADDR, 4, OUT_ADDR],
    );
    assert_eq!(r, 1);
    assert_eq!(read_size(&mut m, OUT_ADDR), (32, 16));
    // cbString = -1 lê até o NUL wide.
    write_wide(&mut m, STR_ADDR, "Hello");
    let r = call_hle(
        &mut m,
        "gdi32.dll",
        "GetTextExtentPointW",
        &[1, STR_ADDR, (-1i32) as u32, OUT_ADDR],
    );
    assert_eq!(r, 1);
    assert_eq!(read_size(&mut m, OUT_ADDR), (40, 16));
}

/// Lê um LONG do TEXTMETRIC em `TM_ADDR + off`.
fn tm_i32(m: &emu_core::Machine, off: u32) -> i32 {
    m.mem.read_u32(TM_ADDR + off).unwrap() as i32
}

#[test]
fn get_text_metrics_a_basico() {
    let mut m = setup();
    let r = call_hle(&mut m, "gdi32.dll", "GetTextMetricsA", &[1, TM_ADDR]);
    assert_eq!(r, 1);
    assert_eq!(tm_i32(&m, 0), 16); // tmHeight
    assert_eq!(tm_i32(&m, 4), 12); // tmAscent
    assert_eq!(tm_i32(&m, 8), 4); // tmDescent
    assert_eq!(tm_i32(&m, 12), 2); // tmInternalLeading
    assert_eq!(tm_i32(&m, 16), 0); // tmExternalLeading
    assert_eq!(tm_i32(&m, 20), 8); // tmAveCharWidth
    assert_eq!(tm_i32(&m, 24), 16); // tmMaxCharWidth
    assert_eq!(tm_i32(&m, 28), 400); // tmWeight (FW_NORMAL)
    assert_eq!(tm_i32(&m, 36), 96); // tmDigitizedAspectX
    assert_eq!(tm_i32(&m, 40), 96); // tmDigitizedAspectY
    assert_eq!(m.mem.read_u8(TM_ADDR + 44).unwrap(), 32); // tmFirstChar
    assert_eq!(m.mem.read_u8(TM_ADDR + 45).unwrap(), 255); // tmLastChar
    assert_eq!(m.mem.read_u8(TM_ADDR + 46).unwrap(), 63); // tmDefaultChar
    assert_eq!(m.mem.read_u8(TM_ADDR + 47).unwrap(), 32); // tmBreakChar
    assert_eq!(m.mem.read_u8(TM_ADDR + 51).unwrap(), 0x31); // tmPitchAndFamily
    assert_eq!(m.mem.read_u8(TM_ADDR + 52).unwrap(), 0); // tmCharSet
    // O W usa o mesmo layout.
    let r = call_hle(&mut m, "gdi32.dll", "GetTextMetricsW", &[1, TM_ADDR]);
    assert_eq!(r, 1);
    assert_eq!(tm_i32(&m, 0), 16);
    assert_eq!(tm_i32(&m, 20), 8);
    // hdc NULL falha.
    let r = call_hle(&mut m, "gdi32.dll", "GetTextMetricsA", &[0, TM_ADDR]);
    assert_eq!(r, 0);
}

#[test]
fn text_out_a_w_e_ext_text_out() {
    let mut m = setup();
    write_ansi(&mut m, STR_ADDR, "Antz");
    // TextOutA: TRUE com hdc válido, FALSE com hdc NULL.
    let r = call_hle(
        &mut m,
        "gdi32.dll",
        "TextOutA",
        &[1, 10, 20, STR_ADDR, 4],
    );
    assert_eq!(r, 1);
    let r = call_hle(&mut m, "gdi32.dll", "TextOutA", &[0, 10, 20, STR_ADDR, 4]);
    assert_eq!(r, 0);
    // TextOutW.
    write_wide(&mut m, STR_ADDR, "Antz");
    let r = call_hle(
        &mut m,
        "gdi32.dll",
        "TextOutW",
        &[1, 10, 20, STR_ADDR, 4],
    );
    assert_eq!(r, 1);
    // ExtTextOutA (8 args: hdc, x, y, fuOptions, lprc, lpString, cbCount, lpDx).
    let r = call_hle(
        &mut m,
        "gdi32.dll",
        "ExtTextOutA",
        &[1, 10, 20, 0, 0, STR_ADDR, 4, 0],
    );
    assert_eq!(r, 1);
    let r = call_hle(
        &mut m,
        "gdi32.dll",
        "ExtTextOutW",
        &[1, 10, 20, 0, 0, STR_ADDR, 4, 0],
    );
    assert_eq!(r, 1);
}

/// Regressão (sb4.exe): `stack_args` é o que o `call_hle` desempilha —
/// valor errado descompensa o ESP do guest e corrompe as suas variáveis
/// locais (o gerador de fonte do SpongeBob morria lendo um local como
/// ponteiro COM). CreateDIBSection tem 6 args, CreateFontA tem 14.
#[test]
fn stack_args_create_dibsection_e_createfont() {
    let m = setup();
    let f = m.hle.resolve("gdi32.dll", "CreateDIBSection").unwrap();
    assert_eq!(f.stack_args, 6);
    let f = m.hle.resolve("gdi32.dll", "CreateFontA").unwrap();
    assert_eq!(f.stack_args, 14);
}

/// Regressão (sb4.exe): `CreateDIBSection` com biHeight negativo
/// (top-down) e biSizeImage=0 tem que alocar w*|h|*bpp/8 bytes e gravar
/// o ponteiro em *ppvBits — antes a conta com `h as u32` estourava e
/// o ponteiro ficava sem escrever.
#[test]
fn create_dibsection_altura_negativa_aloca_bits() {
    let mut m = setup();
    let pbmi = OUT_ADDR;
    let ppv = OUT_ADDR + 0x40;
    m.mem.write_u32(pbmi, 40).unwrap(); // biSize
    m.mem.write_u32(pbmi + 4, 4).unwrap(); // biWidth
    m.mem.write_u32(pbmi + 8, (-2i32) as u32).unwrap(); // biHeight (top-down)
    m.mem.write_u32(pbmi + 12, 1 | (32 << 16)).unwrap(); // planes=1, bpp=32
    m.mem.write_u32(pbmi + 20, 0).unwrap(); // biSizeImage = 0
    m.mem.write_u32(ppv, 0xDEAD_BEEF).unwrap();
    let h = call_hle(
        &mut m,
        "gdi32.dll",
        "CreateDIBSection",
        &[0, pbmi, 0, ppv, 0, 0],
    );
    assert_ne!(h, 0);
    let bits = m.mem.read_u32(ppv).unwrap();
    assert_ne!(bits, 0xDEAD_BEEF);
    assert_ne!(bits, 0);
    // 4 px x 2 linhas x 4 bytes = 32 bytes graváveis a partir de bits.
    m.mem.write(bits, &[0xAAu8; 32]).unwrap();
    assert_eq!(m.mem.read_u8(bits + 31).unwrap(), 0xAA);
}
