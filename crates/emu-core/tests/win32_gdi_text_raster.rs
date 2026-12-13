//! Testes de integração: rasterização de texto GDI no DIB section
//! (`ExtTextOutA`/`TextOutA` + `CreateCompatibleDC`/`CreateDIBSection`/
//! `SelectObject`/`SetTextColor`).
//!
//! O Bob Esponja (sb4.exe) constrói o atlas de fonte assim (construtor
//! 0x407700): `CreateCompatibleDC` + `CreateDIBSection` (256×256 ou
//! 512×512, 32bpp top-down) + `CreateFontA`, seleciona fonte e DIB no
//! DC, mede cada glifo com `GetTextExtentPoint32A` e desenha com
//! `ExtTextOutA` (call site único 0x407936, um por caractere
//! 0x20..=0x7f), depois copia os bits do DIB para a textura
//! A4R4G4B4. Com o `ExtTextOutA` no-op antigo o DIB ficava zerado, o
//! atlas nascia vazio e TODO o texto desenhado dele (legendas de
//! diálogo, rótulos de hotspot "Open Chest") ficava invisível —
//! provado na F16 (diálogo do Gary dispara, +3 draws 2D/frame, mas
//! nenhum pixel de texto no screenshot; dump do atlas 100% vazio).
//! A rasterização usa a fonte bitmap embutida 8×16, com as métricas
//! que o `GetTextExtentPoint32A` já reportava (avanço 8, altura 16).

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

/// `CreateDIBSection` 32bpp `w`×`h` (h negativo = top-down, como o
/// jogo); devolve (handle, ponteiro dos bits).
fn create_dib(m: &mut emu_core::Machine, hdc: u32, w: i32, h: i32) -> (u32, u32) {
    // BITMAPINFOHEADER em SCRATCH; ppvBits em SCRATCH+64.
    m.mem.write_u32(SCRATCH, 40).unwrap(); // biSize
    m.mem.write_u32(SCRATCH + 4, w as u32).unwrap(); // biWidth
    m.mem.write_u32(SCRATCH + 8, h as u32).unwrap(); // biHeight
    m.mem.write_u32(SCRATCH + 12, 1 | (32 << 16)).unwrap(); // planes|bpp
    m.mem.write_u32(SCRATCH + 16, 0).unwrap(); // biCompression
    m.mem.write_u32(SCRATCH + 20, 0).unwrap(); // biSizeImage
    m.mem.write_u32(SCRATCH + 64, 0).unwrap();
    let handle = call(
        m,
        "gdi32.dll",
        "CreateDIBSection",
        &[hdc, SCRATCH, 0, SCRATCH + 64, 0, 0],
    );
    let bits = m.mem.read_u32(SCRATCH + 64).unwrap();
    (handle, bits)
}

fn write_cstr(m: &mut emu_core::Machine, addr: u32, s: &str) {
    m.mem.write(addr, s.as_bytes()).unwrap();
    m.mem.write_u32(addr + s.len() as u32, 0).unwrap();
}

#[test]
fn ext_text_out_rasteriza_no_dib_selecionado() {
    let mut m = new_machine();
    let hdc = call(&mut m, "gdi32.dll", "CreateCompatibleDC", &[0]);
    assert_ne!(hdc, 0);
    let (dib, bits) = create_dib(&mut m, hdc, 64, -32);
    assert_ne!(dib, 0);
    assert_ne!(bits, 0);
    call(&mut m, "gdi32.dll", "SelectObject", &[hdc, dib]);
    // Como o jogo: texto branco, fundo preto, modo transparente.
    call(&mut m, "gdi32.dll", "SetTextColor", &[hdc, 0x00FF_FFFF]);
    call(&mut m, "gdi32.dll", "SetBkColor", &[hdc, 0]);
    call(&mut m, "gdi32.dll", "SetBkMode", &[hdc, 1]);
    write_cstr(&mut m, SCRATCH + 128, "Hi");
    let ret = call(
        &mut m,
        "gdi32.dll",
        "ExtTextOutA",
        &[hdc, 0, 0, 0, 0, SCRATCH + 128, 2, 0],
    );
    assert_eq!(ret, 1);
    // Pixel do traço esquerdo do 'H' (coluna 1, linha 1): branco,
    // alfa intocado (0) — o GDI real não escreve o byte alfa.
    let px = m.mem.read_u32(bits + 64 * 4 + 4).unwrap();
    assert_eq!(px, 0x00FF_FFFF, "glifo desenhado em branco");
    // Há pixels de glifo nas duas células (16px de largura) e nenhum
    // longe do texto (canto inferior direito do DIB).
    let mut drawn = 0;
    for row in 0..16u32 {
        for col in 0..16u32 {
            if m.mem.read_u32(bits + row * 64 * 4 + col * 4).unwrap() != 0 {
                drawn += 1;
            }
        }
    }
    assert!(drawn > 20, "glifos rasterizados: {drawn} pixels");
    assert_eq!(m.mem.read_u32(bits + 31 * 64 * 4 + 63 * 4).unwrap(), 0);
}

#[test]
fn text_out_sem_dib_e_sucesso_silencioso() {
    let mut m = new_machine();
    let hdc = call(&mut m, "gdi32.dll", "CreateCompatibleDC", &[0]);
    write_cstr(&mut m, SCRATCH + 128, "Open Chest");
    // Sem DIB selecionado: sucesso silencioso (comportamento antigo —
    // o launcher desenha para a janela, que não existe headless).
    assert_eq!(
        call(
            &mut m,
            "gdi32.dll",
            "TextOutA",
            &[hdc, 0, 0, SCRATCH + 128, 10]
        ),
        1
    );
    // hdc NULL continua 0 (o contrato antigo).
    assert_eq!(
        call(
            &mut m,
            "gdi32.dll",
            "ExtTextOutA",
            &[0, 0, 0, 0, 0, SCRATCH + 128, 10, 0]
        ),
        0
    );
}

#[test]
fn dib_bottom_up_rasteriza_invertido() {
    let mut m = new_machine();
    let hdc = call(&mut m, "gdi32.dll", "CreateCompatibleDC", &[0]);
    // biHeight positivo = bottom-up: a linha 0 (topo) fica no fim do
    // buffer.
    let (dib, bits) = create_dib(&mut m, hdc, 64, 32);
    call(&mut m, "gdi32.dll", "SelectObject", &[hdc, dib]);
    call(&mut m, "gdi32.dll", "SetTextColor", &[hdc, 0x00FF_FFFF]);
    call(&mut m, "gdi32.dll", "SetBkMode", &[hdc, 1]);
    write_cstr(&mut m, SCRATCH + 128, "H");
    assert_eq!(
        call(
            &mut m,
            "gdi32.dll",
            "ExtTextOutA",
            &[hdc, 0, 0, 0, 0, SCRATCH + 128, 1, 0]
        ),
        1
    );
    // Traço do 'H' em (1,1) lido de cima: no buffer bottom-up é a
    // linha 30 (32-1-1).
    let px = m.mem.read_u32(bits + 30 * 64 * 4 + 4).unwrap();
    assert_eq!(px, 0x00FF_FFFF);
    // E a primeira linha do buffer (fundo da imagem) está limpa.
    assert_eq!(m.mem.read_u32(bits + 4).unwrap(), 0);
}
