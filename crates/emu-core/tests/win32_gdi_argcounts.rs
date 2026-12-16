//! Testes de integração: contagens de argumentos do registro GDI e
//! `CreateDIBSection` com altura negativa (DIB top-down).
//!
//! Contexto — Bob Esponja, Run 4 (master `f9bb0e4`): o jogo morreu em
//! `falha de memória em 0x696b69a2 (eip=0x004079f6)` chamando LockRect
//! num objeto de FONTE ("biki") em vez da textura do atlas. Causa raiz:
//! `CreateFontA` registrado com 7 args (o real tem 14 — vaza 28
//! bytes/chamada) e `CreateDIBSection` com 5 (o real tem 6 — vaza 4
//! bytes/chamada); o vazamento desloca o `esp` e o
//! `mov 0x24(%esp),%ecx` do jogo lê o slot errado. A auditoria do
//! registro achou mais 6 divergências da mesma classe (ver tabela
//! abaixo), todas conferidas contra a assinatura Win32 real
//! (Microsoft Learn / wingdi.h / Wine).
//!
//! O segundo bug do mesmo pacote: `create_dib_section` calculava o
//! tamanho com `row * (h as u32)` — com `biHeight = -256` (DIB
//! top-down) isso estoura em u32 (0xFFFC0000) e o buffer alocado tinha
//! poucas páginas; o loop de nibbles do jogo lia bits+3056 além dele
//! e falhava em 0x20027000.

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

fn stack_args(m: &emu_core::Machine, name: &str) -> u32 {
    m.hle.resolve("gdi32.dll", name).unwrap().stack_args
}

#[test]
fn gdi_argcounts_match_win32_signatures() {
    let m = new_machine();
    // (nome, args reais) — assinatura Win32 (wingdi.h):
    // CreateFontA: 14 (nHeight..lpszFace); CreateDIBSection: 6
    // (hdc, pbmi, iUsage, ppvBits, hSection, dwOffset).
    // Achados da auditoria do registro inteiro: CreateCompatibleBitmap
    // 2→3 (hdc, cx, cy); PatBlt 4→6 (hdc, x, y, w, h, rop);
    // GetTextExtentI 3→4 (hdc, pgiIn, cgi, psize — a assinatura do
    // GetTextExtentPointI; o nome registrado foi mantido);
    // StartDocA 3→2 (hdc, lpdi); ScaleWindowExtEx/ScaleViewportExtEx
    // 5→6 (hdc, xn, xd, yn, yd, lpSize).
    let expected: &[(&str, u32)] = &[
        ("CreateFontA", 14),
        ("CreateDIBSection", 6),
        ("CreateCompatibleBitmap", 3),
        ("PatBlt", 6),
        ("GetTextExtentI", 4),
        ("StartDocA", 2),
        ("ScaleWindowExtEx", 6),
        ("ScaleViewportExtEx", 6),
        // Vizinhos já certos — guardas contra regressão da auditoria.
        ("CreateFontIndirectA", 1),
        ("CreateCompatibleDC", 1),
        ("CreateBitmap", 5),
        ("CreateDIBitmap", 6),
        ("BitBlt", 9),
        ("StretchBlt", 11),
        ("MaskBlt", 12),
        ("SetWindowExtEx", 4),
        ("SetViewportExtEx", 4),
        ("GetTextExtentPoint32A", 4),
        ("ExtTextOutA", 8),
        ("SelectObject", 2),
        ("GetDIBits", 7),
        ("SetDIBitsToDevice", 12),
    ];
    for &(name, n) in expected {
        assert_eq!(stack_args(&m, name), n, "{name}: stack_args errado");
    }
}

/// Monta um BITMAPINFOHEADER em SCRATCH e chama CreateDIBSection.
/// Devolve o ponteiro dos bits escrito em *ppvBits.
fn create_dib(m: &mut emu_core::Machine, w: i32, h: i32, bpp: u32) -> u32 {
    let hdr = SCRATCH;
    let ppv_bits = SCRATCH + 0x100;
    m.mem.write_u32(hdr, 40).unwrap(); // biSize
    m.mem.write_u32(hdr + 4, w as u32).unwrap(); // biWidth
    m.mem.write_u32(hdr + 8, h as u32).unwrap(); // biHeight
    m.mem.write_u32(hdr + 12, (bpp << 16) | 1).unwrap(); // planes|bpp
    m.mem.write_u32(hdr + 16, 0).unwrap(); // biCompression = BI_RGB
    m.mem.write_u32(hdr + 20, 0).unwrap(); // biSizeImage = 0 → calcula
    m.mem.write_u32(ppv_bits, 0).unwrap();
    let ret = call(
        m,
        "gdi32.dll",
        "CreateDIBSection",
        &[0, hdr, 0, ppv_bits, 0, 0],
    );
    assert_ne!(ret, 0, "CreateDIBSection devolveu handle 0");
    let bits = m.mem.read_u32(ppv_bits).unwrap();
    assert_ne!(bits, 0, "CreateDIBSection não escreveu *ppvBits");
    bits
}

