//! Testes de integração: Win32 user32/gdi32 lote 5 — `AdjustWindowRect`,
//! `GetParent`, `IsWindow`, `InvalidateRect`/`ValidateRect`/`UpdateWindow`,
//! `BeginPaint`/`EndPaint`, `IsIconic`, cursor (`SetCursorPos`/
//! `GetCursorPos`/`ShowCursor`/`SetCursor`), captura, `SystemParametersInfoA`,
//! `DefWindowProcA`, `GetStockObject`, pixel format (gdi32).
//!
//! Os statics de `emu-win32-ui` (janelas, cursor, hooks, formatos) são
//! globais por processo — como nos testes de input, rodar com
//! `--test-threads=1`.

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

fn create_window(m: &mut emu_core::Machine, parent: u32) -> u32 {
    let hwnd = call(
        m,
        "user32.dll",
        "CreateWindowExA",
        &[
            0,           // exStyle
            0,           // className (NULL)
            0,           // windowName (NULL)
            0x00CF_0000, // WS_OVERLAPPEDWINDOW
            0,
            0,
            1024,
            768,
            parent,
            0, // menu
            0x0040_0000,
            0, // param
        ],
    );
    assert_eq!(hwnd, MAIN_HWND);
    hwnd
}

fn write_rect(m: &mut emu_core::Machine, addr: u32, r: (i32, i32, i32, i32)) {
    m.mem.write_u32(addr, r.0 as u32).unwrap();
    m.mem.write_u32(addr + 4, r.1 as u32).unwrap();
    m.mem.write_u32(addr + 8, r.2 as u32).unwrap();
    m.mem.write_u32(addr + 12, r.3 as u32).unwrap();
}

fn read_rect(m: &emu_core::Machine, addr: u32) -> (i32, i32, i32, i32) {
    (
        m.mem.read_u32(addr).unwrap() as i32,
        m.mem.read_u32(addr + 4).unwrap() as i32,
        m.mem.read_u32(addr + 8).unwrap() as i32,
        m.mem.read_u32(addr + 12).unwrap() as i32,
    )
}

#[test]
fn adjust_window_rect_expands_by_metrics() {
    let mut m = new_machine();
    // WS_OVERLAPPEDWINDOW: thick frame 4 + caption 24.
    write_rect(&mut m, SCRATCH, (10, 20, 110, 120));
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "AdjustWindowRect",
            &[SCRATCH, 0x00CF_0000, 0]
        ),
        1
    );
    assert_eq!(read_rect(&m, SCRATCH), (6, -8, 114, 124));
    // WS_CAPTION só: borda 3 + caption 24; com menu, top -= 19.
    write_rect(&mut m, SCRATCH, (10, 20, 110, 120));
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "AdjustWindowRect",
            &[SCRATCH, 0x00C0_0000, 1]
        ),
        1
    );
    assert_eq!(read_rect(&m, SCRATCH), (7, -26, 113, 123));
    // Ex com WS_EX_CLIENTEDGE: ±2 em todos os lados.
    write_rect(&mut m, SCRATCH, (10, 20, 110, 120));
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "AdjustWindowRectEx",
            &[SCRATCH, 0x00C0_0000, 0, 0x200]
        ),
        1
    );
    assert_eq!(read_rect(&m, SCRATCH), (5, -9, 115, 125));
    // Rect NULL devolve FALSE.
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "AdjustWindowRect",
            &[0, 0x00CF_0000, 0]
        ),
        0
    );
    // Métricas novas do GetSystemMetrics.
    assert_eq!(call(&mut m, "user32.dll", "GetSystemMetrics", &[2]), 16); // SM_CXVSCROLL
    assert_eq!(call(&mut m, "user32.dll", "GetSystemMetrics", &[15]), 19); // SM_CYMENU
    assert_eq!(call(&mut m, "user32.dll", "GetSystemMetrics", &[32]), 4); // SM_CXSIZEFRAME
    assert_eq!(call(&mut m, "user32.dll", "GetSystemMetrics", &[45]), 2); // SM_CXEDGE
    assert_eq!(call(&mut m, "user32.dll", "GetSystemMetrics", &[43]), 2); // SM_CMOUSEBUTTONS
}

