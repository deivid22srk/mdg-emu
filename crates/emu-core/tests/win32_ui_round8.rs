//! Testes de integração: Win32 user32/gdi32 round 8 — `RegisterClassA`/
//! `RegisterClassExA` (registro de classes), `GetDC`/`ReleaseDC`/
//! `FillRect` (DCs reais), `LoadIconA`/`LoadCursorA`/`LoadBitmapA`
//! (cache de recursos), `MessageBoxA` (botão padrão por uType),
//! `SendDlgItemMessageA` (estado dos controles), `SetFocus`/
//! `SetActiveWindow` (foco/ativo rastreados),
//! `ChangeDisplaySettingsA` (modo corrente).
//!
//! Os statics de `emu-win32-ui` (classes, DCs, recursos, foco, controles,
//! modo) são globais por processo — rodar com `--test-threads=1` e os
//! testes usam nomes/handles próprios para não colidir entre si.

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000;
const MAIN_HWND: u32 = 0x0001_0000;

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
            0x4000,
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

fn user32(m: &mut emu_core::Machine, name: &str, args: &[u32]) -> u32 {
    call(m, "user32.dll", name, args)
}

fn write_cstr(m: &mut emu_core::Machine, addr: u32, s: &str) {
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    m.mem.write(addr, &b).unwrap();
}

fn read_cstr(m: &emu_core::Machine, addr: u32) -> String {
    let mut bytes = Vec::new();
    let mut p = addr;
    loop {
        let b = m.mem.read_u8(p).unwrap();
        if b == 0 {
            break;
        }
        bytes.push(b);
        p += 1;
    }
    String::from_utf8(bytes).unwrap()
}

fn create_window(m: &mut emu_core::Machine) -> u32 {
    let hwnd = user32(
        m,
        "CreateWindowExA",
        &[0, 0, 0, 0x00CF_0000, 0, 0, 1024, 768, 0, 0, 0x0040_0000, 0],
    );
    assert_eq!(hwnd, MAIN_HWND);
    hwnd
}

/// Escreve uma WNDCLASS em `addr` (nome em `name_addr`).
fn write_wndclass(m: &mut emu_core::Machine, addr: u32, wndproc: u32, name_addr: u32) {
    m.mem.write_u32(addr, 0).unwrap(); // style
    m.mem.write_u32(addr + 4, wndproc).unwrap(); // lpfnWndProc
    m.mem.write_u32(addr + 8, 0).unwrap(); // cbClsExtra
    m.mem.write_u32(addr + 12, 0).unwrap(); // cbWndExtra
    m.mem.write_u32(addr + 16, 0x0040_0000).unwrap(); // hInstance
    m.mem.write_u32(addr + 20, 0).unwrap(); // hIcon
    m.mem.write_u32(addr + 24, 0).unwrap(); // hCursor
    m.mem.write_u32(addr + 28, 0).unwrap(); // hbrBackground
    m.mem.write_u32(addr + 32, 0).unwrap(); // lpszMenuName
    m.mem.write_u32(addr + 36, name_addr).unwrap(); // lpszClassName
}

/// Escreve uma WNDCLASSEX em `addr` (nome em `name_addr`).
fn write_wndclassex(m: &mut emu_core::Machine, addr: u32, wndproc: u32, name_addr: u32) {
    m.mem.write_u32(addr, 48).unwrap(); // cbSize
    m.mem.write_u32(addr + 4, 0).unwrap(); // style
    m.mem.write_u32(addr + 8, wndproc).unwrap(); // lpfnWndProc
    m.mem.write_u32(addr + 12, 0).unwrap(); // cbClsExtra
    m.mem.write_u32(addr + 16, 0).unwrap(); // cbWndExtra
    m.mem.write_u32(addr + 20, 0x0040_0000).unwrap(); // hInstance
    m.mem.write_u32(addr + 24, 0).unwrap(); // hIcon
    m.mem.write_u32(addr + 28, 0).unwrap(); // hCursor
    m.mem.write_u32(addr + 32, 0).unwrap(); // hbrBackground
    m.mem.write_u32(addr + 36, 0).unwrap(); // lpszMenuName
    m.mem.write_u32(addr + 40, name_addr).unwrap(); // lpszClassName
    m.mem.write_u32(addr + 44, 0).unwrap(); // hIconSm
}

