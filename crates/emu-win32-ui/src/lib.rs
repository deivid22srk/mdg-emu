//! `emu-win32-ui` — HLE de user32/gdi32 mínimo (janela e mensagens).
//!
//! M5: `RegisterClass`/`CreateWindowEx`/loop de mensagens. A janela real é do
//! backend de plataforma; aqui registramos o `WndProc` do guest e sintetizamos
//! mensagens (não há input real ainda). O GDI mínimo vem junto.

#![deny(unsafe_op_in_unsafe_fn)]

use emu_api::hle::{CallingConvention, HleContext, HleFunction, HleHandler, HleModule};
use emu_api::EmuResult;

/// HWND sintético da janela principal.
const MAIN_HWND: u32 = 0x0001_0000;
/// HINSTANCE sintético.
const HINSTANCE: u32 = 0x0040_0000;

/// Índices do `GetWindowLong`/`SetWindowLong`.
const GWL_WNDPROC: i32 = -4;
const GWL_HINSTANCE: i32 = -6;
const GWL_STYLE: i32 = -16;
const GWL_EXSTYLE: i32 = -20;
const GWL_USERDATA: i32 = -21;

/// Estado por janela, guardado num static (o mesmo padrão do `AUTOENTER`
/// do PeekMessageA e do set de `acquired` do DirectInput). O emulador só
/// tem uma janela principal, mas o store é chaveado por hwnd para o caso
/// de diálogos.
struct WindowState {
    /// `GetWindowLong`/`SetWindowLong` por índice (GWL_*).
    longs: std::collections::HashMap<i32, u32>,
    /// Título da janela (`SetWindowText`/`GetWindowText`).
    title: String,
    /// Nome da classe (`CreateWindowExA`) ou atom (0xC001).
    class_name: String,
    class_atom: u32,
    /// Visibilidade (`ShowWindow`).
    visible: bool,
    /// Retângulo da janela (`SetWindowPos`/`MoveWindow`); `None` = nunca
    /// posicionada (o `GetWindowRect` devolve o tamanho do display).
    rect: Option<(i32, i32, i32, i32)>,
    /// HWND do pai (`CreateWindowExA`, arg 8); 0 = janela de nível superior.
    parent: u32,
    /// Habilitada (`EnableWindow`); janelas nascem habilitadas.
    enabled: bool,
    /// Minimizada (`ShowWindow` com SW_MINIMIZE/SW_SHOWMINIMIZED).
    minimized: bool,
    /// Região inválida (`InvalidateRect` marca, `ValidateRect`/`BeginPaint`
    /// limpam); com a região inválida há um WM_PAINT na fila.
    invalid: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            longs: std::collections::HashMap::new(),
            title: String::new(),
            class_name: String::new(),
            class_atom: 0,
            visible: false,
            rect: None,
            parent: 0,
            enabled: true,
            minimized: false,
            invalid: false,
        }
    }
}

/// Posição do cursor (`SetCursorPos`/`GetCursorPos`); `None` = nunca
/// movido (o `GetCursorPos` devolve o centro do display, como antes).
static CURSOR_POS: std::sync::LazyLock<std::sync::Mutex<Option<(i32, i32)>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

/// Contador de display do cursor (`ShowCursor`): o cursor é visível
/// quando o contador é >= 0; nasce em 0 (visível).
static CURSOR_COUNT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// Cursor corrente (`SetCursor`); nasce com o cursor padrão (o mesmo
/// handle falso que o `LoadCursorA` devolve).
static CURSOR_HANDLE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x0001_0002);

/// HWND com a captura de mouse (`SetCapture`); 0 = nenhuma.
static CAPTURE_HWND: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Hooks instalados (`SetWindowsHookExA`): handle -> (idHook, lpfn,
/// dwThreadId). O proc do jogo nunca é chamado pelo emulador (não há
/// loop de hooks do Windows — o teclado chega via DirectInput/WM_KEYDOWN);
/// o registro existe para o `UnhookWindowsHookEx` validar o handle e para
/// cada instalação devolver um handle único.
static HOOKS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<u32, (u32, u32, u32)>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));
static NEXT_HOOK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x0000_C001);

/// Formato de pixel escolhido por DC (`SetPixelFormat`, gdi32).
static PIXEL_FORMATS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u32, u32>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

static WINDOWS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<u32, WindowState>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

fn with_window<T>(hwnd: u32, f: impl FnOnce(&mut WindowState) -> T) -> T {
    let mut map = WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
    let state = map.entry(hwnd).or_default();
    f(state)
}

fn window_title(hwnd: u32) -> String {
    WINDOWS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&hwnd)
        .map(|w| w.title.clone())
        .unwrap_or_default()
}

/// Tabela virtual-key → scan code (Set 1 do PS/2) e → char (sem Shift).
/// Só as teclas que os jogos usam (setas, Enter, Esc, Espaço, letras,
/// dígitos, F1–F12, numpad).
fn vk_to_scancode(vk: u32) -> u32 {
    match vk {
        0x08 => 0x0E, // VK_BACK
        0x09 => 0x0F, // VK_TAB
        0x0D => 0x1C, // VK_RETURN
        0x10 => 0x2A, // VK_SHIFT
        0x11 => 0x1D, // VK_CONTROL
        0x12 => 0x38, // VK_MENU (Alt)
        0x1B => 0x01, // VK_ESCAPE
        0x20 => 0x39, // VK_SPACE
        0x25 => 0x4B, // VK_LEFT
        0x26 => 0x48, // VK_UP
        0x27 => 0x4D, // VK_RIGHT
        0x28 => 0x50, // VK_DOWN
        0x30 => 0x0B, // VK_0
        0x31..=0x39 => vk - 0x31 + 0x02, // VK_1..VK_9
        0x41 => 0x1E, // A
        0x42 => 0x30, // B
        0x43 => 0x2E, // C
        0x44 => 0x20, // D
        0x45 => 0x12, // E
        0x46 => 0x21, // F
        0x47 => 0x22, // G
        0x48 => 0x23, // H
        0x49 => 0x17, // I
        0x4A => 0x24, // J
        0x4B => 0x25, // K
        0x4C => 0x26, // L
        0x4D => 0x32, // M
        0x4E => 0x31, // N
        0x4F => 0x18, // O
        0x50 => 0x19, // P
        0x51 => 0x10, // Q
        0x52 => 0x13, // R
        0x53 => 0x1F, // S
        0x54 => 0x14, // T
        0x55 => 0x16, // U
        0x56 => 0x2F, // V
        0x57 => 0x11, // W
        0x58 => 0x2D, // X
        0x59 => 0x15, // Y
        0x5A => 0x2C, // Z
        0x60 => 0x52, // VK_NUMPAD0
        0x61 => 0x4F, // VK_NUMPAD1
        0x62 => 0x50, // VK_NUMPAD2
        0x63 => 0x51, // VK_NUMPAD3
        0x64 => 0x4B, // VK_NUMPAD4
        0x65 => 0x4C, // VK_NUMPAD5
        0x66 => 0x4D, // VK_NUMPAD6
        0x67 => 0x47, // VK_NUMPAD7
        0x68 => 0x48, // VK_NUMPAD8
        0x69 => 0x49, // VK_NUMPAD9
        0x6A => 0x37, // VK_MULTIPLY
        0x6B => 0x4E, // VK_ADD
        0x6D => 0x4A, // VK_SUBTRACT
        0x6E => 0x53, // VK_DECIMAL
        0x6F => 0x35, // VK_DIVIDE
        0x70..=0x79 => vk - 0x70 + 0x3B, // VK_F1..VK_F10
        0x7A => 0x57, // VK_F11
        0x7B => 0x58, // VK_F12
        0xA0 => 0x2A, // VK_LSHIFT
        0xA1 => 0x36, // VK_RSHIFT
        0xA2 => 0x1D, // VK_LCONTROL
        0xA3 => 0x1D, // VK_RCONTROL (estendido)
        0xA4 => 0x38, // VK_LMENU
        0xA5 => 0x38, // VK_RMENU (estendido)
        _ => 0,
    }
}

/// Scan code (Set 1) → virtual key (o inverso de `vk_to_scancode` para as
/// teclas da tabela; 0 quando o scan code não tem tecla).
fn scancode_to_vk(sc: u32) -> u32 {
    // Inverte a tabela percorrendo as teclas conhecidas.
    for vk in 0x08u32..=0xA5 {
        if vk_to_scancode(vk) == sc && sc != 0 {
            return vk;
        }
    }
    0
}

/// Virtual key → char (sem Shift, como o `MapVirtualKey` com
/// MAPVK_VK_TO_CHAR): letras minúsculas, dígitos, espaço e controles.
fn vk_to_char(vk: u32) -> u32 {
    match vk {
        0x08 => 0x08, // Backspace
        0x09 => 0x09, // Tab
        0x0D => 0x0D, // Enter -> CR
        0x1B => 0x1B, // Escape
        0x20 => 0x20, // Espaço
        0x30..=0x39 => vk,       // dígitos
        0x41..=0x5A => vk + 0x20, // letras minúsculas
        0x60..=0x69 => vk - 0x60 + b'0' as u32, // numpad
        0x6A => b'*' as u32,
        0x6B => b'+' as u32,
        0x6D => b'-' as u32,
        0x6E => b'.' as u32,
        0x6F => b'/' as u32,
        _ => 0,
    }
}

fn get_active_window(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(if ctx.main_hwnd() != 0 {
        ctx.main_hwnd()
    } else {
        MAIN_HWND
    })
}

fn get_foreground_window(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    get_active_window(ctx)
}

fn register_class_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // WNDCLASS: style(0), lpfnWndProc(4), cbClsExtra(8), cbWndExtra(12),
    // hInstance(16), hIcon(20), hCursor(24), hbrBackground(28),
    // lpszMenuName(32), lpszClassName(36).
    //
    // BUG (Batman, fix 57): esta função só devolvia o atom e NUNCA lia o
    // `lpfnWndProc` nem chamava `set_wndproc` — então `ctx.wndproc()`
    // ficava 0 quando o jogo registra a classe com `RegisterClassA` (e não
    // `RegisterClassExA`). Com isso o fix 56 não funcionou: o
    // `SetWindowLongA(GWL_WNDPROC)` devolvia 0 como "proc anterior", o
    // osr_dx8 guardava 0 em [prev] e o `CallWindowProcA` engolia o
    // WM_KEYDOWN — a tela de idioma não confirmava.
    let wc = ctx.arg32(0)?;
    if wc != 0 {
        if let Ok(proc) = ctx.memory_read_u32(wc + 4) {
            ctx.set_wndproc(proc);
        }
    }
    // Atom sintético não-zero = sucesso.
    Ok(0xC001)
}