#[test]
fn get_parent_is_window_get_menu_get_dlg_item() {
    let mut m = new_machine();
    create_window(&mut m, 0x0002_0000);
    assert_eq!(
        call(&mut m, "user32.dll", "GetParent", &[MAIN_HWND]),
        0x0002_0000
    );
    assert_eq!(call(&mut m, "user32.dll", "IsWindow", &[MAIN_HWND]), 1);
    assert_eq!(call(&mut m, "user32.dll", "IsWindow", &[0x0000_0001]), 1); // desktop
    assert_eq!(call(&mut m, "user32.dll", "IsWindow", &[0x0000_9999]), 0);
    assert_eq!(call(&mut m, "user32.dll", "GetMenu", &[MAIN_HWND]), 0);
    assert_eq!(
        call(&mut m, "user32.dll", "GetDlgItem", &[MAIN_HWND, 101]),
        0
    );
    // Sem pai: janela de nível superior.
    create_window(&mut m, 0);
    assert_eq!(call(&mut m, "user32.dll", "GetParent", &[MAIN_HWND]), 0);
}

#[test]
fn invalidate_validate_update_window_paint_cycle() {
    let mut m = new_machine();
    create_window(&mut m, 0);
    // InvalidateRect enfileira WM_PAINT (uma só vez).
    assert_eq!(
        call(&mut m, "user32.dll", "InvalidateRect", &[MAIN_HWND, 0, 1]),
        1
    );
    assert_eq!(m.peek_msg(), Some((MAIN_HWND, 0x000F, 0, 0)));
    assert_eq!(
        call(&mut m, "user32.dll", "InvalidateRect", &[MAIN_HWND, 0, 1]),
        1
    );
    assert_eq!(m.pop_msg(), Some((MAIN_HWND, 0x000F, 0, 0)));
    assert_eq!(m.peek_msg(), None);
    // ValidateRect limpa a região; o próximo InvalidateRect gera outro.
    assert_eq!(
        call(&mut m, "user32.dll", "ValidateRect", &[MAIN_HWND, 0]),
        1
    );
    assert_eq!(
        call(&mut m, "user32.dll", "InvalidateRect", &[MAIN_HWND, 0, 0]),
        1
    );
    assert_eq!(m.peek_msg(), Some((MAIN_HWND, 0x000F, 0, 0)));
    // BeginPaint valida (fErase=1, rcPaint = cliente) e devolve o HDC.
    // O valor exato depende da ordem dos testes no processo (o DC é
    // alocado por chamada, round 8); o contrato é ser um handle válido
    // e igual ao escrito na PAINTSTRUCT.
    let hdc = call(&mut m, "user32.dll", "BeginPaint", &[MAIN_HWND, SCRATCH]);
    assert!(hdc >= 0x0002_0000, "hdc={hdc:#x}");
    assert_eq!(m.mem.read_u32(SCRATCH).unwrap(), hdc); // PAINTSTRUCT.hdc
    assert_eq!(m.mem.read_u32(SCRATCH + 4).unwrap(), 1); // fErase
    assert_eq!(read_rect(&m, SCRATCH + 8), (0, 0, 1024, 768));
    assert_eq!(
        call(&mut m, "user32.dll", "EndPaint", &[MAIN_HWND, SCRATCH]),
        1
    );
    // UpdateWindow sem região inválida não envia nada; com região,
    // entrega WM_PAINT ao WndProc (aqui proc==0, sem efeito) e valida.
    assert_eq!(call(&mut m, "user32.dll", "UpdateWindow", &[MAIN_HWND]), 1);
    assert_eq!(m.peek_msg(), Some((MAIN_HWND, 0x000F, 0, 0))); // o da fila
    m.pop_msg();
    assert_eq!(
        call(&mut m, "user32.dll", "InvalidateRect", &[MAIN_HWND, 0, 1]),
        1
    );
    m.pop_msg();
    assert_eq!(call(&mut m, "user32.dll", "UpdateWindow", &[MAIN_HWND]), 1);
    let _ = call(&mut m, "user32.dll", "BeginPaint", &[MAIN_HWND, SCRATCH]);
    assert_eq!(m.mem.read_u32(SCRATCH + 4).unwrap(), 0); // já validada
                                                         // hwnd NULL é FALSE.
    assert_eq!(call(&mut m, "user32.dll", "InvalidateRect", &[0, 0, 1]), 0);
    assert_eq!(call(&mut m, "user32.dll", "ValidateRect", &[0, 0]), 0);
    assert_eq!(call(&mut m, "user32.dll", "UpdateWindow", &[0]), 0);
}