#[test]
fn register_class_a_guarda_classe_e_atom() {
    let mut m = new_machine();
    let name = SCRATCH + 0x100;
    let wc = SCRATCH + 0x200;
    write_cstr(&mut m, name, "TestClassA");
    write_wndclass(&mut m, wc, 0x0040_A2E0, name);
    // O atom é um contador GLOBAL (NEXT_ATOM começa em 0xC001) e os
    // testes rodam em threads paralelas: o valor exato depende da
    // ordem. O que importa é ser um atom válido (>= 0xC001) e único.
    let atom = user32(&mut m, "RegisterClassA", &[wc]);
    assert!(atom >= 0xC001, "atom={atom:#x}");
    // O WndProc foi instalado.
    assert_eq!(m.wndproc(), 0x0040_A2E0);
    // Mesmo nome de novo: falha (0).
    assert_eq!(user32(&mut m, "RegisterClassA", &[wc]), 0);
    // Nome diferente: novo atom, maior que o anterior (o contador só
    // avança; outro teste pode registrar entre os dois, então não
    // afirmar o valor exato nem a consecutividade).
    write_cstr(&mut m, name, "TestClassB");
    let atom_b = user32(&mut m, "RegisterClassA", &[wc]);
    assert!(atom_b > atom, "atom_b={atom_b:#x} atom={atom:#x}");
    // WNDCLASS nula: 0.
    assert_eq!(user32(&mut m, "RegisterClassA", &[0]), 0);
}

#[test]
fn register_class_ex_a_guarda_classe() {
    let mut m = new_machine();
    let name = SCRATCH + 0x100;
    let wc = SCRATCH + 0x200;
    write_cstr(&mut m, name, "TestClassEx");
    write_wndclassex(&mut m, wc, 0x0040_B000, name);
    // Atom seguinte ao do teste anterior (0xC003, pois o teste anterior
    // registrou 2 classes). O valor exato depende da ordem dos testes;
    // o que importa é ser um atom novo e instalar o WndProc.
    let atom = user32(&mut m, "RegisterClassExA", &[wc]);
    assert!(atom >= 0xC001, "atom={atom:#x}");
    assert_eq!(m.wndproc(), 0x0040_B000);
    // Duplicata: 0.
    assert_eq!(user32(&mut m, "RegisterClassExA", &[wc]), 0);
}

#[test]
fn get_dc_aloca_e_release_dc_libera() {
    let mut m = new_machine();
    let h1 = user32(&mut m, "GetDC", &[MAIN_HWND]);
    assert!(h1 >= 0x0002_0000, "hdc={h1:#x}");
    let h2 = user32(&mut m, "GetDC", &[MAIN_HWND]);
    assert_ne!(h1, h2, "cada GetDC devolve um handle distinto");
    // ReleaseDC libera (1); de novo, ou handle desconhecido, é 0.
    assert_eq!(user32(&mut m, "ReleaseDC", &[MAIN_HWND, h1]), 1);
    assert_eq!(user32(&mut m, "ReleaseDC", &[MAIN_HWND, h1]), 0);
    assert_eq!(user32(&mut m, "ReleaseDC", &[MAIN_HWND, 0x9999_9999]), 0);
    assert_eq!(user32(&mut m, "ReleaseDC", &[MAIN_HWND, h2]), 1);
    // GetDC(NULL) = DC da tela.
    let hs = user32(&mut m, "GetDC", &[0]);
    assert!(hs >= 0x0002_0000);
    assert_eq!(user32(&mut m, "ReleaseDC", &[0, hs]), 1);
}

#[test]
fn fill_rect_valida_e_preenche() {
    let mut m = new_machine();
    let hdc = user32(&mut m, "GetDC", &[MAIN_HWND]);
    let rc = SCRATCH + 0x100;
    // RECT (10, 20, 110, 120).
    m.mem.write_u32(rc, 10).unwrap();
    m.mem.write_u32(rc + 4, 20).unwrap();
    m.mem.write_u32(rc + 8, 110).unwrap();
    m.mem.write_u32(rc + 12, 120).unwrap();
    let white = user32(&mut m, "GetStockObject", &[0]); // WHITE_BRUSH
    assert_eq!(white, 0x0003_0000);
    // Válido: 1.
    assert_eq!(user32(&mut m, "FillRect", &[hdc, rc, white]), 1);
    // Brush preto também é válido.
    let black = user32(&mut m, "GetStockObject", &[4]); // BLACK_BRUSH
    assert_eq!(user32(&mut m, "FillRect", &[hdc, rc, black]), 1);
    // DC inválido: 0.
    assert_eq!(user32(&mut m, "FillRect", &[0x9999_9999, rc, white]), 0);
    // Retângulo nulo: 0.
    assert_eq!(user32(&mut m, "FillRect", &[hdc, 0, white]), 0);
    // Brush nulo: 0.
    assert_eq!(user32(&mut m, "FillRect", &[hdc, rc, 0]), 0);
    assert_eq!(user32(&mut m, "ReleaseDC", &[MAIN_HWND, hdc]), 1);
}