fn register_class_ex_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // WNDCLASSEX: cbSize(0), style(4), lpfnWndProc(8), ...
    let wc = ctx.arg32(0)?;
    if wc != 0 {
        if let Ok(proc) = ctx.memory_read_u32(wc + 8) {
            if std::env::var("EMU_TRACE").is_ok() {
                eprintln!("[RegisterClassExA] wc={wc:#x} wndproc={proc:#x}");
            }
            ctx.set_wndproc(proc);
        }
    }
    Ok(0xC001)
}

fn create_window_ex_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    ctx.set_main_hwnd(MAIN_HWND);
    // Guarda classe/título/estilo/retângulo para o GetWindowLong,
    // GetWindowText, FindWindowA e GetWindowRect.
    // CreateWindowExA(exStyle, className, windowName, style, x, y, w, h,
    // parent, menu, hInstance, param).
    let class_arg = ctx.arg32(1).unwrap_or(0);
    let title_arg = ctx.arg32(2).unwrap_or(0);
    let style = ctx.arg32(3).unwrap_or(0);
    let (mut x, mut y, mut w, mut h) = (
        ctx.arg32(4).unwrap_or(0) as i32,
        ctx.arg32(5).unwrap_or(0) as i32,
        ctx.arg32(6).unwrap_or(0) as i32,
        ctx.arg32(7).unwrap_or(0) as i32,
    );
    // CW_USEDEFAULT (0x80000000): usa o tamanho do display.
    let (dw, dh) = ctx.display_size();
    if w as u32 == 0x8000_0000 {
        w = dw as i32;
    }
    if h as u32 == 0x8000_0000 {
        h = dh as i32;
    }
    if x as u32 == 0x8000_0000 {
        x = 0;
    }
    if y as u32 == 0x8000_0000 {
        y = 0;
    }
    let class_name = if class_arg != 0 && class_arg >= 0x10000 {
        ctx.memory_read_cstr(class_arg, 256)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let class_atom = if class_arg != 0 && class_arg < 0x10000 {
        class_arg
    } else {
        0
    };
    let title = if title_arg != 0 {
        ctx.memory_read_cstr(title_arg, 512)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let parent = ctx.arg32(8).unwrap_or(0);
    with_window(MAIN_HWND, |s| {
        s.class_name = class_name;
        s.class_atom = class_atom;
        s.title = title;
        s.longs.insert(GWL_STYLE, style);
        s.rect = Some((x, y, w, h));
        s.parent = parent;
    });
    // A ativação (WM_ACTIVATE/WM_SETFOCUS/WM_PAINT) é agendada no `Machine` e
    // injetada só depois que o engine abrir o `*.stream` do nível — evita
    // renderizar o primeiro frame com o mundo RenderWare ainda vazio.
    ctx.schedule_activate(MAIN_HWND);
    Ok(MAIN_HWND)
}

fn destroy_window(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    ctx.set_main_hwnd(0);
    Ok(1)
}

/// `DefWindowProcA(hwnd, msg, wParam, lParam)`: o procedimento padrão da
/// janela — trata as mensagens que o WndProc do jogo não trata:
/// - WM_CLOSE (0x0010): destrói a janela (WM_DESTROY síncrono ao WndProc,
///   como o `DestroyWindow` real, e limpa o main hwnd);
/// - WM_DESTROY (0x0002): devolve 0 — é o WndProc da aplicação que deve
///   chamar `PostQuitMessage` (o comportamento real; o `DefWindowProc`
///   não posta WM_QUIT);
/// - WM_PAINT (0x000F): valida a região inválida (o `BeginPaint` faria o
///   mesmo) e devolve 0;
/// - WM_ERASEBKGND (0x0014): devolve 1 (o fundo foi "apagado");
/// - WM_SETCURSOR (0x0020): devolve 1 (o cursor de classe foi aplicado);
/// - WM_QUERYENDSESSION (0x0011): devolve 1 (a sessão pode terminar);
/// - WM_NCHITTEST (0x0084): devolve HTCLIENT (1);
/// - resto (WM_SIZE, WM_GETMINMAXINFO, ...): devolve 0.
fn def_window_proc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hwnd = ctx.arg32(0)?;
    let msg = ctx.arg32(1)?;
    let wparam = ctx.arg32(2)?;
    let lparam = ctx.arg32(3)?;
    Ok(match msg {
        0x0010 => {
            // WM_CLOSE: DestroyWindow — WM_DESTROY síncrono ao WndProc
            // (o jogo posta WM_QUIT ali, se tratar a mensagem).
            let _ = ctx.call_wndproc(hwnd, 0x0002, 0, 0);
            ctx.set_main_hwnd(0);
            0
        }
        0x000F => {
            // WM_PAINT: valida a região inválida.
            with_window(hwnd, |s| s.invalid = false);
            0
        }
        0x0014 | 0x0020 | 0x0011 => 1,
        0x0084 => 1, // HTCLIENT
        _ => {
            let _ = (wparam, lparam);
            0
        }
    })
}

fn get_client_rect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let rect = ctx.arg32(1)?;
    let (w, h) = ctx.display_size();
    if rect != 0 {
        ctx.memory_write_u32(rect, 0)?;
        ctx.memory_write_u32(rect + 4, 0)?;
        ctx.memory_write_u32(rect + 8, w)?;
        ctx.memory_write_u32(rect + 12, h)?;
    }
    Ok(1)
}

fn get_window_rect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // O retângulo guardado (CreateWindowExA/SetWindowPos/MoveWindow);
    // sem retângulo guardado, o tamanho do display (comportamento antigo).
    let hwnd = ctx.arg32(0)?;
    let rect = ctx.arg32(1)?;
    if rect != 0 {
        let stored = WINDOWS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&hwnd)
            .and_then(|w| w.rect);
        if let Some((x, y, w, h)) = stored {
            ctx.memory_write_u32(rect, x as u32)?;
            ctx.memory_write_u32(rect + 4, y as u32)?;
            ctx.memory_write_u32(rect + 8, (x + w) as u32)?;
            ctx.memory_write_u32(rect + 12, (y + h) as u32)?;
        } else {
            return get_client_rect(ctx);
        }
    }
    Ok(1)
}

/// `AdjustWindowRect(lpRect, dwStyle, bMenu)`: expande o retângulo do
/// cliente para o retângulo da janela, com as métricas que o
/// `GetSystemMetrics` devolve (borda 3, caption 24, thick frame 4,
/// scrollbar 16, menu 19, edge 2). A ordem é a do Wine (`winpos.c`):
/// frame (thick/dlg/border, exclusivo), caption, scrollbars, menu
/// (e, no Ex, a borda extra do estilo estendido).
fn adjust_rect(
    ctx: &mut dyn HleContext,
    rc: u32,
    style: u32,
    menu: bool,
    ex_style: u32,
) -> EmuResult<u32> {
    if rc == 0 {
        return Ok(0);
    }
    let mut left = ctx.memory_read_u32(rc)? as i32;
    let mut top = ctx.memory_read_u32(rc + 4)? as i32;
    let mut right = ctx.memory_read_u32(rc + 8)? as i32;
    let mut bottom = ctx.memory_read_u32(rc + 12)? as i32;
    if style & 0x0004_0000 != 0 {
        // WS_THICKFRAME
        left -= 4;
        right += 4;
        top -= 4;
        bottom += 4;
    } else if style & 0x0040_0000 != 0 {
        // WS_DLGFRAME
        left -= 3;
        right += 3;
        top -= 3;
        bottom += 3;
    } else if style & 0x0080_0000 != 0 {
        // WS_BORDER
        left -= 3;
        right += 3;
        top -= 3;
        bottom += 3;
    }
    if style & 0x00C0_0000 == 0x00C0_0000 {
        // WS_CAPTION (WS_BORDER|WS_DLGFRAME)
        top -= 24; // SM_CYCAPTION
    }
    if style & 0x0020_0000 != 0 {
        right += 16; // WS_VSCROLL, SM_CXVSCROLL
    }
    if style & 0x0010_0000 != 0 {
        bottom += 16; // WS_HSCROLL, SM_CYHSCROLL
    }
    if menu {
        top -= 19; // SM_CYMENU
    }
    if ex_style & 0x0000_0200 != 0 {
        // WS_EX_CLIENTEDGE
        left -= 2;
        right += 2;
        top -= 2;
        bottom += 2;
    }
    if ex_style & 0x0000_0001 != 0 {
        // WS_EX_DLGMODALFRAME
        left -= 3;
        right += 3;
        top -= 3;
        bottom += 3;
    }
    ctx.memory_write_u32(rc, left as u32)?;
    ctx.memory_write_u32(rc + 4, top as u32)?;
    ctx.memory_write_u32(rc + 8, right as u32)?;
    ctx.memory_write_u32(rc + 12, bottom as u32)?;
    Ok(1)
}

fn adjust_window_rect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let rc = ctx.arg32(0)?;
    let style = ctx.arg32(1)?;
    let menu = ctx.arg32(2)? != 0;
    adjust_rect(ctx, rc, style, menu, 0)
}

fn adjust_window_rect_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let rc = ctx.arg32(0)?;
    let style = ctx.arg32(1)?;
    let menu = ctx.arg32(2)? != 0;
    let ex_style = ctx.arg32(3)?;
    adjust_rect(ctx, rc, style, menu, ex_style)
}

fn get_system_metrics(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let index = ctx.arg32(0)?;
    let (w, h) = ctx.display_size();
    let v = match index {
        0 => w,   // SM_CXSCREEN
        1 => h,   // SM_CYSCREEN
        2 => 16,  // SM_CXVSCROLL
        3 => 16,  // SM_CYHSCROLL
        4 => 24,  // SM_CYCAPTION
        5 => 3,   // SM_CXBORDER
        6 => 3,   // SM_CYBORDER
        7 => 3,   // SM_CXDLGFRAME
        8 => 3,   // SM_CYDLGFRAME
        11 => 32, // SM_CXICON
        12 => 32, // SM_CYICON
        13 => 32, // SM_CXCURSOR
        14 => 32, // SM_CYCURSOR
        15 => 19, // SM_CYMENU
        16 => 1,  // SM_MOUSEPRESENT
        23 => 0,  // SM_SWAPBUTTON
        28 => 112, // SM_CXMIN
        29 => 27, // SM_CYMIN
        32 => 4,  // SM_CXSIZEFRAME
        33 => 4,  // SM_CYSIZEFRAME
        34 => 112, // SM_CXMINTRACK
        35 => 27, // SM_CYMINTRACK
        36 => 4,  // SM_CXDOUBLECLK
        37 => 4,  // SM_CYDOUBLECLK
        43 => 2,  // SM_CMOUSEBUTTONS
        45 => 2,  // SM_CXEDGE
        46 => 2,  // SM_CYEDGE
        _ => 0,
    };
    Ok(v)
}

