//! Teste de integração: o estado por janela do user32 é guardado e
//! devolvido (`GetWindowLong`/`SetWindowLong`, título, visibilidade,
//! retângulo, `PtInRect`/`SetRect`, `MapVirtualKeyA`, `GetSysColor`,
//! `FindWindowA`, `TranslateMessage`).

use emu_api::memory::GuestMemory;

const SCRATCH: u32 = 0x1000_0000;
const STACK_TOP: u32 = 0x0030_0000;
const HWND: u32 = 0x0001_2345; // hwnd de teste (não é o MAIN_HWND)
const RECT_ADDR: u32 = SCRATCH + 0x100;
const TEXT_ADDR: u32 = SCRATCH + 0x200;
const MSG_ADDR: u32 = SCRATCH + 0x300;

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

fn user32(m: &mut emu_core::Machine, func: &str, args: &[u32]) -> u32 {
    call_hle(m, "user32.dll", func, args)
}

fn read_u32(m: &emu_core::Machine, addr: u32) -> u32 {
    m.mem.read_u32(addr).unwrap()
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

#[test]
fn window_long_guarda_e_devolve_anterior() {
    let mut m = setup();
    // Defaults: GWL_STYLE = WS_OVERLAPPEDWINDOW|WS_VISIBLE, GWL_HINSTANCE
    // = 0x00400000, GWL_USERDATA = 0.
    assert_eq!(
        user32(&mut m, "GetWindowLongA", &[HWND, (-16i32) as u32]),
        0x10CF_0000
    );
    assert_eq!(
        user32(&mut m, "GetWindowLongA", &[HWND, (-6i32) as u32]),
        0x0040_0000
    );
    assert_eq!(
        user32(&mut m, "GetWindowLongA", &[HWND, (-21i32) as u32]),
        0
    );
    // SetWindowLongA devolve o anterior e guarda o novo (o `this` do jogo).
    let prev = user32(
        &mut m,
        "SetWindowLongA",
        &[HWND, (-21i32) as u32, 0x1234_5678],
    );
    assert_eq!(prev, 0);
    assert_eq!(
        user32(&mut m, "GetWindowLongA", &[HWND, (-21i32) as u32]),
        0x1234_5678
    );
    let prev = user32(
        &mut m,
        "SetWindowLongA",
        &[HWND, (-21i32) as u32, 0x8765_4321],
    );
    assert_eq!(prev, 0x1234_5678);
    assert_eq!(
        user32(&mut m, "GetWindowLongA", &[HWND, (-21i32) as u32]),
        0x8765_4321
    );
    // GWL_STYLE: Set devolve o default anterior.
    let prev = user32(
        &mut m,
        "SetWindowLongA",
        &[HWND, (-16i32) as u32, 0x1000_0000],
    );
    assert_eq!(prev, 0x10CF_0000);
    assert_eq!(
        user32(&mut m, "GetWindowLongA", &[HWND, (-16i32) as u32]),
        0x1000_0000
    );
}

#[test]
fn window_text_guarda_e_copia() {
    let mut m = setup();
    // Título vazio por default.
    assert_eq!(user32(&mut m, "GetWindowTextA", &[HWND, TEXT_ADDR, 64]), 0);
    assert_eq!(read_cstr(&m, TEXT_ADDR), "");
    // SetWindowTextA guarda; GetWindowTextA copia e devolve o tamanho.
    m.mem
        .write(TEXT_ADDR + 0x100, b"Antz Extreme Racing\0")
        .unwrap();
    assert_eq!(
        user32(&mut m, "SetWindowTextA", &[HWND, TEXT_ADDR + 0x100]),
        1
    );
    let n = user32(&mut m, "GetWindowTextA", &[HWND, TEXT_ADDR, 64]);
    assert_eq!(n, 19);
    assert_eq!(read_cstr(&m, TEXT_ADDR), "Antz Extreme Racing");
    // Buffer pequeno: trunca em nMaxCount-1 + NUL.
    let n = user32(&mut m, "GetWindowTextA", &[HWND, TEXT_ADDR, 5]);
    assert_eq!(n, 4);
    assert_eq!(read_cstr(&m, TEXT_ADDR), "Antz");
    // NULL limpa o título.
    assert_eq!(user32(&mut m, "SetWindowTextA", &[HWND, 0]), 1);
    assert_eq!(user32(&mut m, "GetWindowTextA", &[HWND, TEXT_ADDR, 64]), 0);
}

#[test]
fn show_window_devolve_visibilidade_anterior() {
    let mut m = setup();
    // Começa escondida; SW_SHOW (5) mostra e devolve 0 (não estava visível).
    assert_eq!(user32(&mut m, "ShowWindow", &[HWND, 5]), 0);
    // Já visível: devolve 1.
    assert_eq!(user32(&mut m, "ShowWindow", &[HWND, 5]), 1);
    // SW_HIDE (0) esconde e devolve 1 (estava visível).
    assert_eq!(user32(&mut m, "ShowWindow", &[HWND, 0]), 1);
    assert_eq!(user32(&mut m, "ShowWindow", &[HWND, 0]), 0);
}

#[test]
fn set_rect_e_pt_in_rect() {
    let mut m = setup();
    // SetRect escreve left/top/right/bottom.
    assert_eq!(user32(&mut m, "SetRect", &[RECT_ADDR, 10, 20, 110, 120]), 1);
    assert_eq!(read_u32(&m, RECT_ADDR), 10);
    assert_eq!(read_u32(&m, RECT_ADDR + 4), 20);
    assert_eq!(read_u32(&m, RECT_ADDR + 8), 110);
    assert_eq!(read_u32(&m, RECT_ADDR + 12), 120);
    // PtInRect: dentro (borda esquerda/topo incluída, direita/baixo não).
    assert_eq!(
        user32(&mut m, "PtInRect", &[RECT_ADDR, 10, 20]),
        1,
        "canto superior esquerdo"
    );
    assert_eq!(user32(&mut m, "PtInRect", &[RECT_ADDR, 50, 50]), 1);
    assert_eq!(
        user32(&mut m, "PtInRect", &[RECT_ADDR, 109, 119]),
        1,
        "dentro, perto da borda"
    );
    assert_eq!(
        user32(&mut m, "PtInRect", &[RECT_ADDR, 110, 50]),
        0,
        "x == right é fora"
    );
    assert_eq!(
        user32(&mut m, "PtInRect", &[RECT_ADDR, 50, 120]),
        0,
        "y == bottom é fora"
    );
    assert_eq!(user32(&mut m, "PtInRect", &[RECT_ADDR, 9, 50]), 0);
    assert_eq!(user32(&mut m, "PtInRect", &[RECT_ADDR, 50, 19]), 0);
    // RECT nulo: fora.
    assert_eq!(user32(&mut m, "PtInRect", &[0, 50, 50]), 0);
}

#[test]
fn set_window_pos_e_move_window_guardam_retangulo() {
    let mut m = setup();
    // SetWindowPos guarda x/y/w/h; GetWindowRect devolve (x, y, x+w, y+h).
    assert_eq!(
        user32(&mut m, "SetWindowPos", &[HWND, 0, 100, 50, 640, 480, 0]),
        1
    );
    assert_eq!(user32(&mut m, "GetWindowRect", &[HWND, RECT_ADDR]), 1);
    assert_eq!(read_u32(&m, RECT_ADDR), 100);
    assert_eq!(read_u32(&m, RECT_ADDR + 4), 50);
    assert_eq!(read_u32(&m, RECT_ADDR + 8), 740);
    assert_eq!(read_u32(&m, RECT_ADDR + 12), 530);
    // SWP_NOMOVE (0x2): não move; SWP_NOSIZE (0x1): não redimensiona.
    assert_eq!(
        user32(&mut m, "SetWindowPos", &[HWND, 0, 999, 999, 999, 999, 0x2]),
        1
    );
    assert_eq!(user32(&mut m, "GetWindowRect", &[HWND, RECT_ADDR]), 1);
    assert_eq!(read_u32(&m, RECT_ADDR), 100, "NOMOVE mantém x");
    assert_eq!(read_u32(&m, RECT_ADDR + 8), 1099, "NOSIZE não, w=999");
    assert_eq!(
        user32(&mut m, "SetWindowPos", &[HWND, 0, 200, 100, 999, 999, 0x1]),
        1
    );
    assert_eq!(user32(&mut m, "GetWindowRect", &[HWND, RECT_ADDR]), 1);
    assert_eq!(read_u32(&m, RECT_ADDR), 200, "move");
    assert_eq!(read_u32(&m, RECT_ADDR + 8), 1199, "NOSIZE mantém w=999");
    // MoveWindow troca tudo.
    assert_eq!(user32(&mut m, "MoveWindow", &[HWND, 0, 0, 800, 600, 1]), 1);
    assert_eq!(user32(&mut m, "GetWindowRect", &[HWND, RECT_ADDR]), 1);
    assert_eq!(read_u32(&m, RECT_ADDR), 0);
    assert_eq!(read_u32(&m, RECT_ADDR + 8), 800);
    assert_eq!(read_u32(&m, RECT_ADDR + 12), 600);
}

#[test]
fn map_virtual_key_tabela() {
    let mut m = setup();
    // VK_TO_VSC.
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x0D, 0]), 0x1C); // Enter
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x1B, 0]), 0x01); // Esc
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x20, 0]), 0x39); // Espaço
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x41, 0]), 0x1E); // A
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x25, 0]), 0x4B); // Left
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x26, 0]), 0x48); // Up
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x70, 0]), 0x3B); // F1
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x7A, 0]), 0x57); // F11
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x7B, 0]), 0x58); // F12
                                                                    // VSC_TO_VK (inverso).
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x1C, 1]), 0x0D);
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x1E, 1]), 0x41);
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x48, 1]), 0x26);
    // VK_TO_CHAR (sem Shift).
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x41, 2]), b'a' as u32);
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x5A, 2]), b'z' as u32);
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x31, 2]), b'1' as u32);
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x20, 2]), b' ' as u32);
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x0D, 2]), 0x0D);
    // Tecla desconhecida / tipo desconhecido: 0.
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0xFF, 0]), 0);
    assert_eq!(user32(&mut m, "MapVirtualKeyA", &[0x41, 9]), 0);
}