#[test]
fn load_icon_cursor_bitmap_cache_por_recurso() {
    let mut m = new_machine();
    let n1 = SCRATCH + 0x100;
    let n2 = SCRATCH + 0x200;
    write_cstr(&mut m, n1, "IDI_APP");
    write_cstr(&mut m, n2, "IDI_OTHER");
    // Ícone: mesmo recurso -> mesmo handle; outro recurso -> outro.
    let i1 = user32(&mut m, "LoadIconA", &[0x0040_0000, n1]);
    assert!(i1 >= 0x0001_1000, "ícone={i1:#x}");
    assert_eq!(user32(&mut m, "LoadIconA", &[0x0040_0000, n1]), i1);
    let i2 = user32(&mut m, "LoadIconA", &[0x0040_0000, n2]);
    assert_ne!(i1, i2);
    // Mesmo nome, outro hInstance -> outro handle.
    assert_ne!(
        user32(&mut m, "LoadIconA", &[0x0040_1000, n1]),
        i1
    );
    // Nome nulo: 0.
    assert_eq!(user32(&mut m, "LoadIconA", &[0x0040_0000, 0]), 0);
    // Cursor por id (MAKEINTRESOURCE): IDC_ARROW (32512).
    let c1 = user32(&mut m, "LoadCursorA", &[0, 32512]);
    assert!(c1 >= 0x0001_2000, "cursor={c1:#x}");
    assert_eq!(user32(&mut m, "LoadCursorA", &[0, 32512]), c1);
    assert_ne!(user32(&mut m, "LoadCursorA", &[0, 32513]), c1);
    // Bitmap por id: mesmo id -> mesmo handle.
    let b1 = user32(&mut m, "LoadBitmapA", &[0x0040_0000, 101]);
    assert!(b1 >= 0x0001_3000, "bitmap={b1:#x}");
    assert_eq!(user32(&mut m, "LoadBitmapA", &[0x0040_0000, 101]), b1);
    assert_ne!(user32(&mut m, "LoadBitmapA", &[0x0040_0000, 102]), b1);
    // O cursor carregado é aceito pelo SetCursor.
    assert_eq!(user32(&mut m, "SetCursor", &[c1]), 0x0001_0002);
}

#[test]
fn message_box_a_botao_padrao_por_tipo() {
    let mut m = new_machine();
    let text = SCRATCH + 0x100;
    let cap = SCRATCH + 0x200;
    write_cstr(&mut m, text, "Salvar?");
    write_cstr(&mut m, cap, "Jogo");
    // MB_OK -> IDOK (1).
    assert_eq!(user32(&mut m, "MessageBoxA", &[0, text, cap, 0]), 1);
    // MB_OKCANCEL -> IDOK (1); com DEFBUTTON2 -> IDCANCEL (2).
    assert_eq!(user32(&mut m, "MessageBoxA", &[0, text, cap, 1]), 1);
    assert_eq!(user32(&mut m, "MessageBoxA", &[0, text, cap, 1 | 0x100]), 2);
    // MB_ABORTRETRYIGNORE -> IDABORT (3).
    assert_eq!(user32(&mut m, "MessageBoxA", &[0, text, cap, 2]), 3);
    // MB_YESNOCANCEL -> IDYES (6); DEFBUTTON3 -> IDCANCEL (2).
    assert_eq!(user32(&mut m, "MessageBoxA", &[0, text, cap, 3]), 6);
    assert_eq!(
        user32(&mut m, "MessageBoxA", &[0, text, cap, 3 | 0x200]),
        2
    );
    // MB_YESNO -> IDYES (6); DEFBUTTON2 -> IDNO (7).
    assert_eq!(user32(&mut m, "MessageBoxA", &[0, text, cap, 4]), 6);
    assert_eq!(user32(&mut m, "MessageBoxA", &[0, text, cap, 4 | 0x100]), 7);
    // MB_RETRYCANCEL -> IDRETRY (4).
    assert_eq!(user32(&mut m, "MessageBoxA", &[0, text, cap, 5]), 4);
    // MB_CANCELTRYCONTINUE -> IDCANCEL (2).
    assert_eq!(user32(&mut m, "MessageBoxA", &[0, text, cap, 6]), 2);
    // Texto/caption nulos: não falha, devolve o padrão.
    assert_eq!(user32(&mut m, "MessageBoxA", &[0, 0, 0, 0]), 1);
}