fn enum_display_settings_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // BOOL EnumDisplaySettingsA(lpszDeviceName, iModeNum, lpDevMode)
    let mode_num = ctx.arg32(1)?;
    let mode = ctx.arg32(2)?;
    if mode == 0 {
        return Ok(0);
    }
    // Lista de resoluções comuns; o índice escolhe uma. ENUM_CURRENT_SETTINGS
    // (0xFFFFFFFF) devolve o modo atual.
    let modes: &[(u32, u32, u32)] = &[
        (640, 480, 60),
        (800, 600, 60),
        (1024, 768, 60),
        (1280, 720, 60),
        (1280, 1024, 60),
        (1600, 900, 60),
        (1920, 1080, 60),
    ];
    let idx = if mode_num == 0xFFFF_FFFF {
        3
    } else {
        mode_num as usize
    };
    // Fora da lista: não há mais modos — devolver 0. Antes caía no modo
    // nativo como "último recurso" e devolvia 1 para QUALQUER índice, então
    // o Batman enumerava modos para sempre (~2M chamadas de
    // EnumDisplaySettingsA num loop sem fim).
    let (w, h, hz) = match modes.get(idx) {
        Some(m) => *m,
        None => return Ok(0),
    };
    // DEVMODEA: dmBitsPerPel=0x68, dmPelsWidth=0x6c, dmPelsHeight=0x70,
    // dmDisplayFrequency=0x78.
    ctx.memory_write_u32(mode.wrapping_add(0x68), 32)?;
    ctx.memory_write_u32(mode.wrapping_add(0x6c), w)?;
    ctx.memory_write_u32(mode.wrapping_add(0x70), h)?;
    ctx.memory_write_u32(mode.wrapping_add(0x78), hz)?;
    Ok(1)
}

fn change_display_settings_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0) // DISP_CHANGE_SUCCESSFUL
}

fn show_window(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // ShowWindow(hwnd, nCmdShow): devolve TRUE se a janela já estava
    // visível antes. SW_HIDE (0) esconde; SW_SHOWMINIMIZED (2) /
    // SW_MINIMIZE (6) minimizam; SW_RESTORE (9) restaura; qualquer outro
    // comando mostra (e desminimiza).
    let hwnd = ctx.arg32(0)?;
    let cmd = ctx.arg32(1)?;
    let was_visible = with_window(hwnd, |s| {
        let prev = s.visible;
        match cmd {
            0 => s.visible = false,
            2 => {
                s.visible = true;
                s.minimized = true;
            }
            6 => s.minimized = true,
            9 => {
                s.visible = true;
                s.minimized = false;
            }
            _ => {
                s.visible = true;
                s.minimized = false;
            }
        }
        prev
    });
    Ok(if was_visible { 1 } else { 0 })
}

fn update_window(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // UpdateWindow(hwnd): se a região está inválida, envia WM_PAINT
    // DIRETAMENTE ao WndProc (síncrono, como o Windows real — não pela
    // fila) e valida a região. Sem região inválida, não envia nada.
    let hwnd = ctx.arg32(0)?;
    if hwnd == 0 {
        return Ok(0);
    }
    let was_invalid = with_window(hwnd, |s| {
        let prev = s.invalid;
        s.invalid = false;
        prev
    });
    if was_invalid {
        // Um WM_PAINT já enfileirado pelo InvalidateRect pode chegar
        // depois pelo loop; é inofensivo (o BeginPaint vê a região vazia).
        let _ = ctx.call_wndproc(hwnd, 0x000F, 0, 0);
    }
    Ok(1)
}

fn invalidate_rect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // InvalidateRect(hwnd, lpRect, bErase): marca a região inválida e
    // enfileira WM_PAINT (uma só vez — o segundo InvalidateRect antes do
    // paint não gera outra mensagem). A região em si não é rastreada
    // (a área do cliente inteira é invalidada); FALSE com hwnd NULL.
    let hwnd = ctx.arg32(0)?;
    if hwnd == 0 {
        return Ok(0);
    }
    let already = with_window(hwnd, |s| {
        let prev = s.invalid;
        s.invalid = true;
        prev
    });
    if !already {
        ctx.post_msg(hwnd, 0x000F, 0, 0); // WM_PAINT
    }
    Ok(1)
}

fn validate_rect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // ValidateRect(hwnd, lpRect): limpa a região inválida. Um WM_PAINT já
    // enfileirado fica na fila (comportamento real — o BeginPaint o
    // valida); FALSE com hwnd NULL.
    let hwnd = ctx.arg32(0)?;
    if hwnd == 0 {
        return Ok(0);
    }
    with_window(hwnd, |s| s.invalid = false);
    Ok(1)
}

fn get_window_long_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // Devolve o valor guardado pelo SetWindowLongA; sem valor guardado,
    // os defaults: GWL_STYLE = WS_OVERLAPPEDWINDOW|WS_VISIBLE,
    // GWL_HINSTANCE = o HINSTANCE sintético, GWL_WNDPROC = o WndProc
    // corrente (o da classe registrada — mesmo motivo do fix 56 em
    // `set_window_long_a`: sem ele o jogo lê 0 e o subclassing quebra),
    // o resto 0.
    let hwnd = ctx.arg32(0)?;
    let index = ctx.arg32(1)? as i32;
    let default = if index == GWL_WNDPROC {
        ctx.wndproc()
    } else {
        match index {
            GWL_STYLE => 0x10CF_0000, // WS_OVERLAPPEDWINDOW|WS_VISIBLE
            GWL_HINSTANCE => HINSTANCE,
            _ => 0,
        }
    };
    let v = with_window(hwnd, |s| {
        if let Some(v) = s.longs.get(&index) {
            *v
        } else {
            default
        }
    });
    Ok(v)
}

fn set_window_long_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetWindowLongA(hwnd, index, value): guarda o valor e devolve o
    // anterior. GWL_WNDPROC (-4) também troca o WndProc do Machine
    // (subclassing — o novo proc passa a receber as mensagens).
    //
    // BUG (Batman, fix 56): o `prev` de GWL_WNDPROC era 0 quando nada
    // tinha sido guardado — mas o WndProc corrente é o da classe registrada
    // (`RegisterClassExA` → `set_wndproc`). No Windows real o SetWindowLong
    // devolve esse proc anterior, e o osr_dx8 o guarda para repassar as
    // mensagens via `CallWindowProcA`; com prev=0 o `CallWindowProcA`
    // engolia tudo (WM_KEYDOWN nunca chegava ao engine) e a tela de idioma
    // não confirmava. Sem valor guardado, GWL_WNDPROC devolve o wndproc
    // corrente.
    let hwnd = ctx.arg32(0)?;
    let index = ctx.arg32(1)? as i32;
    let value = ctx.arg32(2)?;
    let default_prev = if index == GWL_WNDPROC {
        ctx.wndproc()
    } else {
        match index {
            GWL_STYLE => 0x10CF_0000,
            GWL_HINSTANCE => HINSTANCE,
            _ => 0,
        }
    };
    let prev = with_window(hwnd, |s| {
        let prev = s.longs.get(&index).copied().unwrap_or(default_prev);
        s.longs.insert(index, value);
        prev
    });
    if index == GWL_WNDPROC {
        ctx.set_wndproc(value);
    }
    Ok(prev)
}

fn get_cursor_pos(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetCursorPos(lpPoint): devolve a posição guardada pelo SetCursorPos;
    // nunca movido, devolve o centro do display (comportamento antigo).
    let pt = ctx.arg32(0)?;
    if pt != 0 {
        let (x, y) = match *CURSOR_POS.lock().unwrap_or_else(|e| e.into_inner()) {
            Some((x, y)) => (x, y),
            None => {
                let (w, h) = ctx.display_size();
                (w as i32 / 2, h as i32 / 2)
            }
        };
        ctx.memory_write_u32(pt, x as u32)?;
        ctx.memory_write_u32(pt + 4, y as u32)?;
    }
    Ok(1)
}

fn set_cursor_pos(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetCursorPos(x, y): guarda a posição (o GetCursorPos passa a
    // devolvê-la). Sem cursor real na tela, a posição é só estado.
    let x = ctx.arg32(0)? as i32;
    let y = ctx.arg32(1)? as i32;
    *CURSOR_POS.lock().unwrap_or_else(|e| e.into_inner()) = Some((x, y));
    Ok(1)
}

fn client_to_screen(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let _hwnd = ctx.arg32(0)?;
    let pt = ctx.arg32(1)?;
    if pt != 0 {
        // Já está em coordenadas de tela; nada a fazer.
        let _ = ctx.memory_read_u32(pt)?;
    }
    Ok(1)
}

fn message_box_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // Registra o texto para diagnóstico.
    let text = ctx.arg32(1)?;
    let caption = ctx.arg32(2)?;
    let t = ctx
        .memory_read_cstr(text, 512)
        .map(|b| String::from_utf8_lossy(&b).into_owned());
    let c = ctx
        .memory_read_cstr(caption, 512)
        .map(|b| String::from_utf8_lossy(&b).into_owned());
    eprintln!("[MessageBoxA] titulo={c:?} texto={t:?}");
    Ok(1)
}

fn show_cursor(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // ShowCursor(bShow): ajusta o contador de display e devolve o NOVO
    // contador (o cursor é visível quando o contador é >= 0; nasce em 0).
    use std::sync::atomic::Ordering;
    let show = ctx.arg32(0)? != 0;
    let count = if show {
        CURSOR_COUNT.fetch_add(1, Ordering::SeqCst) + 1
    } else {
        CURSOR_COUNT.fetch_sub(1, Ordering::SeqCst) - 1
    };
    Ok(count as u32)
}

fn set_capture(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetCapture(hwnd): guarda a captura e devolve o HWND que tinha a
    // captura antes (0 = nenhuma).
    use std::sync::atomic::Ordering;
    let hwnd = ctx.arg32(0)?;
    Ok(CAPTURE_HWND.swap(hwnd, Ordering::SeqCst))
}

fn release_capture(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // ReleaseCapture(): limpa a captura; devolve TRUE.
    use std::sync::atomic::Ordering;
    CAPTURE_HWND.store(0, Ordering::SeqCst);
    Ok(1)
}

fn get_menu(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetMenu(hwnd): o emulador não cria menus — NULL é a resposta certa.
    Ok(0)
}

fn char_upper_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    if ptr != 0 {
        let len = ctx.arg32(1)?;
        // Se lpString é um ponteiro, converte os `len` bytes; se é um char, idem.
        let mut buf = vec![0u8; len as usize];
        if ctx.memory_read_buf(ptr, &mut buf).is_ok() {
            for b in &mut buf {
                b.make_ascii_uppercase();
            }
            let _ = ctx.memory_write_buf(ptr, &buf);
        }
        return Ok(ptr);
    }
    Ok(0)
}