#[test]
fn get_sys_color_tabela() {
    let mut m = setup();
    assert_eq!(user32(&mut m, "GetSysColor", &[5]), 0xFFFFFF); // COLOR_WINDOW
    assert_eq!(user32(&mut m, "GetSysColor", &[8]), 0x000000); // COLOR_WINDOWTEXT
    assert_eq!(user32(&mut m, "GetSysColor", &[15]), 0xD4D0C8); // COLOR_BTNFACE
    assert_eq!(user32(&mut m, "GetSysColor", &[1]), 0x008080); // COLOR_BACKGROUND
    assert_eq!(user32(&mut m, "GetSysColor", &[13]), 0x000080); // COLOR_HIGHLIGHT
    assert_eq!(user32(&mut m, "GetSysColor", &[999]), 0); // índice inválido
}

#[test]
fn translate_message_keydown_vira_wm_char() {
    let mut m = setup();
    // MSG: hwnd, WM_KEYDOWN (0x100), wParam VK_A, lParam 0.
    m.mem.write_u32(MSG_ADDR, HWND).unwrap();
    m.mem.write_u32(MSG_ADDR + 4, 0x0100).unwrap();
    m.mem.write_u32(MSG_ADDR + 8, 0x41).unwrap();
    m.mem.write_u32(MSG_ADDR + 12, 0).unwrap();
    assert_eq!(user32(&mut m, "TranslateMessage", &[MSG_ADDR]), 1);
    // O WM_CHAR ('a') foi postado na fila: PeekMessage o devolve.
    let _msg = [0u32; 7];
    // MSG struct de saída em SCRATCH+0x400.
    let out = SCRATCH + 0x400;
    assert_eq!(
        user32(&mut m, "PeekMessageA", &[out, HWND, 0, 0, 1]),
        1,
        "o WM_CHAR deve estar na fila"
    );
    assert_eq!(read_u32(&m, out + 4), 0x0102); // WM_CHAR
    assert_eq!(read_u32(&m, out + 8), b'a' as u32);
    // Mensagem que não é tecla: não traduz.
    m.mem.write_u32(MSG_ADDR + 4, 0x0201).unwrap(); // WM_LBUTTONDOWN
    assert_eq!(user32(&mut m, "TranslateMessage", &[MSG_ADDR]), 0);
    // Tecla sem char (F1): não traduz.
    m.mem.write_u32(MSG_ADDR + 4, 0x0100).unwrap();
    m.mem.write_u32(MSG_ADDR + 8, 0x70).unwrap(); // VK_F1
    assert_eq!(user32(&mut m, "TranslateMessage", &[MSG_ADDR]), 0);
    // MSG nulo: não traduz.
    assert_eq!(user32(&mut m, "TranslateMessage", &[0]), 0);
}