#[test]
fn show_window_tracks_minimized() {
    let mut m = new_machine();
    create_window(&mut m, 0);
    assert_eq!(call(&mut m, "user32.dll", "ShowWindow", &[MAIN_HWND, 5]), 0); // estava escondida
    assert_eq!(call(&mut m, "user32.dll", "IsIconic", &[MAIN_HWND]), 0);
    assert_eq!(call(&mut m, "user32.dll", "ShowWindow", &[MAIN_HWND, 6]), 1); // SW_MINIMIZE
    assert_eq!(call(&mut m, "user32.dll", "IsIconic", &[MAIN_HWND]), 1);
    assert_eq!(call(&mut m, "user32.dll", "ShowWindow", &[MAIN_HWND, 9]), 1); // SW_RESTORE
    assert_eq!(call(&mut m, "user32.dll", "IsIconic", &[MAIN_HWND]), 0);
    assert_eq!(call(&mut m, "user32.dll", "ShowWindow", &[MAIN_HWND, 0]), 1); // SW_HIDE
    assert_eq!(call(&mut m, "user32.dll", "ShowWindow", &[MAIN_HWND, 5]), 0); // estava escondida
}

#[test]
fn cursor_pos_cursor_counter_and_set_cursor() {
    let mut m = new_machine();
    let w = call(&mut m, "user32.dll", "GetSystemMetrics", &[0]);
    let h = call(&mut m, "user32.dll", "GetSystemMetrics", &[1]);
    // Nunca movido: centro do display.
    assert_eq!(call(&mut m, "user32.dll", "GetCursorPos", &[SCRATCH]), 1);
    assert_eq!(m.mem.read_u32(SCRATCH).unwrap(), w / 2);
    assert_eq!(m.mem.read_u32(SCRATCH + 4).unwrap(), h / 2);
    // SetCursorPos guarda; GetCursorPos devolve o guardado.
    assert_eq!(call(&mut m, "user32.dll", "SetCursorPos", &[100, 200]), 1);
    assert_eq!(call(&mut m, "user32.dll", "GetCursorPos", &[SCRATCH]), 1);
    assert_eq!(m.mem.read_u32(SCRATCH).unwrap(), 100);
    assert_eq!(m.mem.read_u32(SCRATCH + 4).unwrap(), 200);
    // ShowCursor: contador relativo (o estado é global por processo).
    let a = call(&mut m, "user32.dll", "ShowCursor", &[1]);
    let b = call(&mut m, "user32.dll", "ShowCursor", &[1]);
    assert_eq!(b, a.wrapping_add(1));
    let c = call(&mut m, "user32.dll", "ShowCursor", &[0]);
    assert_eq!(c, b.wrapping_sub(1));
    let d = call(&mut m, "user32.dll", "ShowCursor", &[0]);
    assert_eq!(d, c.wrapping_sub(1));
    assert_eq!(
        call(&mut m, "user32.dll", "ShowCursor", &[1]),
        d.wrapping_add(1)
    );
    assert_eq!(
        call(&mut m, "user32.dll", "ShowCursor", &[1]),
        d.wrapping_add(2)
    );
    // SetCursor devolve o anterior; nasce com o cursor padrão.
    assert_eq!(
        call(&mut m, "user32.dll", "SetCursor", &[0x0001_0005]),
        0x0001_0002
    );
    assert_eq!(
        call(&mut m, "user32.dll", "SetCursor", &[0x0001_0002]),
        0x0001_0005
    );
}