fn map_virtual_key_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // MapVirtualKeyA(uCode, uMapType): MAPVK_VK_TO_VSC (0) e
    // MAPVK_VSC_TO_VK_EX (3) usam a tabela; MAPVK_VSC_TO_VK (1) é o
    // inverso; MAPVK_VK_TO_CHAR (2) devolve o char sem Shift.
    let code = ctx.arg32(0)?;
    let map_type = ctx.arg32(1)?;
    Ok(match map_type {
        0 | 3 => vk_to_scancode(code),
        1 => scancode_to_vk(code),
        2 => vk_to_char(code),
        _ => 0,
    })
}

/// Ações `SPI_GET*` escalares conhecidas (o `SystemParametersInfoA`
/// guarda os SETs do jogo por cima destes omissos). As ações GET/SET não
/// seguem paridade (GETBEEP=1 é ímpar, GETKEYBOARDSPEED=10 é par) — a
/// classificação é explícita. Ações de estrutura (`GETMOUSE`, `GETWORKAREA`)
/// têm tratamento próprio.
fn spi_get_known(action: u32) -> bool {
    matches!(action, 1 | 3 | 5 | 10 | 14 | 16 | 22 | 25 | 27 | 48 | 56 | 74 | 104 | 112)
}

fn spi_default(action: u32) -> Option<u32> {
    Some(match action {
        1 => 1,   // SPI_GETBEEP
        5 => 1,   // SPI_GETBORDER (multiplicador da borda)
        10 => 31, // SPI_GETKEYBOARDSPEED (0..31)
        14 => 600, // SPI_GETSCREENSAVETIMEOUT (segundos)
        16 => 1,  // SPI_GETSCREENSAVEACTIVE
        22 => 1,  // SPI_GETKEYBOARDDELAY (0..3)
        25 => 1,  // SPI_GETICONTITLEWRAP
        27 => 0,  // SPI_GETMENUDROPALIGNMENT
        56 => 0,  // SPI_GETSHOWSOUNDS
        74 => 0,  // SPI_GETFONTSMOOTHING
        104 => 3, // SPI_GETWHEELSCROLLLINES
        112 => 10, // SPI_GETMOUSESPEED (1..20)
        _ => return None,
    })
}

/// Parâmetros do sistema definidos pelo jogo via `SPI_SET*` (ação GET -> valor).
static SYS_PARAMS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u32, u32>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

fn system_parameters_info_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SystemParametersInfoA(uiAction, uiParam, pvParam, fWinIni):
    // GET lê (pvParam é um ponteiro de saída), SET guarda (pvParam É o
    // valor, nos SETs escalares). Ação desconhecida devolve FALSE (0),
    // como o Windows real. O SET é o GET+1 (exceto SETWORKAREA=47, que
    // é o GETWORKAREA-1 e não é guardado — a área de trabalho é a tela
    // cheia por design).
    let action = ctx.arg32(0)?;
    let pv = ctx.arg32(2)?;
    if spi_get_known(action) {
        return match action {
            3 => {
                // SPI_GETMOUSE: int[3] = threshold1, threshold2, speed.
                if pv != 0 {
                    ctx.memory_write_u32(pv, 6)?;
                    ctx.memory_write_u32(pv + 4, 10)?;
                    ctx.memory_write_u32(pv + 8, 1)?;
                }
                Ok(1)
            }
            48 => {
                // SPI_GETWORKAREA: RECT = área de trabalho (a tela cheia).
                if pv != 0 {
                    let (w, h) = ctx.display_size();
                    ctx.memory_write_u32(pv, 0)?;
                    ctx.memory_write_u32(pv + 4, 0)?;
                    ctx.memory_write_u32(pv + 8, w)?;
                    ctx.memory_write_u32(pv + 12, h)?;
                }
                Ok(1)
            }
            _ => {
                let stored = SYS_PARAMS
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&action)
                    .copied();
                if let Some(v) = stored.or_else(|| spi_default(action)) {
                    if pv != 0 {
                        ctx.memory_write_u32(pv, v)?;
                    }
                    Ok(1)
                } else {
                    Ok(0)
                }
            }
        };
    }
    // SET: ação = GET+1 (ou 47 = SETWORKAREA).
    if action == 47 {
        return Ok(1); // aceito, não guardado (área de trabalho = tela cheia)
    }
    if action > 0 && spi_get_known(action - 1) {
        SYS_PARAMS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(action - 1, pv);
        return Ok(1);
    }
    Ok(0)
}

fn pt_in_rect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // PtInRect(lprc, pt): o POINT vem por valor (pt.x = arg1, pt.y = arg2).
    // Dentro quando left <= x < right e top <= y < bottom.
    let rc = ctx.arg32(0)?;
    let x = ctx.arg32(1)? as i32;
    let y = ctx.arg32(2)? as i32;
    if rc == 0 {
        return Ok(0);
    }
    let left = ctx.memory_read_u32(rc)? as i32;
    let top = ctx.memory_read_u32(rc + 4)? as i32;
    let right = ctx.memory_read_u32(rc + 8)? as i32;
    let bottom = ctx.memory_read_u32(rc + 12)? as i32;
    Ok(if x >= left && x < right && y >= top && y < bottom {
        1
    } else {
        0
    })
}

fn set_window_pos(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetWindowPos(hwnd, hwndInsertAfter, x, y, cx, cy, flags): guarda o
    // retângulo (SWP_NOMOVE=0x2 não move, SWP_NOSIZE=0x1 não redimensiona).
    let hwnd = ctx.arg32(0)?;
    let x = ctx.arg32(2)? as i32;
    let y = ctx.arg32(3)? as i32;
    let cx = ctx.arg32(4)? as i32;
    let cy = ctx.arg32(5)? as i32;
    let flags = ctx.arg32(6)?;
    with_window(hwnd, |s| {
        let (mut rx, mut ry, mut rw, mut rh) =
            s.rect.unwrap_or((0, 0, 0, 0));
        if flags & 0x2 == 0 {
            rx = x;
            ry = y;
        }
        if flags & 0x1 == 0 {
            rw = cx;
            rh = cy;
        }
        s.rect = Some((rx, ry, rw, rh));
    });
    Ok(1)
}

/// `MoveWindow(hwnd, x, y, w, h, repaint)`: move/redimensiona a janela e
/// guarda o retângulo (o `GetWindowRect` passa a devolvê-lo).
fn move_window(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hwnd = ctx.arg32(0)?;
    let x = ctx.arg32(1)? as i32;
    let y = ctx.arg32(2)? as i32;
    let w = ctx.arg32(3)? as i32;
    let h = ctx.arg32(4)? as i32;
    with_window(hwnd, |s| {
        s.rect = Some((x, y, w, h));
    });
    Ok(1)
}

fn is_iconic(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // IsIconic(hwnd): 1 quando a janela está minimizada (ShowWindow com
    // SW_MINIMIZE/SW_SHOWMINIMIZED).
    let hwnd = ctx.arg32(0)?;
    Ok(if with_window(hwnd, |s| s.minimized) { 1 } else { 0 })
}

fn load_icon_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0001_0001)
}

fn load_cursor_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0001_0002)
}

/// `LoadBitmapA(hInstance, lpBitmapName)`: devolve um HBITMAP falso
/// (o bitmap nunca é desenhado — o diálogo é headless).
fn load_bitmap_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0001_0003)
}

fn get_dc(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0002_0000)
}

fn release_dc(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // ReleaseDC(hwnd, hdc): devolve 1 — o DC é sintético (o GetDC
    // devolve um handle fixo), então não há nada para liberar.
    Ok(1)
}

fn fill_rect(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn set_rect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetRect(lprc, xLeft, yTop, xRight, yBottom): escreve o retângulo.
    let rc = ctx.arg32(0)?;
    if rc != 0 {
        ctx.memory_write_u32(rc, ctx.arg32(1)?)?;
        ctx.memory_write_u32(rc + 4, ctx.arg32(2)?)?;
        ctx.memory_write_u32(rc + 8, ctx.arg32(3)?)?;
        ctx.memory_write_u32(rc + 12, ctx.arg32(4)?)?;
    }
    Ok(1)
}

fn get_stock_object(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetStockObject(fnObject): um handle distinto por objeto de estoque
    // (0..=19: WHITE_BRUSH..DC_PEN); fora da faixa, NULL.
    let id = ctx.arg32(0)?;
    Ok(if id <= 19 { 0x0003_0000 + id } else { 0 })
}

/// Lê uma string UTF-16 (unidades u16 little-endian, terminada em 0)
/// da memória do guest. Não há `memory_read_u16` no trait — lê 2 bytes
/// por unidade com `memory_read_u8`.
fn read_wide_cstr(ctx: &mut dyn HleContext, addr: u32, max_units: usize) -> EmuResult<Vec<u16>> {
    let mut out = Vec::new();
    let mut p = addr;
    for _ in 0..max_units {
        let lo = ctx.memory_read_u8(p)? as u16;
        let hi = ctx.memory_read_u8(p + 1)? as u16;
        let u = lo | (hi << 8);
        if u == 0 {
            break;
        }
        out.push(u);
        p += 2;
    }
    Ok(out)
}