#[test]
fn send_dlg_item_message_combo_estado() {
    let mut m = new_machine();
    let hdlg: u32 = 0x0001_5000;
    let id: u32 = 1001;
    let s1 = SCRATCH + 0x100;
    let s2 = SCRATCH + 0x200;
    let out = SCRATCH + 0x300;
    write_cstr(&mut m, s1, "640x480");
    write_cstr(&mut m, s2, "800x600");
    let dlg = |m: &mut emu_core::Machine, msg: u32, w: u32, l: u32| -> u32 {
        user32(m, "SendDlgItemMessageA", &[hdlg, id, msg, w, l])
    };
    // Combo vazio: count 0, cursel CB_ERR (-1).
    assert_eq!(dlg(&mut m, 0x146, 0, 0), 0); // CB_GETCOUNT
    assert_eq!(dlg(&mut m, 0x147, 0, 0), 0xFFFF_FFFF); // CB_GETCURSEL
    // Adiciona dois itens (índices 0 e 1).
    assert_eq!(dlg(&mut m, 0x143, 0, s1), 0); // CB_ADDSTRING
    assert_eq!(dlg(&mut m, 0x143, 0, s2), 1);
    assert_eq!(dlg(&mut m, 0x146, 0, 0), 2);
    // Sem seleção: cursel -1; seleciona o 1 (devolve a anterior, -1).
    assert_eq!(dlg(&mut m, 0x147, 0, 0), 0xFFFF_FFFF);
    assert_eq!(dlg(&mut m, 0x14E, 1, 0), 0xFFFF_FFFF); // CB_SETCURSEL
    assert_eq!(dlg(&mut m, 0x147, 0, 0), 1);
    // Texto do item 0.
    assert_eq!(dlg(&mut m, 0x148, 0, out), 7); // CB_GETLBTEXT
    assert_eq!(read_cstr(&m, out), "640x480");
    assert_eq!(dlg(&mut m, 0x149, 1, 0), 7); // CB_GETLBTEXTLEN
    assert_eq!(dlg(&mut m, 0x148, 99, out), 0xFFFF_FFFF); // fora da faixa
    // Seleção fora da faixa: CB_ERR, sem mudar.
    assert_eq!(dlg(&mut m, 0x14E, 99, 0), 0xFFFF_FFFF);
    assert_eq!(dlg(&mut m, 0x147, 0, 0), 1);
    // Limpa: count 0, cursel -1.
    assert_eq!(dlg(&mut m, 0x14B, 0, 0), 0); // CB_RESETCONTENT
    assert_eq!(dlg(&mut m, 0x146, 0, 0), 0);
    assert_eq!(dlg(&mut m, 0x147, 0, 0), 0xFFFF_FFFF);
}