#[test]
fn capture_set_foreground_bring_to_top() {
    let mut m = new_machine();
    create_window(&mut m, 0);
    assert_eq!(call(&mut m, "user32.dll", "SetCapture", &[MAIN_HWND]), 0);
    assert_eq!(
        call(&mut m, "user32.dll", "SetCapture", &[0x0002_0000]),
        MAIN_HWND
    );
    assert_eq!(call(&mut m, "user32.dll", "ReleaseCapture", &[]), 1);
    assert_eq!(call(&mut m, "user32.dll", "SetCapture", &[MAIN_HWND]), 0);
    assert_eq!(call(&mut m, "user32.dll", "ReleaseCapture", &[]), 1);
    assert_eq!(
        call(&mut m, "user32.dll", "SetForegroundWindow", &[MAIN_HWND]),
        1
    );
    assert_eq!(
        call(&mut m, "user32.dll", "BringWindowToTop", &[MAIN_HWND]),
        1
    );
    // ReleaseDC: GetDC aloca, ReleaseDC libera (1); de novo é 0
    // (round 8: o DC é real, não um handle fixo — o DC do BeginPaint
    // já foi liberado pelo EndPaint no teste do ciclo de paint).
    let hdc = call(&mut m, "user32.dll", "GetDC", &[MAIN_HWND]);
    assert!(hdc >= 0x0002_0000);
    assert_eq!(
        call(&mut m, "user32.dll", "ReleaseDC", &[MAIN_HWND, hdc]),
        1
    );
    assert_eq!(
        call(&mut m, "user32.dll", "ReleaseDC", &[MAIN_HWND, hdc]),
        0
    );
}

#[test]
fn system_parameters_info_table() {
    let mut m = new_machine();
    // SPI_GETBEEP (1) -> 1.
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "SystemParametersInfoA",
            &[1, 0, SCRATCH, 0]
        ),
        1
    );
    assert_eq!(m.mem.read_u32(SCRATCH).unwrap(), 1);
    // SPI_SETKEYBOARDSPEED (11) -> 20; GET (10) lê de volta.
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "SystemParametersInfoA",
            &[11, 0, 20, 0]
        ),
        1
    );
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "SystemParametersInfoA",
            &[10, 0, SCRATCH, 0]
        ),
        1
    );
    assert_eq!(m.mem.read_u32(SCRATCH).unwrap(), 20);
    // SPI_GETMOUSE (3): int[3] = 6, 10, 1.
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "SystemParametersInfoA",
            &[3, 0, SCRATCH, 0]
        ),
        1
    );
    assert_eq!(m.mem.read_u32(SCRATCH).unwrap(), 6);
    assert_eq!(m.mem.read_u32(SCRATCH + 4).unwrap(), 10);
    assert_eq!(m.mem.read_u32(SCRATCH + 8).unwrap(), 1);
    // SPI_GETWORKAREA (48): RECT = tela cheia.
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "SystemParametersInfoA",
            &[48, 0, SCRATCH, 0]
        ),
        1
    );
    assert_eq!(read_rect(&m, SCRATCH), (0, 0, 1024, 768));
    // SPI_GETWHEELSCROLLLINES (104) -> 3; ação desconhecida -> 0.
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "SystemParametersInfoA",
            &[104, 0, SCRATCH, 0]
        ),
        1
    );
    assert_eq!(m.mem.read_u32(SCRATCH).unwrap(), 3);
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "SystemParametersInfoA",
            &[999, 0, SCRATCH, 0]
        ),
        0
    );
}