/// `wsprintfW(lpOut, lpFmt, ...)`: a versão wide de `wsprintfA`, espelho
/// dela sobre unidades u16 (ver `wsprintf_a`): formata e devolve o número
/// de caracteres (unidades u16, sem o NUL). Variádico (__cdecl): o HLE só
/// desempilha o endereço de retorno (registrado com 0 args). Suporta
/// %s (wide) %S (ANSI) %c (wide) %C (ANSI) %d %i %u %x %X %% com
/// largura/preenchimento. A saída é UTF-16 + NUL (2 bytes zero).
fn wsprintf_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let out = ctx.arg32(0)?;
    let fmt_ptr = ctx.arg32(1)?;
    let fmt = read_wide_cstr(ctx, fmt_ptr, 4096)?;
    let mut result: Vec<u16> = Vec::new();
    let mut arg_idx = 2u32;
    let mut it = fmt.iter().copied().peekable();
    while let Some(c) = it.next() {
        if c != b'%' as u16 {
            result.push(c);
            continue;
        }
        if it.peek() == Some(&(b'%' as u16)) {
            it.next();
            result.push(b'%' as u16);
            continue;
        }
        let mut left = false;
        let mut zero = false;
        loop {
            match it.peek() {
                Some(&x) if x == b'-' as u16 => {
                    left = true;
                    it.next();
                }
                Some(&x) if x == b'0' as u16 => {
                    zero = true;
                    it.next();
                }
                Some(&x) if x == b'+' as u16 || x == b' ' as u16 || x == b'#' as u16 => {
                    it.next();
                }
                _ => break,
            }
        }
        let mut width_digits: Vec<u16> = Vec::new();
        while let Some(&d) = it.peek() {
            if (d as u8).is_ascii_digit() {
                width_digits.push(d);
                it.next();
            } else {
                break;
            }
        }
        let width: usize = width_digits
            .iter()
            .fold(0usize, |acc, &d| acc * 10 + (d - b'0' as u16) as usize);
        let mut prec: Option<usize> = None;
        if it.peek() == Some(&(b'.' as u16)) {
            it.next();
            let mut prec_digits: Vec<u16> = Vec::new();
            while let Some(&d) = it.peek() {
                if (d as u8).is_ascii_digit() {
                    prec_digits.push(d);
                    it.next();
                } else {
                    break;
                }
            }
            prec = Some(
                prec_digits
                    .iter()
                    .fold(0usize, |acc, &d| acc * 10 + (d - b'0' as u16) as usize),
            );
        }
        let spec = it.next().unwrap_or(0);
        let arg = ctx.arg32(arg_idx)?;
        arg_idx += 1;
        let mut piece: Vec<u16> = match spec {
            x if x == b's' as u16 => {
                let s = read_wide_cstr(ctx, arg, 8192)?;
                match prec {
                    Some(p) => s.into_iter().take(p).collect(),
                    None => s,
                }
            }
            x if x == b'S' as u16 => {
                // %S no W = string ANSI: cada byte vira uma unidade u16.
                let s = ctx.memory_read_cstr(arg, 8192)?;
                let s: Vec<u16> = s.iter().map(|&b| b as u16).collect();
                match prec {
                    Some(p) => s.into_iter().take(p).collect(),
                    None => s,
                }
            }
            x if x == b'c' as u16 => vec![arg as u16],
            x if x == b'C' as u16 => vec![(arg as u8) as u16],
            x if x == b'd' as u16 || x == b'i' as u16 => {
                (arg as i32).to_string().chars().map(|ch| ch as u16).collect()
            }
            x if x == b'u' as u16 => arg.to_string().chars().map(|ch| ch as u16).collect(),
            x if x == b'x' as u16 => format!("{arg:x}").chars().map(|ch| ch as u16).collect(),
            x if x == b'X' as u16 => format!("{arg:X}").chars().map(|ch| ch as u16).collect(),
            _ => vec![b'%' as u16, spec],
        };
        if piece.len() < width {
            let pad = width - piece.len();
            let padch = if zero && !left { b'0' as u16 } else { b' ' as u16 };
            if left {
                piece.resize(piece.len() + pad, padch);
            } else {
                let mut p = vec![padch; pad];
                p.append(&mut piece);
                piece = p;
            }
        }
        result.extend_from_slice(&piece);
    }
    let len = result.len() as u32;
    let mut bytes: Vec<u8> = Vec::with_capacity(result.len() * 2 + 2);
    for u in &result {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    bytes.extend_from_slice(&[0, 0]); // NUL wide
    ctx.memory_write_buf(out, &bytes)?;
    Ok(len)
}

/// `wsprintfA(lpOut, lpFmt, ...)`: formata como sprintf e devolve o número
/// de caracteres (sem o NUL). Variádico (__cdecl): o chamador limpa a
/// pilha; o HLE só desempilha o endereço de retorno (registrado com 0
/// args). Suporta %s %c %d %i %u %x %X %% com largura/preenchimento.
/// (Antz Extreme Racing usa para montar strings como "Processing
/// Textures"; sem isso o run abortava em `UnimplementedImport`.)
///
/// Opera sobre BYTES, não sobre `String` (UTF-8): no Windows real o
/// `wsprintfA` é byte a byte (ANSI) — um byte 0xCC do formato é copiado
/// como um único byte 0xCC, não expandido para os 3 bytes UTF-8 do
/// U+FFFD. A versão anterior usava `String::from_utf8_lossy`, que
/// expandia cada byte não-ASCII para 3 bytes; com o formato lixo de
/// 49 bytes (0xCC) da tabela SFX do Antz (entradas 21/22 sem preencher,
/// .trk com só 1 SFX tipo 5), a saída virava 145 bytes e estourava o
/// buffer de 64 bytes do jogo, corrompendo o contador do loop e
/// faltando em 0x82b0ce98. `%s`/`%c` também são byte a byte (precisão
/// de %s limita bytes, como no C ANSI).
fn wsprintf_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let out = ctx.arg32(0)?;
    let fmt_ptr = ctx.arg32(1)?;
    let fmt = ctx.memory_read_cstr(fmt_ptr, 4096)?;
    let mut result: Vec<u8> = Vec::new();
    let mut arg_idx = 2u32;
    let mut it = fmt.iter().copied().peekable();
    while let Some(c) = it.next() {
        if c != b'%' {
            result.push(c);
            continue;
        }
        if it.peek() == Some(&b'%') {
            it.next();
            result.push(b'%');
            continue;
        }
        let mut left = false;
        let mut zero = false;
        loop {
            match it.peek() {
                Some(b'-') => {
                    left = true;
                    it.next();
                }
                Some(b'0') => {
                    zero = true;
                    it.next();
                }
                Some(b'+') | Some(b' ') | Some(b'#') => {
                    it.next();
                }
                _ => break,
            }
        }
        let mut width_digits: Vec<u8> = Vec::new();
        while let Some(&d) = it.peek() {
            if d.is_ascii_digit() {
                width_digits.push(d);
                it.next();
            } else {
                break;
            }
        }
        let width: usize = std::str::from_utf8(&width_digits)
            .unwrap_or("")
            .parse()
            .unwrap_or(0);
        let mut prec: Option<usize> = None;
        if it.peek() == Some(&b'.') {
            it.next();
            let mut prec_digits: Vec<u8> = Vec::new();
            while let Some(&d) = it.peek() {
                if d.is_ascii_digit() {
                    prec_digits.push(d);
                    it.next();
                } else {
                    break;
                }
            }
            prec = std::str::from_utf8(&prec_digits)
                .unwrap_or("")
                .parse()
                .ok();
        }
        let spec = it.next().unwrap_or(0);
        let arg = ctx.arg32(arg_idx)?;
        arg_idx += 1;
        let mut piece: Vec<u8> = match spec {
            b's' => {
                let s = ctx.memory_read_cstr(arg, 8192)?;
                match prec {
                    Some(p) => s.into_iter().take(p).collect(),
                    None => s,
                }
            }
            b'c' => vec![arg as u8],
            b'd' | b'i' => (arg as i32).to_string().into_bytes(),
            b'u' => arg.to_string().into_bytes(),
            b'x' => format!("{arg:x}").into_bytes(),
            b'X' => format!("{arg:X}").into_bytes(),
            _ => vec![b'%', spec],
        };
        if piece.len() < width {
            let pad = width - piece.len();
            let padch = if zero && !left { b'0' } else { b' ' };
            if left {
                piece.resize(piece.len() + pad, padch);
            } else {
                let mut p = vec![padch; pad];
                p.append(&mut piece);
                piece = p;
            }
        }
        result.extend_from_slice(&piece);
    }
    let len = result.len() as u32;
    ctx.memory_write_buf(out, &result)?;
    ctx.memory_write_buf(out.wrapping_add(len), &[0])?;
    Ok(len)
}

/// HWND falso do diálogo modal headless (distinto do hook `0xC001`).
const DIALOG_HWND: u32 = 0x0000_C002;

/// `DialogBoxParamA(hInstance, lpTemplateName, hWndParent, lpDialogFunc, dwInitParam)`:
/// diálogo modal SEM UI (o emulador é headless). Chama o proc do jogo com
/// WM_INITDIALOG e depois simula o usuário pressionando "Start Game"
/// (WM_COMMAND/IDOK). O proc chama `EndDialog`, que registra o resultado;
/// devolvemos esse resultado (1 = IDOK se o proc não terminou o diálogo).
/// (Antz Extreme Racing: diálogo 101 "Supersonic Presents:" — escolha de
/// placa/modo de vídeo; sem isso o boot parava em `UnimplementedImport`.)
fn dialog_box_param_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let proc = ctx.arg32(3)?;
    let init_param = ctx.arg32(4)?;
    const WM_INITDIALOG: u32 = 0x110;
    const WM_COMMAND: u32 = 0x111;
    const IDOK: u32 = 1;
    if proc != 0 {
        ctx.call_guest(proc, &[DIALOG_HWND, WM_INITDIALOG, 0, init_param])?;
        ctx.call_guest(proc, &[DIALOG_HWND, WM_COMMAND, IDOK, 0])?;
    }
    Ok(ctx.dialog_result().unwrap_or(IDOK))
}

/// `EndDialog(hDlg, nResult)`: encerra o diálogo modal; o resultado fica
/// guardado para `DialogBoxParamA` devolver. Devolve TRUE.
fn end_dialog(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let result = ctx.arg32(1)?;
    ctx.set_dialog_result(result);
    Ok(1)
}

/// `SendDlgItemMessageA(hDlg, nIDDlgItem, Msg, wParam, lParam)`: controles
/// de diálogo não são janelas reais aqui — devolve valores plausíveis para
/// os combos do diálogo de setup (CB_GETCURSEL=0 = primeiro item,
/// CB_GETCOUNT=1, CB_ADDSTRING=0).
fn send_dlg_item_message_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let msg = ctx.arg32(2)?;
    let wparam = ctx.arg32(3)?;
    let lparam = ctx.arg32(4)?;
    const CB_ADDSTRING: u32 = 0x143;
    const CB_GETCOUNT: u32 = 0x146;
    const CB_GETCURSEL: u32 = 0x147;
    const CB_GETLBTEXT: u32 = 0x148;
    const CB_SETCURSEL: u32 = 0x14E;
    const CB_RESETCONTENT: u32 = 0x14B;
    const BM_GETCHECK: u32 = 0xF0;
    const BM_SETCHECK: u32 = 0xF1;
    const WM_GETTEXT: u32 = 0x0D;
    const WM_SETTEXT: u32 = 0x0C;
    Ok(match msg {
        CB_GETCURSEL => 0,
        CB_GETCOUNT => 1,
        CB_ADDSTRING | CB_SETCURSEL | CB_RESETCONTENT | BM_GETCHECK | BM_SETCHECK => 0,
        CB_GETLBTEXT => {
            if lparam != 0 {
                ctx.memory_write_buf(lparam, &[0])?;
            }
            0
        }
        WM_GETTEXT => {
            if lparam != 0 && wparam > 0 {
                ctx.memory_write_buf(lparam, &[0])?;
            }
            0
        }
        WM_SETTEXT => 1,
        _ => 0,
    })
}