#[test]
fn send_dlg_item_message_check_e_edit() {
    let mut m = new_machine();
    let hdlg: u32 = 0x0001_6000;
    let check_id: u32 = 2001;
    let edit_id: u32 = 2002;
    let s = SCRATCH + 0x100;
    let out = SCRATCH + 0x200;
    // Check: nasce 0; SETCHECK(1) -> GETCHECK 1; SETCHECK(0) -> 0.
    assert_eq!(
        user32(&mut m, "SendDlgItemMessageA", &[hdlg, check_id, 0xF0, 0, 0]),
        0
    ); // BM_GETCHECK
    assert_eq!(
        user32(&mut m, "SendDlgItemMessageA", &[hdlg, check_id, 0xF1, 1, 0]),
        0
    ); // BM_SETCHECK
    assert_eq!(
        user32(&mut m, "SendDlgItemMessageA", &[hdlg, check_id, 0xF0, 0, 0]),
        1
    );
    assert_eq!(
        user32(&mut m, "SendDlgItemMessageA", &[hdlg, check_id, 0xF1, 0, 0]),
        0
    );
    assert_eq!(
        user32(&mut m, "SendDlgItemMessageA", &[hdlg, check_id, 0xF0, 0, 0]),
        0
    );
    // Edit: SETTEXT guarda; GETTEXT copia e devolve o tamanho.
    write_cstr(&mut m, s, "Jogador 1");
    assert_eq!(
        user32(&mut m, "SendDlgItemMessageA", &[hdlg, edit_id, 0x0C, 0, s]),
        1
    ); // WM_SETTEXT
    assert_eq!(
        user32(&mut m, "SendDlgItemMessageA", &[hdlg, edit_id, 0x0D, 64, out]),
        9
    ); // WM_GETTEXT
    assert_eq!(read_cstr(&m, out), "Jogador 1");
    // Buffer pequeno: trunca.
    assert_eq!(
        user32(&mut m, "SendDlgItemMessageA", &[hdlg, edit_id, 0x0D, 5, out]),
        4
    );
    assert_eq!(read_cstr(&m, out), "Joga");
    // Controles independentes (outro hDlg/id não vê este texto).
    assert_eq!(
        user32(
            &mut m,
            "SendDlgItemMessageA",
            &[hdlg, 2003, 0x0D, 64, out]
        ),
        0
    );
}

#[test]
fn set_focus_e_set_active_window_rastreiam() {
    let mut m = new_machine();
    create_window(&mut m);
    // A janela principal nasce com foco e ativa.
    assert_eq!(user32(&mut m, "GetFocus", &[]), MAIN_HWND);
    assert_eq!(user32(&mut m, "GetActiveWindow", &[]), MAIN_HWND);
    // Cria estado para uma segunda janela (0x1234) via SetWindowLongA.
    assert_eq!(
        user32(&mut m, "SetWindowLongA", &[0x1234, (-21i32) as u32, 0]),
        0
    );
    // SetFocus(0x1234): devolve a anterior (MAIN_HWND); GetFocus muda.
    assert_eq!(user32(&mut m, "SetFocus", &[0x1234]), MAIN_HWND);
    assert_eq!(user32(&mut m, "GetFocus", &[]), 0x1234);
    // Mensagens postadas: WM_KILLFOCUS (principal) e WM_SETFOCUS (0x1234).
    assert_eq!(m.peek_msg(), Some((MAIN_HWND, 0x0008, 0, 0)));
    assert_eq!(m.pop_msg(), Some((MAIN_HWND, 0x0008, 0, 0)));
    assert_eq!(m.peek_msg(), Some((0x1234, 0x0007, 0, 0)));
    assert_eq!(m.pop_msg(), Some((0x1234, 0x0007, 0, 0)));
    // Volta o foco: devolve 0x1234.
    assert_eq!(user32(&mut m, "SetFocus", &[MAIN_HWND]), 0x1234);
    assert_eq!(user32(&mut m, "GetFocus", &[]), MAIN_HWND);
    // HWND inválido: 0, sem mudar.
    assert_eq!(user32(&mut m, "SetFocus", &[0x9999]), 0);
    assert_eq!(user32(&mut m, "GetFocus", &[]), MAIN_HWND);
    // SetActiveWindow(0x1234): devolve a anterior (MAIN_HWND).
    assert_eq!(user32(&mut m, "SetActiveWindow", &[0x1234]), MAIN_HWND);
    assert_eq!(user32(&mut m, "GetActiveWindow", &[]), 0x1234);
    assert_eq!(
        user32(&mut m, "SetActiveWindow", &[MAIN_HWND]),
        0x1234
    );
    assert_eq!(user32(&mut m, "GetActiveWindow", &[]), MAIN_HWND);
    // HWND inválido ou nulo: 0, sem mudar.
    assert_eq!(user32(&mut m, "SetActiveWindow", &[0x9999]), 0);
    assert_eq!(user32(&mut m, "SetActiveWindow", &[0]), 0);
    assert_eq!(user32(&mut m, "GetActiveWindow", &[]), MAIN_HWND);
}