#[test]
fn find_window_por_titulo_e_classe() {
    let mut m = setup();
    // Cria a janela principal com classe e título.
    m.mem.write(TEXT_ADDR, b"RenderWare\0").unwrap();
    m.mem
        .write(TEXT_ADDR + 0x100, b"Antz Extreme Racing\0")
        .unwrap();
    let hwnd = user32(
        &mut m,
        "CreateWindowExA",
        &[
            0,
            TEXT_ADDR,         // className "RenderWare"
            TEXT_ADDR + 0x100, // windowName "Antz Extreme Racing"
            0x10CF_0000,       // style
            0,
            0,
            640,
            480,
            0,
            0,
            0x0040_0000,
            0,
        ],
    );
    assert_eq!(hwnd, 0x0001_0000);
    // Por título.
    assert_eq!(
        user32(&mut m, "FindWindowA", &[0, TEXT_ADDR + 0x100]),
        0x0001_0000
    );
    // Por classe.
    assert_eq!(user32(&mut m, "FindWindowA", &[TEXT_ADDR, 0]), 0x0001_0000);
    // Por classe + título.
    assert_eq!(
        user32(&mut m, "FindWindowA", &[TEXT_ADDR, TEXT_ADDR + 0x100]),
        0x0001_0000
    );
    // Título que não existe: NULL.
    m.mem.write(TEXT_ADDR + 0x200, b"Outro Jogo\0").unwrap();
    assert_eq!(user32(&mut m, "FindWindowA", &[0, TEXT_ADDR + 0x200]), 0);
    // Classe que não existe: NULL.
    assert_eq!(user32(&mut m, "FindWindowA", &[TEXT_ADDR + 0x200, 0]), 0);
    // Atom 0xC001 (o que RegisterClassExA devolve): casa com a janela
    // criada com o atom.
    let hwnd2 = user32(
        &mut m,
        "CreateWindowExA",
        &[
            0,
            0xC001,
            TEXT_ADDR + 0x100,
            0x10CF_0000,
            0,
            0,
            640,
            480,
            0,
            0,
            0x0040_0000,
            0,
        ],
    );
    assert_eq!(hwnd2, 0x0001_0000);
    assert_eq!(user32(&mut m, "FindWindowA", &[0xC001, 0]), 0x0001_0000);
}