/// `SetFocus(hWnd)`: devolve o próprio HWND (não há foco real).
fn set_focus(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(ctx.arg32(0)?)
}

/// `EnableWindow(hWnd, bEnable)`: guarda o estado e devolve TRUE quando a
/// janela já estava habilitada antes (0 quando já estava desabilitada).
fn enable_window(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hwnd = ctx.arg32(0)?;
    let enable = ctx.arg32(1)? != 0;
    let was_enabled = with_window(hwnd, |s| {
        let prev = s.enabled;
        s.enabled = enable;
        prev
    });
    Ok(if was_enabled { 1 } else { 0 })
}

/// `SetActiveWindow(hWnd)`: devolve o HWND ativo anterior (a janela
/// principal, ou 0 se ainda não criada).
fn set_active_window(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(ctx.main_hwnd())
}

/// `GetFocus()`: devolve o HWND com foco (a janela principal, ou 0).
fn get_focus(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(ctx.main_hwnd())
}

fn get_last_active_popup(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(ctx.main_hwnd())
}

fn get_window_text_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetWindowTextA(hwnd, lpString, nMaxCount): copia no máximo
    // nMaxCount-1 chars + NUL; devolve o nº de chars copiados (sem o NUL).
    let hwnd = ctx.arg32(0)?;
    let out = ctx.arg32(1)?;
    let max = ctx.arg32(2)? as usize;
    if out == 0 || max == 0 {
        return Ok(0);
    }
    let title = window_title(hwnd);
    let bytes = title.as_bytes();
    let n = bytes.len().min(max - 1);
    ctx.memory_write_buf(out, &bytes[..n])?;
    ctx.memory_write_buf(out + n as u32, &[0])?;
    Ok(n as u32)
}

fn set_window_text_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetWindowTextA(hwnd, lpString): guarda o título (NULL limpa).
    let hwnd = ctx.arg32(0)?;
    let text = ctx.arg32(1)?;
    let title = if text != 0 {
        ctx.memory_read_cstr(text, 512)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default()
    } else {
        String::new()
    };
    with_window(hwnd, |s| {
        s.title = title;
    });
    Ok(1)
}

fn get_parent(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetParent(hwnd): o pai guardado pelo CreateWindowExA (0 = janela
    // de nível superior).
    let hwnd = ctx.arg32(0)?;
    Ok(with_window(hwnd, |s| s.parent))
}

fn is_window(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // IsWindow(hwnd): 1 quando o handle é a janela do desktop (0x1) ou
    // uma janela criada (está no store); 0 nos outros casos.
    let hwnd = ctx.arg32(0)?;
    Ok(if hwnd == 0x0000_0001
        || WINDOWS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(&hwnd)
    {
        1
    } else {
        0
    })
}

fn get_dlg_item(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetDlgItem(hDlg, nIDDlgItem): o emulador não cria controles de
    // diálogo — NULL é a resposta certa.
    Ok(0)
}

fn set_foreground_window(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetForegroundWindow(hwnd): a janela principal é a única janela — ela
    // já é o foreground; TRUE.
    let _hwnd = ctx.arg32(0)?;
    Ok(1)
}

fn bring_window_to_top(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // BringWindowToTop(hwnd): com uma só janela, ela já está no topo da
    // ordem Z; TRUE.
    let _hwnd = ctx.arg32(0)?;
    Ok(1)
}

fn get_key_state(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(auto_key_state(ctx.arg32(0)?))
}

fn get_async_key_state(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(auto_key_state(ctx.arg32(0)?))
}

/// `SetWindowsHookExA(idHook, lpfn, hmod, dwThreadId)`: instala o hook e
/// devolve um HHOOK único (0xC001 em diante). O proc do jogo nunca é
/// chamado pelo emulador (não há loop de hooks do Windows — o teclado
/// chega via DirectInput/WM_KEYDOWN); o registro existe para o
/// `UnhookWindowsHookEx` validar o handle.
/// (Antz Extreme Racing instala WH_KEYBOARD_LL (13) ou WH_KEYBOARD (2)
/// no WinMain; sem isso o run abortava em `UnimplementedImport`.)
fn set_windows_hook_ex_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    use std::sync::atomic::Ordering;
    let id = ctx.arg32(0)?;
    let proc = ctx.arg32(1)?;
    let _hmod = ctx.arg32(2)?;
    let thread = ctx.arg32(3)?;
    let handle = NEXT_HOOK.fetch_add(1, Ordering::SeqCst);
    HOOKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(handle, (id, proc, thread));
    Ok(handle)
}

/// `UnhookWindowsHookEx(hhk)`: remove o hook; TRUE quando o handle era
/// um hook instalado, FALSE (0) quando o handle nunca existiu.
fn unhook_windows_hook_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hhk = ctx.arg32(0)?;
    Ok(if HOOKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&hhk)
        .is_some()
    {
        1
    } else {
        0
    })
}

/// `CallNextHookEx(hhk, nCode, wParam, lParam)`: passa o evento ao próximo
/// hook da cadeia — não há próximo hook (a cadeia tem só o hook do jogo,
/// cujo proc nunca roda aqui); devolve 0.
fn call_next_hook_ex(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

/// Estado de tecla para `GetKeyState`/`GetAsyncKeyState`.
///
/// Com `EMU_AUTOENTER`, a tecla ENTER (`VK_RETURN=0x0D`) é reportada como
/// pressionada em pulsos, para avançar telas de "pressione uma tecla" (intro/
/// menu) sem input real. Sem a variável, nenhuma tecla está pressionada.
fn auto_key_state(vk: u32) -> u32 {
    if std::env::var("EMU_AUTOENTER").is_err() || vk != 0x0D {
        return 0;
    }
    use std::sync::atomic::{AtomicU32, Ordering};
    static PULSE: AtomicU32 = AtomicU32::new(0);
    // Pressiona por 8 leituras a cada 256 (~1% do tempo). O bit 0x8000 indica
    // pressionada; o bit 0x1 indica que foi pressionada desde a última leitura.
    let n = PULSE.fetch_add(1, Ordering::Relaxed);
    if n % 256 < 8 {
        0x8000
    } else {
        0
    }
}

fn screen_to_client(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn get_sys_color(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // Cores do sistema (esquema clássico do Windows): COLOR_WINDOW branco,
    // COLOR_WINDOWTEXT preto, COLOR_BTNFACE cinza 0xD4D0C8, etc.
    let index = _ctx.arg32(0)?;
    Ok(match index {
        0 => 0xC8C8C8,  // COLOR_SCROLLBAR
        1 => 0x008080,  // COLOR_BACKGROUND (teal)
        2 => 0x000080,  // COLOR_ACTIVECAPTION
        3 => 0x808080,  // COLOR_INACTIVECAPTION
        4 => 0xFFFFFF,  // COLOR_MENU
        5 => 0xFFFFFF,  // COLOR_WINDOW
        6 => 0x000000,  // COLOR_WINDOWFRAME
        7 => 0x000000,  // COLOR_MENUTEXT
        8 => 0x000000,  // COLOR_WINDOWTEXT
        9 => 0xFFFFFF,  // COLOR_CAPTIONTEXT
        10 => 0xC8C8C8, // COLOR_ACTIVEBORDER
        11 => 0xC8C8C8, // COLOR_INACTIVEBORDER
        12 => 0x808080, // COLOR_APPWORKSPACE
        13 => 0x000080, // COLOR_HIGHLIGHT
        14 => 0xFFFFFF, // COLOR_HIGHLIGHTTEXT
        15 => 0xD4D0C8, // COLOR_BTNFACE
        16 => 0x808080, // COLOR_BTNSHADOW
        17 => 0x808080, // COLOR_GRAYTEXT
        18 => 0x000000, // COLOR_BTNTEXT
        19 => 0xC8C8C8, // COLOR_INACTIVECAPTIONTEXT
        20 => 0xFFFFFF, // COLOR_BTNHIGHLIGHT
        21 => 0x404040, // COLOR_3DDKSHADOW
        22 => 0xD4D0C8, // COLOR_3DLIGHT
        23 => 0x000000, // COLOR_INFOTEXT
        24 => 0xFFFFE1, // COLOR_INFOBK
        26 => 0x000080, // COLOR_HOTLIGHT
        27 => 0x000080, // COLOR_GRADIENTACTIVECAPTION
        28 => 0x808080, // COLOR_GRADIENTINACTIVECAPTION
        29 => 0x000080, // COLOR_MENUHILIGHT
        30 => 0xFFFFFF, // COLOR_MENUBAR
        _ => 0,
    })
}

fn find_window_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // FindWindowA(lpClassName, lpWindowName): devolve o MAIN_HWND quando a
    // classe e/ou o título batem com a janela principal; NULL caso
    // contrário. O nome da classe pode ser string ou atom (0xC001).
    let class_arg = ctx.arg32(0)?;
    let title_arg = ctx.arg32(1)?;
    let main = ctx.main_hwnd();
    if main == 0 {
        return Ok(0);
    }
    let (class_name, class_atom, title) = {
        let map = WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
        match map.get(&main) {
            Some(w) => (w.class_name.clone(), w.class_atom, w.title.clone()),
            None => (String::new(), 0, String::new()),
        }
    };
    let class_ok = if class_arg == 0 {
        true
    } else if class_arg < 0x10000 {
        // Atom.
        class_atom != 0 && class_atom == class_arg
    } else {
        let want = ctx
            .memory_read_cstr(class_arg, 256)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        !want.is_empty() && want == class_name
    };
    let title_ok = if title_arg == 0 {
        true
    } else {
        let want = ctx
            .memory_read_cstr(title_arg, 512)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        !want.is_empty() && want == title
    };
    Ok(if class_ok && title_ok { main } else { 0 })
}

fn set_cursor(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetCursor(hCursor): guarda o cursor e devolve o ANTERIOR.
    use std::sync::atomic::Ordering;
    let cur = ctx.arg32(0)?;
    Ok(CURSOR_HANDLE.swap(cur, Ordering::SeqCst))
}

fn get_desktop_window(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0000_0001)
}

fn register_window_message_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `RegisterWindowMessageA(lpString)`: devolve um id de mensagem
    // único para a string, na faixa `0xC000..=0xFFFF`. O Windows garante
    // que a mesma string devolve o mesmo id na sessão; aqui usamos um
    // hash determinístico (FNV-1a) mapeado para a faixa, sem estado —
    // suficiente para o uso do jogo (registrar uma mensagem privada e
    // compará-la depois). O Batman chama durante o init.
    let ptr = ctx.arg32(0)?;
    if ptr == 0 {
        return Ok(0);
    }
    let s = ctx.memory_read_cstr(ptr, 260)?;
    let mut h: u32 = 0x811c_9dc5;
    for &b in &s {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    Ok(0xC000 + (h % 0x4000))
}