#[test]
fn def_window_proc_handles_common_messages() {
    let mut m = new_machine();
    create_window(&mut m, 0);
    // WM_PAINT valida a região inválida.
    assert_eq!(
        call(&mut m, "user32.dll", "InvalidateRect", &[MAIN_HWND, 0, 1]),
        1
    );
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "DefWindowProcA",
            &[MAIN_HWND, 0x000F, 0, 0]
        ),
        0
    );
    let _ = call(&mut m, "user32.dll", "BeginPaint", &[MAIN_HWND, SCRATCH]);
    assert_eq!(m.mem.read_u32(SCRATCH + 4).unwrap(), 0); // fErase: já validada
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "DefWindowProcA",
            &[MAIN_HWND, 0x0014, 0, 0]
        ),
        1
    ); // WM_ERASEBKGND
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "DefWindowProcA",
            &[MAIN_HWND, 0x0084, 0, 0]
        ),
        1
    ); // WM_NCHITTEST -> HTCLIENT
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "DefWindowProcA",
            &[MAIN_HWND, 0x0011, 0, 0]
        ),
        1
    ); // WM_QUERYENDSESSION
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "DefWindowProcA",
            &[MAIN_HWND, 0x0005, 0, 0]
        ),
        0
    ); // WM_SIZE
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "DefWindowProcA",
            &[MAIN_HWND, 0x0400, 0, 0]
        ),
        0
    ); // mensagem desconhecida
       // WM_CLOSE destrói a janela (main_hwnd volta a 0).
    assert_eq!(
        call(
            &mut m,
            "user32.dll",
            "DefWindowProcA",
            &[MAIN_HWND, 0x0010, 0, 0]
        ),
        0
    );
    assert_eq!(m.main_hwnd(), 0);
}

#[test]
fn wgl_pixel_format_mirrors_gdi32() {
    let mut m = new_machine();
    assert_eq!(
        call(
            &mut m,
            "opengl32.dll",
            "wglChoosePixelFormat",
            &[0x0002_0000, SCRATCH]
        ),
        1
    );
    assert_eq!(
        call(
            &mut m,
            "opengl32.dll",
            "wglChoosePixelFormat",
            &[0, SCRATCH]
        ),
        0
    );
    assert_eq!(
        call(
            &mut m,
            "opengl32.dll",
            "wglSetPixelFormat",
            &[0x0002_0000, 1, SCRATCH]
        ),
        1
    );
    assert_eq!(
        call(
            &mut m,
            "opengl32.dll",
            "wglSetPixelFormat",
            &[0x0002_0000, 1, SCRATCH]
        ),
        1
    ); // idempotente
    assert_eq!(
        call(
            &mut m,
            "opengl32.dll",
            "wglSetPixelFormat",
            &[0x0002_0000, 2, SCRATCH]
        ),
        0
    );
    assert_eq!(
        call(&mut m, "opengl32.dll", "wglSwapBuffers", &[0x0002_0000]),
        1
    );
    assert_eq!(call(&mut m, "opengl32.dll", "wglSwapBuffers", &[0]), 0);
}