#[test]
fn change_display_settings_grava_modo_corrente() {
    let mut m = new_machine();
    let mode = SCRATCH + 0x100;
    let mode2 = SCRATCH + 0x200;
    // DEVMODE: dmFields = todos os 4 campos; 32bpp, 800x600 @60.
    let fields: u32 = 0x0004_0000 | 0x0008_0000 | 0x0010_0000 | 0x0040_0000;
    m.mem.write_u32(mode + 40, fields).unwrap();
    m.mem.write_u32(mode + 0x68, 32).unwrap();
    m.mem.write_u32(mode + 0x6c, 800).unwrap();
    m.mem.write_u32(mode + 0x70, 600).unwrap();
    m.mem.write_u32(mode + 0x78, 60).unwrap();
    // Aplica: 0 (DISP_CHANGE_SUCCESSFUL).
    assert_eq!(
        user32(&mut m, "ChangeDisplaySettingsA", &[mode, 0]),
        0
    );
    // ENUM_CURRENT_SETTINGS devolve o modo aplicado.
    assert_eq!(
        user32(&mut m, "EnumDisplaySettingsA", &[0, 0xFFFF_FFFF, mode2]),
        1
    );
    assert_eq!(m.mem.read_u32(mode2 + 0x68).unwrap(), 32);
    assert_eq!(m.mem.read_u32(mode2 + 0x6c).unwrap(), 800);
    assert_eq!(m.mem.read_u32(mode2 + 0x70).unwrap(), 600);
    assert_eq!(m.mem.read_u32(mode2 + 0x78).unwrap(), 60);
    // CDS_TEST (0x2) não aplica: modo corrente continua 800x600.
    m.mem.write_u32(mode + 0x6c, 1024).unwrap();
    m.mem.write_u32(mode + 0x70, 768).unwrap();
    assert_eq!(
        user32(&mut m, "ChangeDisplaySettingsA", &[mode, 0x2]),
        0
    );
    assert_eq!(
        user32(&mut m, "EnumDisplaySettingsA", &[0, 0xFFFF_FFFF, mode2]),
        1
    );
    assert_eq!(m.mem.read_u32(mode2 + 0x6c).unwrap(), 800);
    // Modo inválido (largura 0): DISP_CHANGE_BADMODE (1).
    m.mem.write_u32(mode + 0x6c, 0).unwrap();
    assert_eq!(
        user32(&mut m, "ChangeDisplaySettingsA", &[mode, 0]),
        1
    );
    // NULL restaura o padrão (1280x720).
    assert_eq!(user32(&mut m, "ChangeDisplaySettingsA", &[0, 0]), 0);
    assert_eq!(
        user32(&mut m, "EnumDisplaySettingsA", &[0, 0xFFFF_FFFF, mode2]),
        1
    );
    assert_eq!(m.mem.read_u32(mode2 + 0x6c).unwrap(), 1280);
    assert_eq!(m.mem.read_u32(mode2 + 0x70).unwrap(), 720);
}

#[test]
fn begin_paint_aloca_dc_e_end_paint_libera() {
    let mut m = new_machine();
    create_window(&mut m);
    assert_eq!(user32(&mut m, "InvalidateRect", &[MAIN_HWND, 0, 1]), 1);
    let paint = SCRATCH + 0x100;
    let hdc = user32(&mut m, "BeginPaint", &[MAIN_HWND, paint]);
    assert!(hdc >= 0x0002_0000, "hdc={hdc:#x}");
    assert_eq!(m.mem.read_u32(paint).unwrap(), hdc); // PAINTSTRUCT.hdc
    assert_eq!(m.mem.read_u32(paint + 4).unwrap(), 1); // fErase
    // O DC do paint aceita FillRect.
    let rc = SCRATCH + 0x200;
    m.mem.write_u32(rc, 0).unwrap();
    m.mem.write_u32(rc + 4, 0).unwrap();
    m.mem.write_u32(rc + 8, 100).unwrap();
    m.mem.write_u32(rc + 12, 100).unwrap();
    let white = user32(&mut m, "GetStockObject", &[0]);
    assert_eq!(user32(&mut m, "FillRect", &[hdc, rc, white]), 1);
    // EndPaint libera o DC: FillRect depois dele falha.
    assert_eq!(user32(&mut m, "EndPaint", &[MAIN_HWND, paint]), 1);
    assert_eq!(user32(&mut m, "FillRect", &[hdc, rc, white]), 0);
    assert_eq!(user32(&mut m, "ReleaseDC", &[MAIN_HWND, hdc]), 0);
    // Um GetDC novo devolve outro handle e pode ser liberado.
    let h2 = user32(&mut m, "GetDC", &[MAIN_HWND]);
    assert_ne!(h2, hdc);
    assert_eq!(user32(&mut m, "ReleaseDC", &[MAIN_HWND, h2]), 1);
}