/// `BeginPaint(hwnd, lpPaint)`: preenche o PAINTSTRUCT (64 bytes: hdc,
/// fErase, rcPaint, fRestore, fIncUpdate, rgbReserved[32]) com o HDC
/// sintético (o mesmo do `GetDC`) e a área do cliente inteira, valida a
/// região inválida e devolve o HDC. fErase é 1 quando havia região
/// inválida (o fundo seria apagado).
fn begin_paint(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hwnd = ctx.arg32(0)?;
    let paint = ctx.arg32(1)?;
    if paint != 0 {
        let (w, h) = ctx.display_size();
        let erase = with_window(hwnd, |s| {
            let e = s.invalid;
            s.invalid = false;
            e
        });
        ctx.memory_write_u32(paint, 0x0002_0000)?; // hdc (o mesmo do GetDC)
        ctx.memory_write_u32(paint + 4, if erase { 1 } else { 0 })?;
        ctx.memory_write_u32(paint + 8, 0)?; // rcPaint.left
        ctx.memory_write_u32(paint + 12, 0)?; // rcPaint.top
        ctx.memory_write_u32(paint + 16, w)?; // rcPaint.right
        ctx.memory_write_u32(paint + 20, h)?; // rcPaint.bottom
        ctx.memory_write_u32(paint + 24, 0)?; // fRestore
        ctx.memory_write_u32(paint + 28, 0)?; // fIncUpdate
        for i in 0..8 {
            ctx.memory_write_u32(paint + 32 + i * 4, 0)?; // rgbReserved
        }
    }
    Ok(0x0002_0000)
}

fn end_paint(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // EndPaint(hwnd, lpPaint): encerra o ciclo de pintura (o BeginPaint
    // já validou a região); devolve TRUE.
    Ok(1)
}

fn dispatch_message(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // MSG* é o arg0 de DispatchMessageA.
    let msg = ctx.arg32(0)?;
    if msg == 0 {
        return Ok(0);
    }
    let hwnd = ctx.memory_read_u32(msg)?;
    let message = ctx.memory_read_u32(msg + 4)?;
    let wparam = ctx.memory_read_u32(msg + 8)?;
    let lparam = ctx.memory_read_u32(msg + 12)?;
    let r = ctx.call_wndproc(hwnd, message, wparam, lparam)?;
    Ok(r)
}

fn call_window_proc_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // CallWindowProcA(lpPrevWndFunc, hWnd, Msg, wParam, lParam): chama o
    // WndProc do guest apontado por lpPrevWndFunc (um ponteiro arbitrário,
    // não o WndProc registrado — é o mecanismo de subclassing: o WndProc
    // novo repassa a mensagem ao antigo). Devolve o LRESULT em eax.
    // `call_guest` permite reentrância (até 64) — o caso típico é o
    // WndProc do jogo chamar CallWindowProcA de dentro do próprio
    // DispatchMessage.
    let proc = ctx.arg32(0)?;
    let hwnd = ctx.arg32(1)?;
    let msg = ctx.arg32(2)?;
    let wparam = ctx.arg32(3)?;
    let lparam = ctx.arg32(4)?;
    if proc == 0 {
        return Ok(0);
    }
    ctx.call_guest(proc, &[hwnd, msg, wparam, lparam])
}

fn peek_message_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static AUTOENTER: AtomicU32 = AtomicU32::new(0);
    // PeekMessageA(lpMsg, hWnd, wMsgFilterMin, wMsgFilterMax, wRemoveMsg)
    let msg = ctx.arg32(0)?;
    let remove = ctx.arg32(4)?;
    // Modo de teste: injeta ENTER periodicamente para pular a intro/menu.
    // A injeção POSTA na fila (em vez de escrever direto na struct), para
    // sobreviver ao par Peek+Get do RenderWare: o Peek com PM_NOREMOVE
    // espia sem consumir, e o GetMessage devolve a mensagem real.
    if std::env::var("EMU_AUTOENTER").is_ok() {
        let n = AUTOENTER.fetch_add(1, Ordering::Relaxed);
        if n % 256 == 200 {
            ctx.post_msg(ctx.main_hwnd(), 0x0100, 0x0D, 0); // WM_KEYDOWN VK_RETURN
        }
    }
    // wRemoveMsg: PM_REMOVE (1) tira da fila, PM_NOREMOVE (0) só espia.
    // Antes o handler ignorava o flag e SEMPRE tirava — com PM_NOREMOVE a
    // mensagem era consumida pelo Peek e perdida para o GetMessage, e o
    // DispatchMessage só despachava WM_NULL (o menu do Antz nunca abria).
    // (Os filtros wMsgFilterMin/Max continuam ignorados, como antes: o
    // loop do RenderWare usa 0,0 — todas as mensagens.)
    let next = if remove != 0 { ctx.pop_msg() } else { ctx.peek_msg() };
    let Some((hwnd, message, wparam, lparam)) = next else {
        return Ok(0); // nada na fila
    };
    if msg != 0 {
        ctx.memory_write_u32(msg, hwnd)?;
        ctx.memory_write_u32(msg + 4, message)?;
        ctx.memory_write_u32(msg + 8, wparam)?;
        ctx.memory_write_u32(msg + 12, lparam)?;
        ctx.memory_write_u32(msg + 16, 0)?; // time
        ctx.memory_write_u32(msg + 20, 0)?; // pt.x
        ctx.memory_write_u32(msg + 24, 0)?; // pt.y
    }
    Ok(1)
}

fn get_message_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetMessageA(lpMsg, hWnd, wMsgFilterMin, wMsgFilterMax): devolve a
    // próxima mensagem REAL da fila. Antes sempre devolvia um WM_NULL
    // falso — a mensagem que o PeekMessage tinha consumido era perdida e o
    // DispatchMessage só despachava WM_NULL (o menu do Antz nunca abria).
    // Fila vazia: WM_NULL + yield (o GetMessage real bloquearia até chegar
    // uma mensagem; aqui ceder a vez mantém o loop vivo e as threads do
    // engine rodam). WM_QUIT (0x0012): escreve a struct e devolve 0 — é o
    // sinal de fim do loop no Win32 real.
    let msg = ctx.arg32(0)?;
    let Some((hwnd, message, wparam, lparam)) = ctx.pop_msg() else {
        if msg != 0 {
            let hwnd = ctx.main_hwnd();
            ctx.memory_write_u32(msg, hwnd)?; // hwnd
            ctx.memory_write_u32(msg + 4, 0)?; // message = WM_NULL
            ctx.memory_write_u32(msg + 8, 0)?; // wParam
            ctx.memory_write_u32(msg + 12, 0)?; // lParam
            ctx.memory_write_u32(msg + 16, 0)?; // time
            ctx.memory_write_u32(msg + 20, 0)?; // pt.x
            ctx.memory_write_u32(msg + 24, 0)?; // pt.y
        }
        ctx.request_yield();
        return Ok(1);
    };
    if msg != 0 {
        ctx.memory_write_u32(msg, hwnd)?;
        ctx.memory_write_u32(msg + 4, message)?;
        ctx.memory_write_u32(msg + 8, wparam)?;
        ctx.memory_write_u32(msg + 12, lparam)?;
        ctx.memory_write_u32(msg + 16, 0)?; // time
        ctx.memory_write_u32(msg + 20, 0)?; // pt.x
        ctx.memory_write_u32(msg + 24, 0)?; // pt.y
    }
    if message == 0x0012 {
        // WM_QUIT
        return Ok(0);
    }
    Ok(1)
}

fn translate_message(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // TranslateMessage(lpMsg): WM_KEYDOWN/WM_SYSKEYDOWN viram WM_CHAR/
    // WM_SYSCHAR com o char da tecla (sem Shift), postado na fila; devolve
    // TRUE quando traduziu (o jogo recebe o WM_CHAR no próximo Peek/Get).
    let msg = ctx.arg32(0)?;
    if msg == 0 {
        return Ok(0);
    }
    let hwnd = ctx.memory_read_u32(msg)?;
    let message = ctx.memory_read_u32(msg + 4)?;
    let wparam = ctx.memory_read_u32(msg + 8)?;
    let lparam = ctx.memory_read_u32(msg + 12)?;
    let char_msg = match message {
        0x0100 => 0x0102, // WM_KEYDOWN -> WM_CHAR
        0x0104 => 0x0106, // WM_SYSKEYDOWN -> WM_SYSCHAR
        _ => return Ok(0),
    };
    let c = vk_to_char(wparam);
    if c == 0 {
        return Ok(0);
    }
    ctx.post_msg(hwnd, char_msg, c, lparam);
    Ok(1)
}

fn post_quit_message(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // PostQuitMessage(nExitCode): enfileira WM_QUIT; o GetMessage devolve
    // 0 quando o retira, encerrando o loop. Antes era no-op (nunca postava).
    let code = ctx.arg32(0)?;
    ctx.post_msg(ctx.main_hwnd(), 0x0012, code, 0); // WM_QUIT
    Ok(0)
}

fn post_message_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `PostMessageA(hwnd, msg, wparam, lparam)`: enfileira a mensagem para o
    // loop de mensagens entregar via `PeekMessageA` e `DispatchMessageA`. Antes
    // era no-op, o que engolia notificações que o jogo posta para si mesmo.
    let hwnd = ctx.arg32(0)?;
    let msg = ctx.arg32(1)?;
    let wparam = ctx.arg32(2)?;
    let lparam = ctx.arg32(3)?;
    let hwnd = if hwnd != 0 { hwnd } else { ctx.main_hwnd() };
    ctx.post_msg(hwnd, msg, wparam, lparam);
    Ok(1)
}

fn send_message_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `SendMessageA(hwnd, msg, wparam, lparam)`: entrega imediatamente ao
    // `WndProc` (comportamento síncrono). Também pode ser `HWND_BROADCAST` (0xffff).
    let hwnd = ctx.arg32(0)?;
    let msg = ctx.arg32(1)?;
    let wparam = ctx.arg32(2)?;
    let lparam = ctx.arg32(3)?;
    let hwnd = if hwnd != 0 { hwnd } else { ctx.main_hwnd() };
    ctx.call_wndproc(hwnd, msg, wparam, lparam)
}

fn f(name: &'static str, stack_args: u32, handler: HleHandler) -> HleFunction {
    HleFunction {
        dll: "user32.dll",
        name,
        convention: CallingConvention::Stdcall,
        stack_args,
        handler,
    }
}