#[test]
fn wgl_context_lifecycle_is_exact_without_a_gl_backend() {
    // Sem backend OpenGL nenhum contexto pode existir; o ciclo de vida
    // wgl* tem que devolver exatamente o que o Windows devolveria nesse
    // estado (MSDN `wglMakeCurrent` + Wine `dlls/opengl32/wgl.c`):
    // - MakeCurrent(hdc, NULL) desliga o contexto corrente (hdc
    //   ignorado) → TRUE; MakeCurrent com handle não-NULL é inválido →
    //   FALSE (nenhum handle pode ser válido: CreateContext nunca cria).
    // - DeleteContext é FALSE para qualquer handle, incluindo NULL.
    // - CreateContext é NULL; GetCurrentContext/GetCurrentDC são NULL
    //   (nenhum contexto pode estar corrente); GetProcAddress é NULL.
    let mut m = new_machine();
    assert_eq!(
        call(&mut m, "opengl32.dll", "wglMakeCurrent", &[0x0002_0000, 0]),
        1
    ); // detach (hdc, NULL)
    assert_eq!(call(&mut m, "opengl32.dll", "wglMakeCurrent", &[0, 0]), 1); // detach (NULL, NULL)
    assert_eq!(
        call(
            &mut m,
            "opengl32.dll",
            "wglMakeCurrent",
            &[0x0002_0000, 0x1234]
        ),
        0
    ); // handle inválido
    assert_eq!(
        call(&mut m, "opengl32.dll", "wglMakeCurrent", &[0, 0x1234]),
        0
    );
    assert_eq!(call(&mut m, "opengl32.dll", "wglDeleteContext", &[0]), 0); // NULL
    assert_eq!(
        call(&mut m, "opengl32.dll", "wglDeleteContext", &[0x1234]),
        0
    ); // handle inválido
    assert_eq!(
        call(&mut m, "opengl32.dll", "wglCreateContext", &[0x0002_0000]),
        0
    );
    assert_eq!(call(&mut m, "opengl32.dll", "wglGetCurrentContext", &[]), 0);
    assert_eq!(call(&mut m, "opengl32.dll", "wglGetCurrentDC", &[]), 0);
    assert_eq!(
        call(&mut m, "opengl32.dll", "wglGetProcAddress", &[SCRATCH]),
        0
    );
}

#[test]
fn get_stock_object_per_id_and_pixel_format() {
    let mut m = new_machine();
    assert_eq!(
        call(&mut m, "user32.dll", "GetStockObject", &[0]),
        0x0003_0000
    ); // WHITE_BRUSH
    assert_eq!(
        call(&mut m, "user32.dll", "GetStockObject", &[4]),
        0x0003_0004
    ); // BLACK_BRUSH
    assert_eq!(
        call(&mut m, "user32.dll", "GetStockObject", &[17]),
        0x0003_0011
    ); // DEFAULT_GUI_FONT
    assert_eq!(call(&mut m, "user32.dll", "GetStockObject", &[20]), 0);
    assert_eq!(
        call(&mut m, "gdi32.dll", "GetStockObject", &[6]),
        0x0003_0006
    ); // WHITE_PEN
       // gdi32: Choose/SetPixelFormat/SwapBuffers.
    assert_eq!(
        call(
            &mut m,
            "gdi32.dll",
            "ChoosePixelFormat",
            &[0x0002_0000, SCRATCH]
        ),
        1
    );
    assert_eq!(
        call(&mut m, "gdi32.dll", "ChoosePixelFormat", &[0, SCRATCH]),
        0
    );
    assert_eq!(
        call(
            &mut m,
            "gdi32.dll",
            "SetPixelFormat",
            &[0x0002_0000, 1, SCRATCH]
        ),
        1
    );
    assert_eq!(
        call(
            &mut m,
            "gdi32.dll",
            "SetPixelFormat",
            &[0x0002_0000, 1, SCRATCH]
        ),
        1
    ); // idempotente
    assert_eq!(
        call(
            &mut m,
            "gdi32.dll",
            "SetPixelFormat",
            &[0x0002_0000, 2, SCRATCH]
        ),
        0
    ); // só existe o índice 1
    assert_eq!(
        call(
            &mut m,
            "gdi32.dll",
            "SetPixelFormat",
            &[0x0002_0001, 2, SCRATCH]
        ),
        0
    );
    assert_eq!(call(&mut m, "gdi32.dll", "SwapBuffers", &[0x0002_0000]), 1);
    assert_eq!(call(&mut m, "gdi32.dll", "SwapBuffers", &[0]), 0);
}