/// Lote SpongeBob (user32): `ClipCursor` devolve TRUE com e sem
/// retângulo; `GetTopWindow`/`GetWindow` refletem o modelo de janela
/// única (sem filhas/vizinhas); `GetClassLongA(GCL_HMODULE)` devolve a
/// base do módulo principal.
#[test]
fn spongebob_user32_clip_e_janela() {
    let mut m = new_machine();
    let rc = SCRATCH + 0x100;
    for i in 0..4 {
        m.mem.write_u32(rc + 4 * i, i as u32 * 10).unwrap();
    }
    assert_eq!(user32(&mut m, "ClipCursor", &[rc]), 1);
    assert_eq!(user32(&mut m, "ClipCursor", &[0]), 1);
    assert_eq!(user32(&mut m, "GetTopWindow", &[MAIN_HWND]), 0);
    assert_eq!(user32(&mut m, "GetWindow", &[MAIN_HWND, 2]), 0); // GW_HWNDNEXT
    assert_eq!(user32(&mut m, "GetWindow", &[MAIN_HWND, 5]), 0); // GW_CHILD
    assert_eq!(user32(&mut m, "GetWindow", &[MAIN_HWND, 6]), MAIN_HWND); // GW_ENABLEDPOPUP
    assert_eq!(user32(&mut m, "GetClassLongA", &[MAIN_HWND, 0xFFFF_FFF0]), 0x0040_0000);
    assert_eq!(user32(&mut m, "GetClassLongA", &[MAIN_HWND, 0]), 0);
}

/// `MessageBoxIndirectA` lê a MSGBOXPARAMSA (texto +12, título +16,
/// estilo +20) e responde como o MessageBoxA: MB_YESNO (4) com botão
/// padrão 1 devolve IDYES (6).
#[test]
fn spongebob_message_box_indirect() {
    let mut m = new_machine();
    let p = SCRATCH + 0x100;
    let titulo = SCRATCH + 0x200;
    let texto = SCRATCH + 0x300;
    write_cstr(&mut m, titulo, "Titulo");
    write_cstr(&mut m, texto, "Texto");
    m.mem.write_u32(p, 36).unwrap(); // cbSize
    m.mem.write_u32(p + 12, texto).unwrap();
    m.mem.write_u32(p + 16, titulo).unwrap();
    m.mem.write_u32(p + 20, 4).unwrap(); // MB_YESNO
    assert_eq!(user32(&mut m, "MessageBoxIndirectA", &[p]), 6);
    assert_eq!(user32(&mut m, "MessageBoxIndirectA", &[0]), 0);
}

/// Lote SpongeBob (gdi32): `SetTextAlign` devolve o valor anterior
/// (troca-e-devolve); fontes com nome contam 1, NULL/vazio contam 0.
#[test]
fn spongebob_gdi_fontes_e_alinhamento() {
    let mut m = new_machine();
    let fonte = SCRATCH + 0x100;
    write_cstr(&mut m, fonte, "C:\\fonts\\sponge.ttf");
    assert_eq!(call(&mut m, "gdi32.dll", "AddFontResourceA", &[fonte]), 1);
    assert_eq!(call(&mut m, "gdi32.dll", "AddFontResourceA", &[0]), 0);
    assert_eq!(call(&mut m, "gdi32.dll", "RemoveFontResourceA", &[fonte]), 1);
    assert_eq!(call(&mut m, "gdi32.dll", "RemoveFontResourceA", &[0]), 0);
    let prev0 = call(&mut m, "gdi32.dll", "SetTextAlign", &[1, 0x0002_0002]);
    assert_eq!(prev0, 0); // TA_LEFT|TA_TOP inicial
    let prev1 = call(&mut m, "gdi32.dll", "SetTextAlign", &[1, 0]);
    assert_eq!(prev1, 0x0002_0002);
}