/// Módulo HLE de user32.
pub fn module() -> HleModule {
    HleModule {
        dll: "user32.dll",
        functions: vec![
            f("GetActiveWindow", 0, get_active_window),
            f("GetForegroundWindow", 0, get_foreground_window),
            f("RegisterClassA", 1, register_class_a),
            f("RegisterClassExA", 1, register_class_ex_a),
            f("CreateWindowExA", 12, create_window_ex_a),
            f("DestroyWindow", 1, destroy_window),
            f("DefWindowProcA", 4, def_window_proc),
            f("GetClientRect", 2, get_client_rect),
            f("GetWindowRect", 2, get_window_rect),
            f("AdjustWindowRect", 3, adjust_window_rect),
            f("AdjustWindowRectEx", 4, adjust_window_rect_ex),
            f("GetSystemMetrics", 1, get_system_metrics),
            f("EnumDisplaySettingsA", 3, enum_display_settings_a),
            f("ChangeDisplaySettingsA", 2, change_display_settings_a),
            f("ShowWindow", 2, show_window),
            f("UpdateWindow", 1, update_window),
            f("InvalidateRect", 3, invalidate_rect),
            f("ValidateRect", 2, validate_rect),
            f("GetWindowLongA", 2, get_window_long_a),
            f("SetWindowLongA", 3, set_window_long_a),
            f("GetCursorPos", 1, get_cursor_pos),
            f("SetCursorPos", 2, set_cursor_pos),
            f("ClientToScreen", 2, client_to_screen),
            f("MessageBoxA", 4, message_box_a),
            f("ShowCursor", 1, show_cursor),
            f("SetCapture", 1, set_capture),
            f("ReleaseCapture", 0, release_capture),
            f("GetMenu", 1, get_menu),
            f("CharUpperA", 1, char_upper_a),
            f("MapVirtualKeyA", 2, map_virtual_key_a),
            f("SystemParametersInfoA", 4, system_parameters_info_a),
            f("PtInRect", 3, pt_in_rect),
            f("SetWindowPos", 7, set_window_pos),
            f("MoveWindow", 6, move_window),
            f("IsIconic", 1, is_iconic),
            f("LoadIconA", 2, load_icon_a),
            f("LoadCursorA", 2, load_cursor_a),
            f("LoadBitmapA", 2, load_bitmap_a),
            // GDI mínimo
            f("GetDC", 1, get_dc),
            f("ReleaseDC", 2, release_dc),
            f("FillRect", 3, fill_rect),
            f("SetRect", 5, set_rect),
            f("GetStockObject", 1, get_stock_object),
            f("wsprintfW", 0, wsprintf_w),
            f("wsprintfA", 0, wsprintf_a),
            f("GetLastActivePopup", 1, get_last_active_popup),
            f("GetWindowTextA", 3, get_window_text_a),
            f("SetWindowTextA", 2, set_window_text_a),
            f("GetParent", 1, get_parent),
            f("IsWindow", 1, is_window),
            f("GetDlgItem", 2, get_dlg_item),
            f("SetForegroundWindow", 1, set_foreground_window),
            f("BringWindowToTop", 1, bring_window_to_top),
            f("GetKeyState", 1, get_key_state),
            f("GetAsyncKeyState", 1, get_async_key_state),
            f("SetWindowsHookExA", 4, set_windows_hook_ex_a),
            f("UnhookWindowsHookEx", 1, unhook_windows_hook_ex),
            f("CallNextHookEx", 4, call_next_hook_ex),
            f("DialogBoxParamA", 5, dialog_box_param_a),
            f("EndDialog", 2, end_dialog),
            f("SendDlgItemMessageA", 5, send_dlg_item_message_a),
            f("SetFocus", 1, set_focus),
            f("EnableWindow", 2, enable_window),
            f("SetActiveWindow", 1, set_active_window),
            f("GetFocus", 0, get_focus),
            f("ScreenToClient", 2, screen_to_client),
            f("GetSysColor", 1, get_sys_color),
            f("SetCursor", 1, set_cursor),
            f("FindWindowA", 2, find_window_a),
            f("GetDesktopWindow", 0, get_desktop_window),
            f("BeginPaint", 2, begin_paint),
            f("EndPaint", 2, end_paint),
            f("DispatchMessageA", 1, dispatch_message),
            f("CallWindowProcA", 5, call_window_proc_a),
            f("PeekMessageA", 5, peek_message_a),
            f("GetMessageA", 4, get_message_a),
            f("TranslateMessage", 1, translate_message),
            f("PostQuitMessage", 1, post_quit_message),
            f("PostMessageA", 4, post_message_a),
            f("SendMessageA", 4, send_message_a),
            f("GetMessageW", 4, get_message_a),
            f("PeekMessageW", 5, peek_message_a),
            f("RegisterWindowMessageA", 1, register_window_message_a),
        ],
    }
}

/// Módulo HLE de gdi32 (mínimo).
pub fn gdi_module() -> HleModule {
    HleModule {
        dll: "gdi32.dll",
        functions: vec![
            HleFunction {
                dll: "gdi32.dll",
                name: "GetStockObject",
                convention: CallingConvention::Stdcall,
                stack_args: 1,
                handler: get_stock_object,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "GetDeviceCaps",
                convention: CallingConvention::Stdcall,
                stack_args: 2,
                handler: get_device_caps,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "DescribePixelFormat",
                convention: CallingConvention::Stdcall,
                stack_args: 4,
                handler: describe_pixel_format,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "ChoosePixelFormat",
                convention: CallingConvention::Stdcall,
                stack_args: 2,
                handler: choose_pixel_format,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "SetPixelFormat",
                convention: CallingConvention::Stdcall,
                stack_args: 3,
                handler: set_pixel_format,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "SwapBuffers",
                convention: CallingConvention::Stdcall,
                stack_args: 1,
                handler: swap_buffers,
            },
        ],
    }
}

/// `DescribePixelFormat(hdc, ipfd, nbytes, ppfd)`: preenche um
/// PIXELFORMATDESCRIPTOR mínimo (32bpp, double-buffer, OpenGL) e devolve
/// o número de formatos (1). O Batman usa na inicialização OpenGL.
fn describe_pixel_format(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let nbytes = ctx.arg32(2)?;
    let ppfd = ctx.arg32(3)?;
    if ppfd != 0 && nbytes >= 40 {
        let mut pfd = [0u8; 40];
        pfd[0] = 40;
        pfd[1] = 1;
        pfd[4] = 0x25; // DRAW_TO_WINDOW | SUPPORT_OPENGL | DOUBLEBUFFER
        pfd[9] = 32; // cColorBits
        pfd[24] = 24; // cDepthBits
        ctx.memory_write_buf(ppfd, &pfd)?;
    }
    Ok(1)
}

/// `ChoosePixelFormat(hdc, ppfd)`: há um só formato virtual (índice 1,
/// 32bpp double-buffer — o que o `DescribePixelFormat` escreve); qualquer
/// PFD válido casa com ele. 0 com hdc/ppfd NULL.
fn choose_pixel_format(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let ppfd = ctx.arg32(1)?;
    Ok(if hdc != 0 && ppfd != 0 { 1 } else { 0 })
}

/// `SetPixelFormat(hdc, iPixelFormat, ppfd)`: guarda o formato escolhido
/// por DC. Só o índice 1 existe (outro índice é FALSE); trocar o formato
/// de um DC que já tem um é FALSE (regra real do Windows), exceto
/// redefinir o mesmo formato (idempotente).
fn set_pixel_format(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let fmt = ctx.arg32(1)?;
    if hdc == 0 || fmt != 1 {
        return Ok(0);
    }
    let mut map = PIXEL_FORMATS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&old) = map.get(&hdc) {
        return Ok(if old == fmt { 1 } else { 0 });
    }
    map.insert(hdc, fmt);
    Ok(1)
}

/// `SwapBuffers(hdc)`: devolve TRUE — não há contexto GL para trocar (o
/// Present do D3D8 faz a apresentação real); FALSE com hdc NULL.
fn swap_buffers(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    Ok(if hdc != 0 { 1 } else { 0 })
}

/// `GetDeviceCaps(hdc, nIndex)`: devolve a capacidade real do display
/// virtual (`ctx.display_size()`, 1024x768 por omissão, 96 DPI, 32 bpp).
/// Tabela conforme Microsoft Learn (`GetDeviceCaps`): tamanhos em mm via
/// `MulDiv(res, 254, 96*10)` (arredondado); `NUMCOLORS`/`NUMBRUSHES`/
/// `NUMPENS`/`NUMFONTS` = -1 (true color / dependente do dispositivo);
/// caps de curva/linha/polígono/texto/raster = todos os bits do driver de
/// display; `LOGPIXELSX/Y` = 96; `VREFRESH` = 60; índice desconhecido = 0.
fn get_device_caps(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let index = ctx.arg32(1)?;
    let (w, h) = ctx.display_size();
    let mm = |px: u32| (px * 254 + 480) / 960;
    let v: u32 = match index {
        0 => 0x300,            // DRIVERVERSION
        2 => 1,                // TECHNOLOGY: DT_RASDISPLAY
        4 => mm(w),            // HORZSIZE (mm)
        6 => mm(h),            // VERTSIZE (mm)
        8 => w,                // HORZRES (px)
        10 => h,               // VERTRES (px)
        12 => 32,              // BITSPIXEL
        14 => 1,               // PLANES
        16 => 0xffff_ffff,     // NUMBRUSHES (-1)
        18 => 0xffff_ffff,     // NUMPENS (-1)
        20 => 0,               // PDEVICESIZE (0 p/ display)
        22 => 0xffff_ffff,     // NUMFONTS (-1)
        24 => 0xffff_ffff,     // NUMCOLORS (-1: true color)
        28 => 0x1ff,           // CURVECAPS
        30 => 0xfe,            // LINECAPS
        32 => 0x1ff,           // POLYGONALCAPS
        34 => 0x1_ffff,        // TEXTCAPS
        36 => 1,               // CLIPCAPS: CP_RECTANGLE
        38 => 0x3ff,           // RASTERCAPS
        40 => 36,              // ASPECTX
        42 => 36,              // ASPECTY
        44 => 51,              // ASPECTXY
        88 => 96,              // LOGPIXELSX
        90 => 96,              // LOGPIXELSY
        104 => 0,              // SIZEPALETTE (sem paleta)
        106 => 0,              // NUMRESERVED
        108 => 24,             // COLORRES (bits de cor)
        116 => 60,             // VREFRESH (Hz)
        117 => h,              // DESKTOPVERTRES
        118 => w,              // DESKTOPHORZRES
        119 => 4,              // BLTALIGNMENT
        120 => 0x1f,           // SHADEBLENDCAPS (alpha + gradiente)
        121 => 2,              // COLORMGMTCAPS: CM_GAMMA_RAMP
        _ => 0,
    };
    Ok(v)
}

/// Constante pública para o `emu-core` (HINSTANCE sintético).
pub const MAIN_HINSTANCE: u32 = HINSTANCE;