#[test]
fn create_dib_section_top_down_negative_height_allocates_full_size() {
    let mut m = new_machine();
    // O caso exato do Bob Esponja (Run 4): atlas 256x256x32bpp com
    // biHeight=-256 (o jogo faz `neg` na altura antes de montar o
    // BITMAPINFOHEADER). Tamanho certo: row 1024 * |−256| = 262144.
    // Com o bug (`row * (h as u32)` = 0xFFFC0000) o buffer tinha
    // poucas páginas e o jogo falhava lendo bits+3056.
    let bits = create_dib(&mut m, 256, -256, 32);
    // Último dword do buffer tem de ser legível/escrevível.
    m.mem.write_u32(bits + 262_144 - 4, 0xDEAD_BEEF).unwrap();
    assert_eq!(m.mem.read_u32(bits + 262_144 - 4).unwrap(), 0xDEAD_BEEF);
    // E o primeiro byte também (o loop de nibbles lê do início).
    m.mem.write_u32(bits, 0x1234_5678).unwrap();
    assert_eq!(m.mem.read_u32(bits).unwrap(), 0x1234_5678);
}

#[test]
fn create_dib_section_positive_height_same_size() {
    let mut m = new_machine();
    // Altura positiva (bottom-up) tem de alocar o mesmo tamanho.
    let bits = create_dib(&mut m, 256, 256, 32);
    m.mem.write_u32(bits + 262_144 - 4, 0xCAFE_F00D).unwrap();
    assert_eq!(m.mem.read_u32(bits + 262_144 - 4).unwrap(), 0xCAFE_F00D);
}

#[test]
fn scale_window_ext_ex_applies_ratio_and_returns_old() {
    let mut m = new_machine();
    let hdc = 0x2000_0008;
    let out = SCRATCH + 0x200;
    // Extensão inicial (100, 50); o default do slot é (1, 1).
    call(&mut m, "gdi32.dll", "SetWindowExtEx", &[hdc, 100, 50, out]);
    assert_eq!(m.mem.read_u32(out).unwrap(), 1);
    assert_eq!(m.mem.read_u32(out + 4).unwrap(), 1);
    // Escala x por 1/2 e y por 3/2; a antiga (100, 50) vai p/ *lpSize.
    let ret = call(
        &mut m,
        "gdi32.dll",
        "ScaleWindowExtEx",
        &[hdc, 1, 2, 3, 2, out],
    );
    assert_eq!(ret, 1);
    assert_eq!(m.mem.read_u32(out).unwrap(), 100);
    assert_eq!(m.mem.read_u32(out + 4).unwrap(), 50);
    // A nova extensão é (50, 75).
    call(&mut m, "gdi32.dll", "GetWindowExtEx", &[hdc, out]);
    assert_eq!(m.mem.read_u32(out).unwrap(), 50);
    assert_eq!(m.mem.read_u32(out + 4).unwrap(), 75);
}

#[test]
fn scale_viewport_ext_ex_applies_ratio_and_returns_old() {
    let mut m = new_machine();
    let hdc = 0x2000_000C;
    let out = SCRATCH + 0x200;
    call(
        &mut m,
        "gdi32.dll",
        "SetViewportExtEx",
        &[hdc, 200, 40, out],
    );
    let ret = call(
        &mut m,
        "gdi32.dll",
        "ScaleViewportExtEx",
        &[hdc, 2, 1, 1, 4, out],
    );
    assert_eq!(ret, 1);
    assert_eq!(m.mem.read_u32(out).unwrap(), 200);
    assert_eq!(m.mem.read_u32(out + 4).unwrap(), 40);
    call(&mut m, "gdi32.dll", "GetViewportExtEx", &[hdc, out]);
    assert_eq!(m.mem.read_u32(out).unwrap(), 400);
    assert_eq!(m.mem.read_u32(out + 4).unwrap(), 10);
}

#[test]
fn scale_ext_ex_zero_denominator_fails_without_changing() {
    let mut m = new_machine();
    let hdc = 0x2000_0010;
    let out = SCRATCH + 0x200;
    call(&mut m, "gdi32.dll", "SetWindowExtEx", &[hdc, 100, 50, out]);
    let ret = call(
        &mut m,
        "gdi32.dll",
        "ScaleWindowExtEx",
        &[hdc, 1, 0, 1, 1, out],
    );
    assert_eq!(ret, 0);
    call(&mut m, "gdi32.dll", "GetWindowExtEx", &[hdc, out]);
    assert_eq!(m.mem.read_u32(out).unwrap(), 100);
    assert_eq!(m.mem.read_u32(out + 4).unwrap(), 50);
}
