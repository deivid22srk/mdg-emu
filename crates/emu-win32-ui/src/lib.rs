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

/// Retângulo de clip do cursor (`ClipCursor`); `None` = sem clip
/// (nunca confinado, ou liberado com `ClipCursor(NULL)`). Sem cursor
/// real headless, o retângulo é só estado — um `GetClipCursor` futuro
/// pode lê-lo.
static CLIP_RECT: std::sync::LazyLock<
    std::sync::Mutex<Option<(i32, i32, i32, i32)>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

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

// ---------------------------------------------------------------------------
// Round 8 — registros reais (classes, DCs, recursos, foco/ativo, controles
// de diálogo, modo de display). Antes estes itens devolviam handles fixos
// ou valores enlatados; agora cada um guarda o seu estado de verdade
// (o mesmo padrão dos statics `WINDOWS`/`HOOKS` acima).
// ---------------------------------------------------------------------------

/// Uma classe de janela registrada (`RegisterClassA`/`RegisterClassExA`).
struct WndClass {
    /// `style` da WNDCLASS/WNDCLASSEX.
    style: u32,
    /// `lpfnWndProc` (também instalado via `ctx.set_wndproc`).
    wndproc: u32,
    /// `hInstance` que registrou a classe.
    hinstance: u32,
    /// `hIcon`, `hCursor`, `hbrBackground`.
    hicon: u32,
    hcursor: u32,
    hbr_background: u32,
    /// Nome do menu (`lpszMenuName`, pode ser vazio).
    menu_name: String,
    /// Nome da classe (`lpszClassName`).
    class_name: String,
}

/// Classes registradas: atom -> classe.
static CLASSES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u32, WndClass>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));
/// Nome da classe -> atom (para detectar registro duplicado).
static CLASS_BY_NAME: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, u32>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));
/// Próximo atom de classe (o primeiro é 0xC001, como o atom sintético
/// antigo — `FindWindowA` e `CreateWindowExA` aceitam atom).
static NEXT_ATOM: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0xC001);

/// Lê um nome de classe/recurso (cstr) da memória do guest.
fn read_guest_cstr(ctx: &mut dyn HleContext, ptr: u32, max: usize) -> Option<String> {
    if ptr == 0 {
        return None;
    }
    ctx.memory_read_cstr(ptr, max)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .filter(|s| !s.is_empty())
}

/// Registra uma classe (corpo comum de `RegisterClassA` e
/// `RegisterClassExA`). `wc` aponta para a WNDCLASS/WNDCLASSEX;
/// `wndproc_off`/`class_name_off` são os offsets do `lpfnWndProc` e do
/// `lpszClassName` na struct. Devolve o atom, ou 0 se a classe já
/// existe / o nome é inválido.
#[allow(clippy::too_many_arguments)]
fn register_class_inner(
    ctx: &mut dyn HleContext,
    wc: u32,
    wndproc_off: u32,
    class_name_off: u32,
) -> EmuResult<u32> {
    if wc == 0 {
        return Ok(0);
    }
    // `style` fica 4 bytes antes do `lpfnWndProc` (WNDCLASS: +0,
    // WNDCLASSEX: +4).
    let style = ctx.memory_read_u32(wc + wndproc_off - 4)?;
    let wndproc = ctx.memory_read_u32(wc + wndproc_off).unwrap_or(0);
    // hInstance/hIcon/hCursor/hbrBackground têm offsets diferentes em
    // WNDCLASS (16/20/24/28) e WNDCLASSEX (20/24/28/32); o chamador passa
    // o offset base via `wndproc_off` (4 = WNDCLASS, 8 = WNDCLASSEX).
    let base = wndproc_off + 12;
    let hinstance = ctx.memory_read_u32(wc + base).unwrap_or(0);
    let hicon = ctx.memory_read_u32(wc + base + 4).unwrap_or(0);
    let hcursor = ctx.memory_read_u32(wc + base + 8).unwrap_or(0);
    let hbr_background = ctx.memory_read_u32(wc + base + 12).unwrap_or(0);
    let menu_ptr = ctx.memory_read_u32(wc + base + 16).unwrap_or(0);
    let name_ptr = ctx.memory_read_u32(wc + class_name_off).unwrap_or(0);
    let class_name = match read_guest_cstr(ctx, name_ptr, 256) {
        Some(n) => n,
        None => return Ok(0),
    };
    let menu_name = read_guest_cstr(ctx, menu_ptr, 256).unwrap_or_default();
    // Classe já registrada com este nome: falha (Win32 devolve 0 e
    // ERROR_CLASS_ALREADY_EXISTS).
    {
        let by_name = CLASS_BY_NAME.lock().unwrap_or_else(|e| e.into_inner());
        if by_name.contains_key(&class_name) {
            return Ok(0);
        }
    }
    let atom = NEXT_ATOM.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    {
        let mut by_name = CLASS_BY_NAME.lock().unwrap_or_else(|e| e.into_inner());
        by_name.insert(class_name.clone(), atom);
    }
    {
        let mut classes = CLASSES.lock().unwrap_or_else(|e| e.into_inner());
        classes.insert(
            atom,
            WndClass {
                style,
                wndproc,
                hinstance,
                hicon,
                hcursor,
                hbr_background,
                menu_name,
                class_name,
            },
        );
    }
    if wndproc != 0 {
        ctx.set_wndproc(wndproc);
    }
    Ok(atom)
}

/// Uma operação de preenchimento registrada num DC (`FillRect`).
#[derive(Debug, Clone, Copy)]
struct FillOp {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    /// Handle do brush usado.
    brush: u32,
    /// Cor resolvida do brush (RGB), `None` = brush nulo/desconhecido.
    color: Option<(u8, u8, u8)>,
}

/// Estado de um device context (`GetDC`/`BeginPaint`/`CreateCompatibleDC`).
struct DcState {
    /// HWND dono do DC (0 = DC de tela, `GetDC(NULL)`; também 0 para o
    /// DC de memória do `CreateCompatibleDC`).
    hwnd: u32,
    /// Preenchimentos feitos neste DC (`FillRect`).
    fills: Vec<FillOp>,
    /// Bitmap selecionado (`SelectObject` de um `CreateDIBSection`);
    /// 0 = nenhum. É o destino da rasterização de texto
    /// (`ExtTextOutA`/`TextOutA`): o Bob Esponja constrói o atlas de
    /// fonte desenhando glifos num DIB e copiando os bits para a
    /// textura D3D — sem rasterizar, o atlas nasce vazio e todo o
    /// texto do jogo (legendas, rótulos de hotspot) fica invisível.
    bitmap: u32,
    /// `SetTextColor` (COLORREF 0x00BBGGRR); padrão do Windows = preto.
    text_color: u32,
    /// `SetBkColor` (COLORREF); padrão = branco.
    bk_color: u32,
    /// `SetBkMode`: 1 = TRANSPARENT, 2 = OPAQUE (padrão).
    bk_mode: u32,
}

/// DCs vivos: handle -> estado.
static DCS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u32, DcState>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));
/// Próximo handle de DC (o primeiro é 0x0002_0000, o valor fixo antigo).
static NEXT_DC: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x0002_0000);

/// Aloca um DC para `hwnd` e devolve o handle.
fn alloc_dc(hwnd: u32) -> u32 {
    let hdc = NEXT_DC.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let mut dcs = DCS.lock().unwrap_or_else(|e| e.into_inner());
    dcs.insert(
        hdc,
        DcState {
            hwnd,
            fills: Vec::new(),
            bitmap: 0,
            text_color: 0,
            bk_color: 0x00FF_FFFF,
            bk_mode: 2,
        },
    );
    hdc
}

/// Cor de um brush de estoque (`GetStockObject`, id 0..=19). Só os
/// brushes 0..=6 têm cor; o resto (pens, fontes, paleta) não é brush.
fn stock_brush_color(id: u32) -> Option<(u8, u8, u8)> {
    match id {
        0 => Some((255, 255, 255)), // WHITE_BRUSH
        1 => Some((192, 192, 192)), // LTGRAY_BRUSH
        2 => Some((128, 128, 128)), // GRAY_BRUSH
        3 => Some((64, 64, 64)),    // DKGRAY_BRUSH
        4 => Some((0, 0, 0)),       // BLACK_BRUSH
        _ => None,                  // NULL/HOLLOW_BRUSH (5, 6) e não-brush
    }
}

/// Resolve a cor de um brush: brush de estoque (`0x0003_0000 + id`) ou
/// `None` quando não dá para saber (brush criado por outro meio).
fn brush_color(hbr: u32) -> Option<(u8, u8, u8)> {
    if (0x0003_0000..=0x0003_0013).contains(&hbr) {
        stock_brush_color(hbr - 0x0003_0000)
    } else {
        None
    }
}

/// Nome de um recurso (`LoadIconA`/`LoadCursorA`/`LoadBitmapA`): id
/// (`MAKEINTRESOURCE`, ponteiro < 0x10000) ou nome string.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ResName {
    Id(u32),
    Name(String),
}

/// Recursos carregados: (tipo, hInstance, nome) -> handle. Tipo:
/// 0 = ícone, 1 = cursor, 2 = bitmap.
static RESOURCES: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<(u8, u32, ResName), u32>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));
/// Próximo handle por tipo (faixas distintas, sem colisão entre tipos).
static NEXT_ICON: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x0001_1000);
static NEXT_CURSOR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x0001_2000);
static NEXT_BITMAP: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x0001_3000);

/// Lê o nome de um recurso: id inteiro (`MAKEINTRESOURCE`) ou string.
/// `None` = ponteiro nulo (inválido).
fn read_res_name(ctx: &mut dyn HleContext, ptr: u32) -> Option<ResName> {
    if ptr == 0 {
        return None;
    }
    if ptr < 0x10000 {
        Some(ResName::Id(ptr))
    } else {
        read_guest_cstr(ctx, ptr, 256).map(ResName::Name)
    }
}

/// Carrega (ou devolve do cache) um recurso. `kind` 0/1/2 e `next` são o
/// tipo e o contador de handles daquele tipo. O mesmo recurso devolve
/// sempre o mesmo handle; recursos diferentes, handles diferentes.
fn load_resource(
    ctx: &mut dyn HleContext,
    kind: u8,
    next: &std::sync::atomic::AtomicU32,
) -> EmuResult<u32> {
    let hinstance = ctx.arg32(0)?;
    let name_ptr = ctx.arg32(1)?;
    let name = match read_res_name(ctx, name_ptr) {
        Some(n) => n,
        None => return Ok(0),
    };
    let key = (kind, hinstance, name);
    {
        let cache = RESOURCES.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&h) = cache.get(&key) {
            return Ok(h);
        }
    }
    let h = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let mut cache = RESOURCES.lock().unwrap_or_else(|e| e.into_inner());
    cache.insert(key, h);
    Ok(h)
}

/// HWND com o foco de teclado (`SetFocus`/`GetFocus`); 0 = nenhum.
static FOCUS_HWND: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// HWND ativo (`SetActiveWindow`/`GetActiveWindow`); 0 = nenhum.
static ACTIVE_HWND: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Estado de um controle de diálogo (`SendDlgItemMessageA`).
enum DlgControl {
    /// Combo box: itens, seleção (-1 = nenhuma) e texto do edit.
    Combo {
        items: Vec<String>,
        sel: i32,
        text: String,
    },
    /// Botão/check: estado (BST_UNCHECKED=0, BST_CHECKED=1,
    /// BST_INDETERMINATE=2).
    Check { checked: u32 },
    /// Edit: texto.
    Edit { text: String },
}

/// Controles de diálogo: (hDlg, nIDDlgItem) -> controle.
static DLG_CONTROLS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<(u32, u32), DlgControl>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Modo de display corrente (`ChangeDisplaySettingsA`): (largura, altura,
/// bits por pixel, frequência). `None` = nunca mudado (o padrão é
/// 1280x720x32@60, o índice 3 da lista do `EnumDisplaySettingsA`).
static CURRENT_DISPLAY_MODE: std::sync::LazyLock<std::sync::Mutex<Option<(u32, u32, u32, u32)>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

/// Última MessageBox (`MessageBoxA`): (texto, título, uType, resultado).
static LAST_MSGBOX: std::sync::LazyLock<
    std::sync::Mutex<Option<(String, String, u32, u32)>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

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
    let a = ACTIVE_HWND.load(std::sync::atomic::Ordering::SeqCst);
    Ok(if a != 0 {
        a
    } else if ctx.main_hwnd() != 0 {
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
    // A classe é GUARDADA no registro (`CLASSES`, por atom) e o
    // `lpfnWndProc` é instalado via `set_wndproc` (fix 57 do Batman:
    // antes esta função só devolvia o atom e nunca lia o WndProc, então
    // o `SetWindowLongA(GWL_WNDPROC)` devolvia 0 e o `CallWindowProcA`
    // engolia o WM_KEYDOWN). Registrar o mesmo nome duas vezes falha
    // (devolve 0, como no Win32 real).
    let wc = ctx.arg32(0)?;
    register_class_inner(ctx, wc, 4, 36)
}

fn register_class_ex_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // WNDCLASSEX: cbSize(0), style(4), lpfnWndProc(8), cbClsExtra(12),
    // cbWndExtra(16), hInstance(20), hIcon(24), hCursor(28),
    // hbrBackground(32), lpszMenuName(36), lpszClassName(40),
    // hIconSm(44). Guarda a classe como o `RegisterClassA`.
    let wc = ctx.arg32(0)?;
    if wc != 0 {
        if std::env::var("EMU_TRACE").is_ok() {
            let proc = ctx.memory_read_u32(wc + 8).unwrap_or(0);
            eprintln!("[RegisterClassExA] wc={wc:#x} wndproc={proc:#x}");
        }
    }
    register_class_inner(ctx, wc, 8, 40)
}

fn create_window_ex_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    ctx.set_main_hwnd(MAIN_HWND);
    // A janela principal nasce com o foco e ativa (o `GetFocus` e o
    // `GetActiveWindow` a devolvem até que `SetFocus`/`SetActiveWindow`
    // mudem).
    FOCUS_HWND.store(MAIN_HWND, std::sync::atomic::Ordering::SeqCst);
    ACTIVE_HWND.store(MAIN_HWND, std::sync::atomic::Ordering::SeqCst);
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
    // Sem janela principal, não há foco nem janela ativa.
    FOCUS_HWND.store(0, std::sync::atomic::Ordering::SeqCst);
    ACTIVE_HWND.store(0, std::sync::atomic::Ordering::SeqCst);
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
    // ENUM_CURRENT_SETTINGS (0xFFFFFFFF) devolve o modo corrente
    // (gravado pelo `ChangeDisplaySettingsA`, ou o padrão 1280x720).
    if mode_num == 0xFFFF_FFFF {
        let (w, h, bpp, hz) = {
            let cur = CURRENT_DISPLAY_MODE.lock().unwrap_or_else(|e| e.into_inner());
            cur.unwrap_or((1280, 720, 32, 60))
        };
        ctx.memory_write_u32(mode.wrapping_add(0x68), bpp)?;
        ctx.memory_write_u32(mode.wrapping_add(0x6c), w)?;
        ctx.memory_write_u32(mode.wrapping_add(0x70), h)?;
        ctx.memory_write_u32(mode.wrapping_add(0x78), hz)?;
        return Ok(1);
    }
    let idx = mode_num as usize;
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

fn change_display_settings_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // ChangeDisplaySettingsA(lpDevMode, dwFlags): aplica o modo de
    // display do DEVMODE e devolve DISP_CHANGE_SUCCESSFUL (0).
    // DEVMODEA (mesmos offsets do `EnumDisplaySettingsA`):
    // dmFields=+40, dmBitsPerPel=+0x68, dmPelsWidth=+0x6c,
    // dmPelsHeight=+0x70, dmDisplayFrequency=+0x78.
    // lpDevMode==NULL restaura o modo padrão. CDS_TEST (0x2) só testa
    // (não aplica). O modo corrente fica em `CURRENT_DISPLAY_MODE` e o
    // `EnumDisplaySettingsA(ENUM_CURRENT_SETTINGS)` passa a devolvê-lo.
    const DISP_CHANGE_SUCCESSFUL: u32 = 0;
    const DISP_CHANGE_BADMODE: u32 = 1;
    const CDS_TEST: u32 = 0x2;
    const DM_BITSPERPEL: u32 = 0x0004_0000;
    const DM_PELSWIDTH: u32 = 0x0008_0000;
    const DM_PELSHEIGHT: u32 = 0x0010_0000;
    const DM_DISPLAYFREQUENCY: u32 = 0x0040_0000;
    let mode = ctx.arg32(0)?;
    let flags = ctx.arg32(1)?;
    if mode == 0 {
        // NULL = restaura o padrão.
        *CURRENT_DISPLAY_MODE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        return Ok(DISP_CHANGE_SUCCESSFUL);
    }
    let (mut w, mut h, mut bpp, mut hz) = {
        let cur = CURRENT_DISPLAY_MODE.lock().unwrap_or_else(|e| e.into_inner());
        cur.unwrap_or((1280, 720, 32, 60))
    };
    let fields = ctx.memory_read_u32(mode.wrapping_add(40)).unwrap_or(0);
    if fields & DM_BITSPERPEL != 0 {
        bpp = ctx.memory_read_u32(mode.wrapping_add(0x68)).unwrap_or(32);
    }
    if fields & DM_PELSWIDTH != 0 {
        w = ctx.memory_read_u32(mode.wrapping_add(0x6c)).unwrap_or(0);
    }
    if fields & DM_PELSHEIGHT != 0 {
        h = ctx.memory_read_u32(mode.wrapping_add(0x70)).unwrap_or(0);
    }
    if fields & DM_DISPLAYFREQUENCY != 0 {
        hz = ctx.memory_read_u32(mode.wrapping_add(0x78)).unwrap_or(0);
    }
    // Validação: dimensões sãs, bpp conhecido, frequência sã (0 = "não
    // importa", vira 60). Modo inválido -> DISP_CHANGE_BADMODE.
    let bpp_ok = matches!(bpp, 0 | 8 | 16 | 24 | 32);
    let hz_ok = hz == 0 || (50..=240).contains(&hz);
    if w == 0 || h == 0 || w > 4096 || h > 4096 || !bpp_ok || !hz_ok {
        return Ok(DISP_CHANGE_BADMODE);
    }
    if bpp == 0 {
        bpp = 32;
    }
    if hz == 0 {
        hz = 60;
    }
    if flags & CDS_TEST == 0 {
        *CURRENT_DISPLAY_MODE.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((w, h, bpp, hz));
    }
    Ok(DISP_CHANGE_SUCCESSFUL)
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
    // GetCursorPos(lpPoint): posição do mouse real (host/toque) se houver;
    // senão a guardada pelo SetCursorPos do guest; nunca movida, o centro
    // do display. A preferência pela posição do host é o que faz o menu
    // seguir o dedo no Android (o poll do núcleo posta WM_MOUSEMOVE da
    // MESMA fonte — os dois nunca divergem).
    let pt = ctx.arg32(0)?;
    if pt != 0 {
        let (x, y) = match ctx
            .cursor_pos()
            .or_else(|| *CURSOR_POS.lock().unwrap_or_else(|e| e.into_inner()))
        {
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
    // SetCursorPos(x, y): o guest reposiciona o cursor (ex.: centralizar
    // na câmera FPS). No Windows real a API não gera entrada de mouse —
    // vai para o estado SEM delta relativo (`set_cursor_pos_guest`; o
    // caminho do host, com delta, é `set_mouse_pos`).
    let x = ctx.arg32(0)? as i32;
    let y = ctx.arg32(1)? as i32;
    *CURSOR_POS.lock().unwrap_or_else(|e| e.into_inner()) = Some((x, y));
    emu_input::set_cursor_pos_guest(x, y);
    Ok(1)
}

/// Retângulo de clip corrente (`ClipCursor`), para o poll do núcleo
/// prender o cursor do host ao confinamento que o jogo pediu.
pub fn clip_rect() -> Option<(i32, i32, i32, i32)> {
    *CLIP_RECT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Contador de display do cursor (`ShowCursor`): `true` quando o cursor
/// do sistema está visível (contador >= 0). O app usa isto para desenhar
/// o cursor por software SÓ quando o jogo não escondeu o próprio (e não
/// desenhar por cima do sprite do jogo — não duplicar cursor).
pub fn cursor_visible() -> bool {
    CURSOR_COUNT.load(std::sync::atomic::Ordering::SeqCst) >= 0
}

/// `GetDoubleClickTime()`: intervalo máximo entre duas batidas de um duplo
/// clique, em ms. O poll de mouse do núcleo usa o MESMO valor
/// (`MOUSE_DBLCLICK_TIME_MS` em `emu-core`) para gerar `WM_LBUTTONDBLCLK`.
fn get_double_click_time(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(500)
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
    // MessageBoxA(hwnd, lpText, lpCaption, uType): sem UI real, o
    // diálogo é "respondido" com o botão padrão do conjunto de botões
    // do uType (o primeiro botão, ou o MB_DEFBUTTON2/3). O texto, o
    // título, o tipo e o resultado ficam em `LAST_MSGBOX`.
    // Botões: IDOK=1, IDCANCEL=2, IDABORT=3, IDRETRY=4, IDIGNORE=5,
    // IDYES=6, IDNO=7, IDTRYAGAIN=10, IDCONTINUE=11.
    let text = ctx.arg32(1)?;
    let caption = ctx.arg32(2)?;
    let utype = ctx.arg32(3)?;
    let t = ctx
        .memory_read_cstr(text, 512)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let c = ctx
        .memory_read_cstr(caption, 512)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let buttons: &[u32] = match utype & 0xF {
        0 => &[1],          // MB_OK
        1 => &[1, 2],       // MB_OKCANCEL
        2 => &[3, 4, 5],    // MB_ABORTRETRYIGNORE
        3 => &[6, 7, 2],    // MB_YESNOCANCEL
        4 => &[6, 7],       // MB_YESNO
        5 => &[4, 2],       // MB_RETRYCANCEL
        6 => &[2, 10, 11],  // MB_CANCELTRYCONTINUE
        _ => &[1],
    };
    let def = ((utype >> 8) & 0x3) as usize;
    let result = buttons.get(def).copied().unwrap_or(buttons[0]);
    eprintln!("[MessageBoxA] titulo={c:?} texto={t:?} tipo={utype:#x} resultado={result}");
    *LAST_MSGBOX.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((t, c, utype, result));
    Ok(result)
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

fn clip_cursor(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // ClipCursor(lpRect): confina o cursor ao retângulo dado; lpRect
    // NULL libera o clip. Sem cursor real headless, só guardamos o
    // retângulo em `CLIP_RECT` (um `GetClipCursor` futuro pode lê-lo).
    // Devolve TRUE sempre — o jogo (sb4.exe, helper 0x421590) ignora o
    // retorno: a instrução após o `call` é `add $0x10,%esp; ret`.
    let rect = ctx.arg32(0)?;
    *CLIP_RECT.lock().unwrap_or_else(|e| e.into_inner()) = if rect == 0 {
        None
    } else {
        let left = ctx.memory_read_u32(rect)? as i32;
        let top = ctx.memory_read_u32(rect + 4)? as i32;
        let right = ctx.memory_read_u32(rect + 8)? as i32;
        let bottom = ctx.memory_read_u32(rect + 12)? as i32;
        Some((left, top, right, bottom))
    };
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

/// `LoadIconA(hInstance, lpIconName)`: o mesmo recurso devolve sempre
/// o mesmo handle; recursos diferentes, handles diferentes (cache por
/// (hInstance, nome)). Os bits do ícone não são carregados (headless —
/// não há superfície para desenhá-los); o handle é opaco para o jogo.
fn load_icon_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    load_resource(ctx, 0, &NEXT_ICON)
}

/// `LoadCursorA(hInstance, lpCursorName)`: idem, cache por
/// (hInstance, nome). O cursor devolvido é aceito pelo `SetCursor`.
fn load_cursor_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    load_resource(ctx, 1, &NEXT_CURSOR)
}

/// `LoadBitmapA(hInstance, lpBitmapName)`: devolve um HBITMAP por
/// recurso (cache por (hInstance, nome)). Os bits do bitmap não são
/// carregados (headless); o handle é opaco para o jogo.
fn load_bitmap_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    load_resource(ctx, 2, &NEXT_BITMAP)
}

fn get_dc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetDC(hwnd): aloca um DC real (com estado) e devolve o handle.
    // O primeiro é 0x0002_0000 (o valor fixo antigo). O DC é liberado
    // pelo `ReleaseDC`; `GetDC(NULL)` é o DC da tela (hwnd 0).
    let hwnd = ctx.arg32(0)?;
    Ok(alloc_dc(hwnd))
}

fn release_dc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // ReleaseDC(hwnd, hdc): libera o DC e devolve 1; handle
    // desconhecido (nunca alocado, ou já liberado) devolve 0.
    let hdc = ctx.arg32(1)?;
    let mut dcs = DCS.lock().unwrap_or_else(|e| e.into_inner());
    Ok(if dcs.remove(&hdc).is_some() { 1 } else { 0 })
}

fn fill_rect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // FillRect(hDC, lprcRect, hbr): preenche o retângulo com o brush.
    // Headless, não há framebuffer para desenhar — o preenchimento é
    // registrado no log do DC (retângulo + cor resolvida do brush), e é
    // isso que o teste e o diagnóstico observam. Devolve 1 (sucesso);
    // DC inválido, retângulo nulo ou brush nulo devolvem 0.
    let hdc = ctx.arg32(0)?;
    let rc = ctx.arg32(1)?;
    let hbr = ctx.arg32(2)?;
    if rc == 0 || hbr == 0 {
        return Ok(0);
    }
    let left = ctx.memory_read_u32(rc)? as i32;
    let top = ctx.memory_read_u32(rc + 4)? as i32;
    let right = ctx.memory_read_u32(rc + 8)? as i32;
    let bottom = ctx.memory_read_u32(rc + 12)? as i32;
    let color = brush_color(hbr);
    let mut dcs = DCS.lock().unwrap_or_else(|e| e.into_inner());
    match dcs.get_mut(&hdc) {
        Some(dc) => {
            dc.fills.push(FillOp {
                left,
                top,
                right,
                bottom,
                brush: hbr,
                color,
            });
            Ok(1)
        }
        None => Ok(0),
    }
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

/// `CreateDialogParamA(hInstance, lpTemplateName, hWndParent,
/// lpDialogFunc, dwInitParam)`: diálogo modeless. Sem UI real, isto
/// chama o proc com WM_INITDIALOG na janela principal e devolve o
/// HWND dela (o loop de mensagens do instalador — ex.: o wizard do
/// InstallShield no Shrek 2 — segue o fluxo normal de
/// PeekMessage/DispatchMessage). Diferente do `DialogBoxParamA`, NÃO
/// simula clique: o usuário (ou um harness) dirige os comandos.
fn create_dialog_param_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let proc = ctx.arg32(3)?;
    let init_param = ctx.arg32(4)?;
    const WM_INITDIALOG: u32 = 0x110;
    if proc != 0 {
        ctx.call_guest(proc, &[MAIN_HWND, WM_INITDIALOG, 0, init_param])?;
    }
    Ok(MAIN_HWND)
}

/// `EndDialog(hDlg, nResult)`: encerra o diálogo modal; o resultado fica
/// guardado para `DialogBoxParamA` devolver. Devolve TRUE.
fn end_dialog(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let result = ctx.arg32(1)?;
    ctx.set_dialog_result(result);
    Ok(1)
}

/// `SendDlgItemMessageA(hDlg, nIDDlgItem, Msg, wParam, lParam)`: os
/// controles do diálogo têm estado de verdade, chaveado por
/// (hDlg, nIDDlgItem):
/// - combo: `CB_ADDSTRING` anexa (lê a string do lParam; ponteiro
///   inválido vira string vazia), `CB_GETCOUNT` = nº de itens,
///   `CB_GETCURSEL` = seleção (-1 = nenhuma, `CB_ERR`), `CB_SETCURSEL`
///   troca a seleção (devolve a anterior), `CB_GETLBTEXT`/`CB_GETLBTEXTLEN`
///   leem o item, `CB_RESETCONTENT` limpa;
/// - botão: `BM_GETCHECK`/`BM_SETCHECK` guardam o estado;
/// - edit/combo: `WM_GETTEXT`/`WM_SETTEXT` guardam o texto.
fn send_dlg_item_message_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdlg = ctx.arg32(0)?;
    let id = ctx.arg32(1)?;
    let msg = ctx.arg32(2)?;
    let wparam = ctx.arg32(3)?;
    let lparam = ctx.arg32(4)?;
    const CB_ADDSTRING: u32 = 0x143;
    const CB_GETCOUNT: u32 = 0x146;
    const CB_GETCURSEL: u32 = 0x147;
    const CB_GETLBTEXT: u32 = 0x148;
    const CB_GETLBTEXTLEN: u32 = 0x149;
    const CB_RESETCONTENT: u32 = 0x14B;
    const CB_SETCURSEL: u32 = 0x14E;
    const BM_GETCHECK: u32 = 0xF0;
    const BM_SETCHECK: u32 = 0xF1;
    const WM_GETTEXT: u32 = 0x0D;
    const WM_SETTEXT: u32 = 0x0C;
    const CB_ERR: u32 = 0xFFFF_FFFF;
    let mut ctrls = DLG_CONTROLS.lock().unwrap_or_else(|e| e.into_inner());
    Ok(match msg {
        CB_ADDSTRING => {
            let s = ctx
                .memory_read_cstr(lparam, 512)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            let ctrl = ctrls.entry((hdlg, id)).or_insert(DlgControl::Combo {
                items: Vec::new(),
                sel: -1,
                text: String::new(),
            });
            match ctrl {
                DlgControl::Combo { items, .. } => {
                    items.push(s);
                    (items.len() - 1) as u32
                }
                _ => CB_ERR,
            }
        }
        CB_GETCOUNT => match ctrls.get(&(hdlg, id)) {
            Some(DlgControl::Combo { items, .. }) => items.len() as u32,
            _ => 0,
        },
        CB_GETCURSEL => match ctrls.get(&(hdlg, id)) {
            Some(DlgControl::Combo { sel, .. }) => *sel as u32,
            _ => CB_ERR,
        },
        CB_SETCURSEL => {
            let ctrl = ctrls.entry((hdlg, id)).or_insert(DlgControl::Combo {
                items: Vec::new(),
                sel: -1,
                text: String::new(),
            });
            match ctrl {
                DlgControl::Combo { items, sel, .. } => {
                    let w = wparam as i32;
                    if w == -1 || (w >= 0 && (w as usize) < items.len()) {
                        let prev = *sel;
                        *sel = w;
                        prev as u32
                    } else {
                        CB_ERR
                    }
                }
                _ => CB_ERR,
            }
        }
        CB_GETLBTEXT => match ctrls.get(&(hdlg, id)) {
            Some(DlgControl::Combo { items, .. }) => {
                let idx = wparam as usize;
                match items.get(idx) {
                    Some(s) => {
                        if lparam != 0 {
                            let bytes = s.as_bytes();
                            ctx.memory_write_buf(lparam, bytes)?;
                            ctx.memory_write_buf(lparam + bytes.len() as u32, &[0])?;
                        }
                        s.len() as u32
                    }
                    None => CB_ERR,
                }
            }
            _ => CB_ERR,
        },
        CB_GETLBTEXTLEN => match ctrls.get(&(hdlg, id)) {
            Some(DlgControl::Combo { items, .. }) => match items.get(wparam as usize) {
                Some(s) => s.len() as u32,
                None => CB_ERR,
            },
            _ => CB_ERR,
        },
        CB_RESETCONTENT => {
            let ctrl = ctrls.entry((hdlg, id)).or_insert(DlgControl::Combo {
                items: Vec::new(),
                sel: -1,
                text: String::new(),
            });
            match ctrl {
                DlgControl::Combo { items, sel, text } => {
                    items.clear();
                    *sel = -1;
                    text.clear();
                    0
                }
                _ => CB_ERR,
            }
        }
        BM_GETCHECK => match ctrls.get(&(hdlg, id)) {
            Some(DlgControl::Check { checked }) => *checked,
            _ => 0,
        },
        BM_SETCHECK => {
            let ctrl = ctrls
                .entry((hdlg, id))
                .or_insert(DlgControl::Check { checked: 0 });
            match ctrl {
                DlgControl::Check { checked } => {
                    *checked = wparam;
                    0
                }
                _ => 0,
            }
        }
        WM_GETTEXT => {
            // Edit: o texto guardado. Combo: o item selecionado, ou o
            // texto do edit quando não há seleção.
            let text = match ctrls.get(&(hdlg, id)) {
                Some(DlgControl::Edit { text }) => text.clone(),
                Some(DlgControl::Combo { items, sel, text }) => {
                    if *sel >= 0 {
                        items.get(*sel as usize).cloned().unwrap_or_default()
                    } else {
                        text.clone()
                    }
                }
                _ => String::new(),
            };
            if lparam != 0 && wparam > 0 {
                let bytes = text.as_bytes();
                let n = bytes.len().min(wparam as usize - 1);
                ctx.memory_write_buf(lparam, &bytes[..n])?;
                ctx.memory_write_buf(lparam + n as u32, &[0])?;
                n as u32
            } else {
                0
            }
        }
        WM_SETTEXT => {
            let s = ctx
                .memory_read_cstr(lparam, 4096)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            let ctrl = ctrls.entry((hdlg, id)).or_insert(DlgControl::Edit {
                text: String::new(),
            });
            match ctrl {
                DlgControl::Edit { text } => *text = s,
                DlgControl::Combo { text, .. } => *text = s,
                _ => {}
            }
            1
        }
        _ => 0,
    })
}

/// `SetFocus(hWnd)`: guarda o foco e devolve o HWND que tinha o foco
/// antes (0 = nenhum). Posta `WM_KILLFOCUS` na janela anterior e
/// `WM_SETFOCUS` na nova. HWND inválido (não é janela conhecida nem a
/// principal) devolve 0 sem mudar nada.
fn set_focus(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hwnd = ctx.arg32(0)?;
    if hwnd != 0 && hwnd != MAIN_HWND && hwnd != ctx.main_hwnd() {
        let known = WINDOWS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(&hwnd);
        if !known {
            return Ok(0);
        }
    }
    let prev = FOCUS_HWND.swap(hwnd, std::sync::atomic::Ordering::SeqCst);
    if prev != 0 && prev != hwnd {
        ctx.post_msg(prev, 0x0008, 0, 0); // WM_KILLFOCUS
    }
    if hwnd != 0 {
        ctx.post_msg(hwnd, 0x0007, 0, 0); // WM_SETFOCUS
    }
    Ok(prev)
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

/// `SetActiveWindow(hWnd)`: guarda a janela ativa e devolve a ativa
/// anterior (0 = nenhuma). Posta `WM_ACTIVATE` (WA_INACTIVE) na anterior
/// e `WM_ACTIVATE` (WA_ACTIVE) na nova. HWND inválido devolve 0 sem
/// mudar nada.
fn set_active_window(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hwnd = ctx.arg32(0)?;
    if hwnd == 0 {
        return Ok(0);
    }
    if hwnd != MAIN_HWND && hwnd != ctx.main_hwnd() {
        let known = WINDOWS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(&hwnd);
        if !known {
            return Ok(0);
        }
    }
    let prev = ACTIVE_HWND.swap(hwnd, std::sync::atomic::Ordering::SeqCst);
    if prev != 0 && prev != hwnd {
        ctx.post_msg(prev, 0x0006, 0, 0); // WM_ACTIVATE, WA_INACTIVE
    }
    ctx.post_msg(hwnd, 0x0006, 1, 0); // WM_ACTIVATE, WA_ACTIVE
    Ok(prev)
}

/// `GetFocus()`: devolve o HWND com foco (o guardado pelo `SetFocus`;
/// sem foco explícito, a janela principal).
fn get_focus(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let f = FOCUS_HWND.load(std::sync::atomic::Ordering::SeqCst);
    Ok(if f != 0 { f } else { ctx.main_hwnd() })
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
    let vk = ctx.arg32(0)?;
    // Botões do mouse real (host/toque): VK_LBUTTON=0x01, VK_RBUTTON=0x02,
    // VK_MBUTTON=0x04 — bit 0x8000 = pressionado agora. O OR com
    // `MOUSE_LBUTTON_DOWN` mantém a injeção de teste `EMU_MOUSE_CLICK`
    // funcionando (o clique tardio do Bob Esponja depende dela).
    let btn = match vk {
        0x01 => Some(0),
        0x02 => Some(1),
        0x04 => Some(2),
        _ => None,
    };
    if let Some(i) = btn {
        if ctx.mouse_button(i)
            || (i == 0 && MOUSE_LBUTTON_DOWN.load(std::sync::atomic::Ordering::Relaxed))
            || (i == 1 && MOUSE_RBUTTON_DOWN.load(std::sync::atomic::Ordering::Relaxed))
        {
            return Ok(0x8000);
        }
        return Ok(0);
    }
    Ok(auto_key_state(vk))
}

fn get_async_key_state(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // Mesmo tratamento do GetKeyState: botões do mouse real por cima do
    // pulso de diagnóstico (o bit 0x1 de "pressionada desde a última
    // leitura" não é rastreado aqui; o 0x8000 de "pressionada agora" é o
    // que os jogos consultam para o mouse).
    get_key_state(ctx)
}

// ---- Teclado/clipboard/menu/janela: stubs para a UI do instalador ----
// (init do VCL do Inno Setup no ATV chama vários destes; sem janela e
// sem teclado reais, as respostas plausíveis bastam para fluir.)

fn ret_zero(_ctx: &mut dyn HleContext) -> EmuResult<u32> { Ok(0) }
fn ret_one(_ctx: &mut dyn HleContext) -> EmuResult<u32> { Ok(1) }
fn ret_neg_one(_ctx: &mut dyn HleContext) -> EmuResult<u32> { Ok(u32::MAX) }
fn ret_clipboard_handle(_ctx: &mut dyn HleContext) -> EmuResult<u32> { Ok(0x3000_0010) }
fn ret_submenu_handle(_ctx: &mut dyn HleContext) -> EmuResult<u32> { Ok(0x4000_0004) }
fn ret_sysmenu_handle(_ctx: &mut dyn HleContext) -> EmuResult<u32> { Ok(0x4000_0008) }
fn ret_atom(_ctx: &mut dyn HleContext) -> EmuResult<u32> { Ok(0xC000) }
fn ret_keyboard_layout(_ctx: &mut dyn HleContext) -> EmuResult<u32> { Ok(0x0409_0409) }
fn char_lower_a(ctx: &mut dyn HleContext) -> EmuResult<u32> { char_case_buff(ctx, false) }
fn char_lower_buff_a(ctx: &mut dyn HleContext) -> EmuResult<u32> { char_case_buff(ctx, false) }
fn char_upper_buff_a(ctx: &mut dyn HleContext) -> EmuResult<u32> { char_case_buff(ctx, true) }
fn copy_icon(ctx: &mut dyn HleContext) -> EmuResult<u32> { ctx.arg32(0) }

fn lookup_class(ctx: &mut dyn HleContext, name_arg: u32) -> Option<WndClass> {
    let name_ptr = ctx.arg32(name_arg).ok()?;
    let atom = if name_ptr <= 0xFFFF {
        name_ptr
    } else {
        let name = read_guest_cstr(ctx, name_ptr, 256)?;
        let by_name = CLASS_BY_NAME.lock().unwrap_or_else(|e| e.into_inner());
        *by_name.get(&name)?
    };
    let classes = CLASSES.lock().unwrap_or_else(|e| e.into_inner());
    let c = classes.get(&atom)?;
    Some(WndClass {
        style: c.style,
        wndproc: c.wndproc,
        hinstance: c.hinstance,
        hicon: c.hicon,
        hcursor: c.hcursor,
        hbr_background: c.hbr_background,
        menu_name: c.menu_name.clone(),
        class_name: c.class_name.clone(),
    })
}

fn get_class_info_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetClassInfoA(hInstance, lpClassName, lpWndClass): WNDCLASSA
    // (32 bytes) da classe registrada; 0 se não existe.
    let out = ctx.arg32(2)?;
    let Some(c) = lookup_class(ctx, 1) else { return Ok(0) };
    if out == 0 {
        return Ok(0);
    }
    let fields = [
        c.style, c.wndproc, 0, 0, c.hinstance, c.hicon, c.hcursor, c.hbr_background, 0, 0,
    ];
    for (i, v) in fields.iter().enumerate() {
        ctx.memory_write_u32(out + (i as u32) * 4, *v)?;
    }
    Ok(1)
}

fn get_class_info_ex_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetClassInfoExA: WNDCLASSEX (48 bytes, cbSize incluído).
    let out = ctx.arg32(2)?;
    let Some(c) = lookup_class(ctx, 1) else { return Ok(0) };
    if out == 0 {
        return Ok(0);
    }
    let fields = [
        48u32, c.style, c.wndproc, 0, 0, c.hinstance, c.hicon, c.hcursor,
        c.hbr_background, 0, 0, c.hicon,
    ];
    for (i, v) in fields.iter().enumerate() {
        ctx.memory_write_u32(out + (i as u32) * 4, *v)?;
    }
    Ok(1)
}

fn unregister_class_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // UnregisterClassA(lpClassName, hInstance)
    let name_ptr = ctx.arg32(0)?;
    let atom = if name_ptr <= 0xFFFF {
        name_ptr
    } else {
        match read_guest_cstr(ctx, name_ptr, 256) {
            Some(name) => {
                let by = CLASS_BY_NAME.lock().unwrap_or_else(|e| e.into_inner());
                match by.get(&name).copied() {
                    Some(a) => a,
                    None => return Ok(0),
                }
            }
            None => return Ok(0),
        }
    };
    let mut classes = CLASSES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = classes.remove(&atom) {
        let mut by = CLASS_BY_NAME.lock().unwrap_or_else(|e| e.into_inner());
        by.remove(&c.class_name);
        return Ok(1);
    }
    Ok(0)
}

fn read_rect(ctx: &mut dyn HleContext, ptr: u32) -> (i32, i32, i32, i32) {
    let mut b = [0u8; 16];
    let _ = ctx.memory_read_buf(ptr, &mut b);
    (
        i32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        i32::from_le_bytes([b[4], b[5], b[6], b[7]]),
        i32::from_le_bytes([b[8], b[9], b[10], b[11]]),
        i32::from_le_bytes([b[12], b[13], b[14], b[15]]),
    )
}
fn write_rect(ctx: &mut dyn HleContext, ptr: u32, r: (i32, i32, i32, i32)) {
    let _ = ctx.memory_write_u32(ptr, r.0 as u32);
    let _ = ctx.memory_write_u32(ptr + 4, r.1 as u32);
    let _ = ctx.memory_write_u32(ptr + 8, r.2 as u32);
    let _ = ctx.memory_write_u32(ptr + 12, r.3 as u32);
}

fn offset_rect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    let dx = ctx.arg32(1)? as i32;
    let dy = ctx.arg32(2)? as i32;
    let (l, t, r, b) = read_rect(ctx, ptr);
    write_rect(ctx, ptr, (l + dx, t + dy, r + dx, b + dy));
    Ok(1)
}
fn inflate_rect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    let dx = ctx.arg32(1)? as i32;
    let dy = ctx.arg32(2)? as i32;
    let (l, t, r, b) = read_rect(ctx, ptr);
    write_rect(ctx, ptr, (l - dx, t - dy, r + dx, b + dy));
    Ok(1)
}
fn is_rect_empty(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    let (l, t, r, b) = read_rect(ctx, ptr);
    Ok(if r <= l || b <= t { 1 } else { 0 })
}
fn intersect_rect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // IntersectRect(lprcDst, lpcSrc1, lpcSrc2) -> TRUE se não-vazio
    let dst = ctx.arg32(0)?;
    let s1 = ctx.arg32(1)?;
    let (l1, t1, r1, b1) = read_rect(ctx, s1);
    let s2 = ctx.arg32(2)?;
    let (l2, t2, r2, b2) = read_rect(ctx, s2);
    let r = (l1.max(l2), t1.max(t2), r1.min(r2), b1.min(b2));
    write_rect(ctx, dst, r);
    Ok(if r.2 <= r.0 || r.3 <= r.1 { 0 } else { 1 })
}
fn equal_rect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let pa = ctx.arg32(0)?;
    let a = read_rect(ctx, pa);
    let pb = ctx.arg32(1)?;
    let b = read_rect(ctx, pb);
    Ok(if a == b { 1 } else { 0 })
}
fn union_rect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let dst = ctx.arg32(0)?;
    let s1 = ctx.arg32(1)?;
    let (l1, t1, r1, b1) = read_rect(ctx, s1);
    let s2 = ctx.arg32(2)?;
    let (l2, t2, r2, b2) = read_rect(ctx, s2);
    write_rect(ctx, dst, (l1.min(l2), t1.min(t2), r1.max(r2), b1.max(b2)));
    Ok(1)
}
fn subtract_rect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SubtractRect: sem regiões reais, dst = src1 (aproximação).
    let dst = ctx.arg32(0)?;
    let s = ctx.arg32(1)?;
    let r = read_rect(ctx, s);
    write_rect(ctx, dst, r);
    Ok(1)
}
fn draw_text_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // DrawTextA(hdc, lpString, nCount, lpRect, uFormat): com
    // DT_CALCRECT (0x400) mede; as métricas são as do texto virtual
    // (8px/char, 16px de altura). Sem CALCRECT desenhar é no-op e
    // devolve a altura. O VCL usa CALCRECT para layout de botões.
    let str_ptr = ctx.arg32(1)?;
    let count = ctx.arg32(2)? as i32;
    let rect_ptr = ctx.arg32(3)?;
    let flags = ctx.arg32(4)?;
    let len = if count < 0 {
        if str_ptr == 0 {
            0
        } else {
            ctx.memory_read_cstr(str_ptr, 4096).map(|v| v.len()).unwrap_or(0)
        }
    } else {
        count as usize
    };
    let width = (len * 8) as i32;
    let height = 16i32;
    if flags & 0x400 != 0 && rect_ptr != 0 {
        write_rect(ctx, rect_ptr, (0, 0, width, height));
    }
    Ok(height as u32)
}

fn get_window_thread_process_id(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetWindowThreadProcessId(hwnd, lpdwProcessId): um processo só.
    let out = ctx.arg32(1)?;
    if out != 0 {
        let _ = ctx.memory_write_u32(out, 1);
    }
    Ok(1)
}
fn get_window_rgn(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetWindowRgn(hwnd, hRgn): sem região real, NULLREGION (1).
    let _ = ctx.arg32(0)?;
    Ok(1)
}

fn get_keyboard_layout(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0409_0409) // en-US
}
fn get_keyboard_layout_list(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetKeyboardLayoutList(nKLID, lpkl): 1 layout (en-US).
    let out = ctx.arg32(1)?;
    if out != 0 {
        let _ = ctx.memory_write_u32(out, 0x0409_0409);
    }
    Ok(1)
}
fn get_key_name_text_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetKeyNameTextA(lParam, lpString, nSize): nome vazio.
    let out = ctx.arg32(1)?;
    let max = ctx.arg32(2)?;
    if out != 0 && max > 0 {
        let _ = ctx.memory_write_buf(out, &[0]);
    }
    Ok(0)
}
fn char_case_buff(ctx: &mut dyn HleContext, upper: bool) -> EmuResult<u32> {
    // CharLowerBuffA/CharUpperBuffA(lpStr, cch): converte no lugar;
    // LPSTR > 0xFFFF é ponteiro, senão é o próprio char (como o
    // CharUpperA existente trata).
    let ptr = ctx.arg32(0)?;
    let len = ctx.arg32(1)?;
    if ptr > 0xFFFF {
        let mut buf = vec![0u8; len as usize];
        if ctx.memory_read_buf(ptr, &mut buf).is_ok() {
            for b in &mut buf {
                if upper { b.make_ascii_uppercase() } else { b.make_ascii_lowercase() }
            }
            let _ = ctx.memory_write_buf(ptr, &buf);
        }
        return Ok(ptr);
    }
    let c = ptr as u8 as char;
    Ok(if upper { c.to_ascii_uppercase() as u32 } else { c.to_ascii_lowercase() as u32 })
}

/// Propriedades de janela (`SetPropA`/`GetPropA`/`RemovePropA`):
/// mapa global `(hwnd, nome minúsculo) -> valor`.
static WINDOW_PROPS: std::sync::Mutex<
    Option<std::collections::HashMap<(u32, String), u32>>,
> = std::sync::Mutex::new(None);

fn prop_name(ctx: &mut dyn HleContext, arg: u32) -> String {
    match ctx.arg32(arg) {
        Ok(ptr) if ptr > 0xFFFF => ctx
            .memory_read_cstr(ptr, 256)
            .map(|b| String::from_utf8_lossy(&b).to_ascii_lowercase())
            .unwrap_or_default(),
        Ok(atom) => format!("atom:{atom:#x}"),
        Err(_) => String::new(),
    }
}
fn set_prop_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hwnd = ctx.arg32(0)?;
    let name = prop_name(ctx, 1);
    let val = ctx.arg32(2)?;
    let mut map = WINDOW_PROPS.lock().unwrap_or_else(|e| e.into_inner());
    map.get_or_insert_with(Default::default).insert((hwnd, name), val);
    Ok(1)
}
fn get_prop_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hwnd = ctx.arg32(0)?;
    let name = prop_name(ctx, 1);
    let map = WINDOW_PROPS.lock().unwrap_or_else(|e| e.into_inner());
    Ok(map.as_ref().and_then(|m| m.get(&(hwnd, name)).copied()).unwrap_or(0))
}
fn remove_prop_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hwnd = ctx.arg32(0)?;
    let name = prop_name(ctx, 1);
    let mut map = WINDOW_PROPS.lock().unwrap_or_else(|e| e.into_inner());
    let prev = map
        .get_or_insert_with(Default::default)
        .insert((hwnd, name), 0)
        .unwrap_or(0);
    Ok(prev)
}

fn get_window_placement(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetWindowPlacement(hwnd, lpwndpl): WINDOWPLACEMENT de 44 bytes,
    // janela normal (showCmd=1) 1024x768 em (0,0).
    let out = ctx.arg32(1)?;
    if out == 0 {
        return Ok(0);
    }
    let mut buf = [0u8; 44];
    buf[0..4].copy_from_slice(&44u32.to_le_bytes());
    buf[8..12].copy_from_slice(&1u32.to_le_bytes()); // flags
    buf[12..16].copy_from_slice(&1u32.to_le_bytes()); // showCmd = SW_SHOWNORMAL
    buf[16..20].copy_from_slice(&(-1i32).to_le_bytes()); // ptMin [-1,-1]
    buf[20..24].copy_from_slice(&(-1i32).to_le_bytes());
    buf[24..28].copy_from_slice(&(-4i32).to_le_bytes()); // ptMax
    buf[28..32].copy_from_slice(&(-4i32).to_le_bytes());
    buf[36..40].copy_from_slice(&1024u32.to_le_bytes()); // rcNormal right
    buf[40..44].copy_from_slice(&768u32.to_le_bytes()); // bottom
    ctx.memory_write_buf(out, &buf)?;
    Ok(1)
}

fn is_window_visible(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(if ctx.arg32(0)? != 0 { 1 } else { 0 })
}
fn is_window_enabled(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(if ctx.arg32(0)? != 0 { 1 } else { 0 })
}
fn get_ancestor(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(ctx.arg32(0)?)
}
fn get_window_text_length_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hwnd = ctx.arg32(0)?;
    Ok(window_title(hwnd).len() as u32)
}
fn get_dlg_item_text_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // Sem controles de diálogo reais: texto vazio.
    let out = ctx.arg32(2)?;
    let max = ctx.arg32(3)?;
    if out != 0 && max > 0 {
        let _ = ctx.memory_write_buf(out, &[0]);
    }
    Ok(0)
}
static NEXT_TIMER_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
fn set_timer(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetTimer(hwnd, nIDEvent, uElapse, lpTimerFunc): id sintético.
    let id = ctx.arg32(1)?;
    if std::env::var("EMU_EV_TRACE").is_ok() {
        eprintln!("[ev] SetTimer hwnd={:#x} id={id} elapse={} func={:#x}", ctx.arg32(0).unwrap_or(0), ctx.arg32(2).unwrap_or(0), ctx.arg32(3).unwrap_or(0));
    }
    if id != 0 {
        return Ok(id);
    }
    Ok(NEXT_TIMER_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}
fn get_dc_any(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetWindowDC/GetDCEx: DC sintético (os desenhos são no-op).
    Ok(0x3000_0000)
}
fn get_cursor(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x3000_0004)
}
static NEXT_MENU_HANDLE: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0x4000_0000);
fn create_menu(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(NEXT_MENU_HANDLE.fetch_add(4, std::sync::atomic::Ordering::Relaxed))
}
fn menu_count_zero(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetMenuItemCount: menu vazio sintético tem 0 itens.
    Ok(0)
}
fn get_menu_string_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let out = ctx.arg32(2)?;
    let max = ctx.arg32(3)?;
    if out != 0 && max > 0 {
        let _ = ctx.memory_write_buf(out, &[0]);
    }
    Ok(0)
}
fn get_icon_info(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetIconInfo(hIcon, piconinfo): ICONINFO zerado com handles
    // sintéticos nos campos de bitmap. 16 bytes.
    let out = ctx.arg32(1)?;
    if out == 0 {
        return Ok(0);
    }
    let mut buf = [0u8; 16];
    buf[4..8].copy_from_slice(&0x3000_0008u32.to_le_bytes());
    buf[8..12].copy_from_slice(&0x3000_000Cu32.to_le_bytes());
    let _ = ctx.memory_write_buf(out, &buf);
    Ok(1)
}
fn oem_to_char_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // OemToCharA(src, dst): ANSI == OEM aqui; copia a string.
    let src = ctx.arg32(0)?;
    let dst = ctx.arg32(1)?;
    if src != 0 || dst != 0 {
        let data = ctx.memory_read_cstr(src, 4096)?;
        let mut v = data;
        v.push(0);
        ctx.memory_write_buf(dst, &v)?;
    }
    Ok(1)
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
    // VK_LBUTTON (0x01): estado real do botão, da injeção de clique
    // (`EMU_MOUSE_CLICK` marca `MOUSE_LBUTTON_DOWN` no DOWN e solta no
    // UP). Antes devolvia sempre 0 — o jogo (função 0x42c9b0, gameplay)
    // nunca via o botão pressionado. Bit 0x8000 = pressionado agora.
    if vk == 0x01 {
        use std::sync::atomic::Ordering;
        return if MOUSE_LBUTTON_DOWN.load(Ordering::Relaxed) {
            0x8000
        } else {
            0
        };
    }
    if vk == 0x02 {
        use std::sync::atomic::Ordering;
        return if MOUSE_RBUTTON_DOWN.load(Ordering::Relaxed) {
            0x8000
        } else {
            0
        };
    }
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

/// `GetKeyboardType(nTypeParam)`: tipo de teclado do PC (o setup do
/// ATV/Inno chama no init do Delphi RTL). 0=tipo (1=IBM PC),
/// 1=subtipo (0), 2=nº de teclas de função (12).
fn get_keyboard_type(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let param = ctx.arg32(0)?;
    Ok(match param {
        0 => 1,
        1 => 0,
        2 => 12,
        _ => 1,
    })
}

/// `LoadStringA(hInstance, uID, lpBuffer, nBufferMax)`: sem recursos
/// de string do guest no HLE, devolve buffer vazio e 0 (o chamador
/// cai no texto alternativo dele). O setup do ATV chama no init.
fn load_string_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let buf = ctx.arg32(2)?;
    let max = ctx.arg32(3)?;
    if buf != 0 && max > 0 {
        ctx.memory_write_buf(buf, &[0])?;
    }
    Ok(0)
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
    // O DC do paint vem do registro (o primeiro é 0x0002_0000, o valor
    // fixo antigo); o `EndPaint` o libera.
    let hdc = alloc_dc(hwnd);
    if paint != 0 {
        let (w, h) = ctx.display_size();
        let erase = with_window(hwnd, |s| {
            let e = s.invalid;
            s.invalid = false;
            e
        });
        ctx.memory_write_u32(paint, hdc)?; // hdc (o mesmo do GetDC)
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
    Ok(hdc)
}

fn end_paint(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // EndPaint(hwnd, lpPaint): encerra o ciclo de pintura (o BeginPaint
    // já validou a região) e libera o DC do paint; devolve TRUE.
    let paint = ctx.arg32(1)?;
    if paint != 0 {
        if let Ok(hdc) = ctx.memory_read_u32(paint) {
            let mut dcs = DCS.lock().unwrap_or_else(|e| e.into_inner());
            dcs.remove(&hdc);
        }
    }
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

/// Alvos do clique de mouse de teste (`EMU_MOUSE_CLICK`).
///
/// Formato: `x,y[,n[,after[,button[,destx,desty]]]]` com vários alvos separados por `;`, ex.:
/// `600,310,25;661,382,1,11600000000`. Cada alvo é uma tupla
/// `(x, y, limite, after)`:
/// - `x, y`: coordenadas do clique (lParam = `(y<<16)|x`, saturadas em
///   0..=65535);
/// - `n` (opcional): nº máximo de sequências MOVE→DOWN→UP (0 ou ausente
///   = sem limite);
/// - `after` (opcional): nº de instruções guest a partir do qual o alvo
///   passa a disparar (0 ou ausente = desde o início). É o que permite
///   clicar DENTRO do gameplay: o clique do menu (`600,310,25`) se
///   esgota na fase do título, e um alvo tardio (`after` ≈ 11,6B)
///   dispara só quando o jogo já está no quarto.
///
/// - `button` (opcional): botão do mouse — 0 = esquerdo (padrão),
///   1 = direito, 2 = meio. O inventário do Bob Esponja abre com o
///   botão DIREITO (readme do jogo: "Right Button: Inventory"); sem
///   isto a cadeia até Conch Street não seleciona item nenhum.
/// - `destx, desty` (opcional): destino de ARRASTO. Com destino, a
///   sequência vira MOVE origem → DOWN origem → MOVE destino (com o
///   MK_* do botão no wParam) → UP destino. Usar item no Bob Esponja
///   é arrasto, não clique: o DOWN no slot marca o item como segurado
///   (tipo 4 em 0x4101d0) e o UP fora do inventário dispara o `use`
///   (0x40fef0/0x40e2a0); soltar no próprio slot cancela (tipo 3) e o
///   hover fora do slot limpa a seleção (0x410360) — clique simples
///   no slot + clique no baú nunca usa a espátula.
///
/// Cada alvo tem seu próprio ciclo de 32 Peeks, contado a partir do
/// primeiro Peek em que o portão `after` já abriu (`BASES`, um por
/// alvo, no máximo 32 alvos — o roteiro do capítulo 1 do Bob Esponja
/// até Conch Street precisa de ~20 cliques encadeados): MOVE no
/// resto 16, DOWN no 17, UP no 18 —
/// três Peeks consecutivos, como um clique real. O DOWN também marca
/// o botão esquerdo como pressionado (`MOUSE_LBUTTON_DOWN`), e o UP
/// o solta — é o que `GetKeyState(VK_LBUTTON)` lê.
fn mouse_click_targets() -> Option<&'static [(u32, u32, u32, u64, u32, u32, u32)]> {
    use std::sync::OnceLock;
    static TARGETS: OnceLock<Option<Vec<(u32, u32, u32, u64, u32, u32, u32)>>> = OnceLock::new();
    TARGETS.get_or_init(|| {
        let v = std::env::var("EMU_MOUSE_CLICK").ok()?;
        let mut out = Vec::new();
        for spec in v.split(';') {
            let spec = spec.trim();
            if spec.is_empty() {
                continue;
            }
            let mut it = spec.split(',');
            let x: i32 = it.next()?.trim().parse().ok()?;
            let y: i32 = it.next()?.trim().parse().ok()?;
            // Terceiro componente opcional: nº máximo de sequências de
            // clique (0 ou ausente = sem limite).
            let limit: u32 = it.next().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
            // Quarto componente opcional: insn a partir do qual dispara.
            let after: u64 = it.next().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
            // Quinto componente opcional: botão (0=esquerdo, 1=direito,
            // 2=meio; qualquer outro valor cai para o esquerdo).
            let button: u32 = it.next().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
            // Sexto/sétimo componentes opcionais: destino do arrasto
            // (u32::MAX = sem arrasto, clique simples).
            let destx: u32 = it
                .next()
                .and_then(|s| s.trim().parse::<i32>().ok())
                .map(|v| v.clamp(0, 0xFFFF) as u32)
                .unwrap_or(u32::MAX);
            let desty: u32 = it
                .next()
                .and_then(|s| s.trim().parse::<i32>().ok())
                .map(|v| v.clamp(0, 0xFFFF) as u32)
                .unwrap_or(u32::MAX);
            out.push((
                x.clamp(0, 0xFFFF) as u32,
                y.clamp(0, 0xFFFF) as u32,
                limit,
                after,
                if button <= 2 { button } else { 0 },
                destx,
                desty,
            ));
        }
        if out.is_empty() { None } else { Some(out) }
    })
    .as_deref()
}

/// Estado do botão esquerdo do mouse, da injeção de clique
/// (`EMU_MOUSE_CLICK`): `true` entre o DOWN e o UP postados.
/// `GetKeyState(VK_LBUTTON)` / `GetAsyncKeyState(VK_LBUTTON)` leem
/// daqui (o handler existe desde sempre — só faltava o estado).
static MOUSE_LBUTTON_DOWN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Idem para o botão direito (`button=1` no `EMU_MOUSE_CLICK`):
/// `GetKeyState(VK_RBUTTON)` lê daqui entre o DOWN e o UP postados.
static MOUSE_RBUTTON_DOWN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn peek_message_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static PEEK_COUNT: AtomicU32 = AtomicU32::new(0);
    // PeekMessageA(lpMsg, hWnd, wMsgFilterMin, wMsgFilterMax, wRemoveMsg)
    let msg = ctx.arg32(0)?;
    let remove = ctx.arg32(4)?;
    // Contador de Peeks do processo: serve ao AUTOENTER e ao clique de
    // mouse (ambos postam na fila; a contagem é por chamada, não por
    // mensagem entregue — o jogo espia com PM_NOREMOVE e consome com
    // PM_REMOVE no mesmo loop).
    let n = PEEK_COUNT.fetch_add(1, Ordering::Relaxed);
    // Modo de teste: injeta ENTER periodicamente para pular a intro/menu.
    // A injeção POSTA na fila (em vez de escrever direto na struct), para
    // sobreviver ao par Peek+Get do RenderWare: o Peek com PM_NOREMOVE
    // espia sem consumir, e o GetMessage devolve a mensagem real.
    if std::env::var("EMU_AUTOENTER").is_ok() && n % 256 == 200 {
        ctx.post_msg(ctx.main_hwnd(), 0x0100, 0x0D, 0); // WM_KEYDOWN VK_RETURN
    }
    // Modo de teste: injeta um clique de mouse periódico em (x, y) —
    // ver `mouse_click_targets`. A postagem precede o `pop_msg` abaixo,
    // então a mensagem postada é a devolvida por este mesmo Peek quando
    // a fila estava vazia; se havia outra mensagem na frente (ex.: o
    // ENTER do AUTOENTER), a sequência só desloca um Peek — a ordem
    // MOVE → DOWN → UP é preservada.
    if let Some(targets) = mouse_click_targets() {
        use std::sync::atomic::{AtomicU32, Ordering};
        // Base do ciclo de cada alvo (o `n` do primeiro Peek em que o
        // portão `after` já abriu); u32::MAX = portão ainda fechado.
        // No máximo 32 alvos — o 33º em diante é ignorado.
        static BASES: [AtomicU32; 32] = [const { AtomicU32::new(u32::MAX) }; 32];
        let executed = ctx.executed();
        for (i, &(x, y, limit, after, button, destx, desty)) in targets.iter().enumerate() {
            if i >= BASES.len() {
                break;
            }
            if executed < after {
                continue;
            }
            let base = match BASES[i].compare_exchange(
                u32::MAX,
                n,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => n,
                Err(b) => b,
            };
            // O ciclo é `rel / 32` (ciclo 0: rel=16/17/18; ciclo 1:
            // rel=48/49/50; ...); com limite, só os primeiros `limit`
            // ciclos disparam. Sem portão (`after` = 0) a base é o
            // primeiro Peek do run — comportamento idêntico ao antigo.
            let rel = n.wrapping_sub(base);
            if limit == 0 || rel / 32 < limit {
                let lp = ((y & 0xFFFF) << 16) | (x & 0xFFFF);
                match rel % 32 {
                    16 => {
                        // Um movimento real do mouse também move a
                        // posição do sistema: sem isto, um jogo que
                        // faz polling de `GetCursorPos` para o hover
                        // (sb4.exe) via o cursor preso no centro do
                        // display — o clique acertava o Gary pelo
                        // lParam, mas o rótulo de hover dizia
                        // "Look at Bed" (o centro da tela).
                        *CURSOR_POS.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some((x as i32, y as i32));
                        ctx.post_msg(ctx.main_hwnd(), 0x0200, 0, lp); // WM_MOUSEMOVE
                    }
                    17 => {
                        // DOWN do botão do alvo: esquerdo/direito/meio
                        // com o MK_* correspondente no wParam, como um
                        // clique real (o inventário do sb4 abre no
                        // WM_RBUTTONDOWN).
                        let (msg, mk) = match button {
                            1 => (0x0204, 0x0002), // WM_RBUTTONDOWN, MK_RBUTTON
                            2 => (0x0207, 0x0010), // WM_MBUTTONDOWN, MK_MBUTTON
                            _ => (0x0201, 0x0001), // WM_LBUTTONDOWN, MK_LBUTTON
                        };
                        match button {
                            1 => MOUSE_RBUTTON_DOWN.store(true, Ordering::Relaxed),
                            2 => {}
                            _ => MOUSE_LBUTTON_DOWN.store(true, Ordering::Relaxed),
                        }
                        ctx.post_msg(ctx.main_hwnd(), msg, mk, lp);
                    }
                    18 if destx != u32::MAX && desty != u32::MAX => {
                        // Arrastou: MOVE no destino com o MK_* do
                        // botão (botão segue pressionado), cursor do
                        // sistema acompanha; o UP sai no resto 19.
                        let mk = match button {
                            1 => 0x0002,
                            2 => 0x0010,
                            _ => 0x0001,
                        };
                        *CURSOR_POS.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some((destx as i32, desty as i32));
                        let dlp = ((desty & 0xFFFF) << 16) | (destx & 0xFFFF);
                        ctx.post_msg(ctx.main_hwnd(), 0x0200, mk, dlp); // WM_MOUSEMOVE
                    }
                    18 | 19 => {
                        // Clique simples solta no 18 na origem;
                        // arrasto solta no 19 no destino.
                        let lp = if rel % 32 == 19 {
                            if destx == u32::MAX || desty == u32::MAX {
                                continue;
                            }
                            ((desty & 0xFFFF) << 16) | (destx & 0xFFFF)
                        } else {
                            lp
                        };
                        let msg = match button {
                            1 => 0x0205, // WM_RBUTTONUP
                            2 => 0x0208, // WM_MBUTTONUP
                            _ => 0x0202, // WM_LBUTTONUP
                        };
                        match button {
                            1 => MOUSE_RBUTTON_DOWN.store(false, Ordering::Relaxed),
                            2 => {}
                            _ => MOUSE_LBUTTON_DOWN.store(false, Ordering::Relaxed),
                        }
                        ctx.post_msg(ctx.main_hwnd(), msg, 0, lp);
                    }
                    _ => {}
                }
            }
        }
    }
    // wRemoveMsg: PM_REMOVE (1) tira da fila, PM_NOREMOVE (0) só espia.
    // Antes o handler ignorava o flag e SEMPRE tirava — com PM_NOREMOVE a
    // mensagem era consumida pelo Peek e perdida para o GetMessage, e o
    // DispatchMessage só despachava WM_NULL (o menu do Antz nunca abria).
    // (Os filtros wMsgFilterMin/Max continuam ignorados, como antes: o
    // loop do RenderWare usa 0,0 — todas as mensagens.)
    // Filtro por janela (arg1): com hWnd != 0 o Win32 só entrega mensagens
    // daquela janela — sem isto a thread principal consumia mensagens de
    // thread (hwnd=0) destinadas a outras threads (ex.: WM_QUIT da thread
    // de áudio do Nightfire, cujo join então nunca terminava).
    let hwnd_filter = ctx.arg32(1)?;
    let next = if remove != 0 {
        ctx.pop_msg_hwnd(hwnd_filter)
    } else {
        ctx.peek_msg_hwnd(hwnd_filter)
    };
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
    let hwnd_filter = ctx.arg32(1)?;
    let Some((hwnd, message, wparam, lparam)) = ctx.pop_msg_hwnd(hwnd_filter) else {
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

/// `GetQueueStatus(flags)`: devolve os tipos de mensagem na fila.
///
/// A fila do emulador é entregue por `PeekMessageA`; aqui basta dizer que
/// NÃO há nada pendente quando a fila está vazia, para o loop de frame do
/// engine não pular o render. Se houver mensagens, reporta `QS_ALLINPUT`.
fn get_queue_status(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let _flags = ctx.arg32(0)?;
    Ok(if ctx.peek_msg().is_some() { 0x04FF } else { 0 })
}

/// `wvsprintfA(lpOut, lpFmt, lpArglist)`: como `wsprintfA`, mas os
/// argumentos vêm de um vetor de DWORDs apontado por `lpArglist`.
fn wvsprintf_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let out = ctx.arg32(0)?;
    let fmt_ptr = ctx.arg32(1)?;
    let args_ptr = ctx.arg32(2)?;
    let fmt = ctx.memory_read_cstr(fmt_ptr, 4096)?;
    let mut result: Vec<u8> = Vec::new();
    let mut arg_idx = 0u32;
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
        let mut spec = String::from("%");
        while let Some(&n) = it.peek() {
            if n.is_ascii_digit() || matches!(n, b'-' | b'+' | b' ' | b'#' | b'.') {
                spec.push(n as char);
                it.next();
            } else {
                break;
            }
        }
        let Some(conv) = it.next() else { break };
        let arg = if args_ptr != 0 {
            ctx.memory_read_u32(args_ptr + arg_idx * 4)?
        } else {
            0
        };
        arg_idx += 1;
        let piece = match conv {
            b'c' => (arg as u8 as char).to_string(),
            b'd' | b'i' => {
                spec.push('d');
                format!("{arg}")
            }
            b'u' => format!("{}", arg as u32),
            b'x' => format!("{arg:x}"),
            b'X' => format!("{arg:X}"),
            b's' => {
                if arg == 0 {
                    String::new()
                } else {
                    String::from_utf8_lossy(&ctx.memory_read_cstr(arg, 4096)?).into_owned()
                }
            }
            other => format!("%{}", other as char),
        };
        result.extend_from_slice(piece.as_bytes());
    }
    if out != 0 {
        ctx.memory_write_buf(out, &result)?;
        ctx.memory_write_buf(out + result.len() as u32, &[0])?;
    }
    Ok(result.len() as u32)
}

fn post_thread_message_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `PostThreadMessageA(idThread, msg, wparam, lparam)`: mensagem de
    // thread (hwnd=0) para a fila **daquela** thread. Tid desconhecido
    // devolve FALSE (o chamador faz retry com Sleep, como no Windows).
    let tid = ctx.arg32(0)?;
    let msg = ctx.arg32(1)?;
    let wparam = ctx.arg32(2)?;
    let lparam = ctx.arg32(3)?;
    Ok(u32::from(ctx.post_thread_msg(tid, msg, wparam, lparam)))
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
            f("ClipCursor", 1, clip_cursor),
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
            f("GetDoubleClickTime", 0, get_double_click_time),
            f("GetKeyboardType", 1, get_keyboard_type),
            f("LoadStringA", 4, load_string_a),
            f("GetAsyncKeyState", 1, get_async_key_state),
            // teclado/clipboard/menu/janela (UI de instalador)
            f("GetClassInfoA", 3, get_class_info_a),
            f("GetClassInfoExA", 3, get_class_info_ex_a),
            f("UnregisterClassA", 2, unregister_class_a),
            f("GetKeyboardLayout", 1, get_keyboard_layout),
            f("GetKeyboardLayoutList", 2, get_keyboard_layout_list),
            f("ActivateKeyboardLayout", 2, ret_keyboard_layout),
            f("GetKeyNameTextA", 3, get_key_name_text_a),
            f("ToAscii", 6, ret_zero),
            f("CharLowerA", 1, char_lower_a),
            f("CharLowerBuffA", 2, char_lower_a),
            f("CharUpperBuffA", 2, char_upper_buff_a),
            f("OemToCharA", 2, oem_to_char_a),
            f("OpenClipboard", 1, ret_one),
            f("CloseClipboard", 0, ret_one),
            f("EmptyClipboard", 0, ret_one),
            f("GetClipboardData", 1, ret_zero),
            f("SetClipboardData", 2, ret_clipboard_handle),
            f("CountClipboardFormats", 0, ret_zero),
            f("GetClipboardFormatNameA", 3, ret_zero),
            f("IsClipboardFormatAvailable", 1, ret_zero),
            f("RegisterClipboardFormatA", 1, ret_atom),
            f("CreateMenu", 0, create_menu),
            f("CreatePopupMenu", 0, create_menu),
            f("DestroyMenu", 1, ret_one),
            f("GetSubMenu", 2, ret_submenu_handle),
            f("GetMenuItemCount", 1, menu_count_zero),
            f("GetMenuState", 3, ret_neg_one),
            f("GetMenuStringA", 5, get_menu_string_a),
            f("InsertMenuA", 6, ret_one),
            f("InsertMenuItemA", 3, ret_one),
            f("AppendMenuA", 3, ret_one),
            f("RemoveMenu", 3, ret_one),
            f("DeleteMenu", 3, ret_one),
            f("EnableMenuItem", 3, ret_zero),
            f("CheckMenuItem", 3, ret_zero),
            f("DrawMenuBar", 1, ret_one),
            f("TrackPopupMenu", 7, ret_one),
            f("GetSystemMenu", 2, ret_sysmenu_handle),
            f("SetMenu", 2, ret_one),
            f("GetWindowDC", 1, get_dc_any),
            f("GetDCEx", 3, get_dc_any),
            f("WindowFromPoint", 2, ret_zero), // POINT por valor = 2 slots
            f("GetCursor", 0, get_cursor),
            f("GetCapture", 0, ret_zero),
            f("SetTimer", 4, set_timer),
            f("KillTimer", 2, ret_one),
            f("GetWindowPlacement", 2, get_window_placement),
            f("SetWindowPlacement", 2, ret_one),
            f("IsWindowVisible", 1, is_window_visible),
            f("IsWindowEnabled", 1, is_window_enabled),
            f("IsZoomed", 1, ret_zero),
            f("GetAncestor", 2, get_ancestor),
            f("GetWindowTextLengthA", 1, get_window_text_length_a),
            f("GetDlgItemTextA", 4, get_dlg_item_text_a),
            f("GetDlgCtrlID", 1, ret_zero),
            f("SetPropA", 3, set_prop_a),
            f("GetPropA", 2, get_prop_a),
            f("RemovePropA", 2, remove_prop_a),
            f("GetIconInfo", 2, get_icon_info),
            f("DrawIcon", 3, ret_one),
            f("DrawIconEx", 8, ret_one),
            f("DestroyIcon", 1, ret_one),
            f("CopyIcon", 1, copy_icon),
            f("GetScrollPos", 2, ret_zero),
            f("SetScrollPos", 4, ret_zero),
            f("GetScrollInfo", 3, ret_zero),
            f("SetScrollInfo", 4, ret_one),
            f("EnumWindows", 2, ret_one),
            f("GetClassNameA", 3, ret_zero),
            f("LoadStringW", 4, load_string_a),
            f("IsDialogMessageA", 2, ret_zero),
            f("DefMDIChildProcA", 4, def_window_proc),
            f("DefFrameProcA", 5, def_window_proc),
            f("TranslateMDISysAccel", 2, ret_zero),
            f("ShowOwnedPopups", 2, ret_one),
            f("WinHelpA", 4, ret_zero),
            f("WaitMessage", 0, ret_one),
            f("SetWindowRgn", 4, ret_one),
            f("OffsetRect", 3, offset_rect),
            f("InflateRect", 3, inflate_rect),
            f("IsRectEmpty", 1, is_rect_empty),
            f("IntersectRect", 3, intersect_rect),
            f("UnionRect", 3, union_rect),
            f("SubtractRect", 3, subtract_rect),
            f("EqualRect", 2, equal_rect),
            f("DrawTextA", 5, draw_text_a),
            f("ScrollWindow", 6, ret_one),
            f("FrameRect", 3, ret_one),
            f("DrawEdge", 4, ret_one),
            f("DestroyCursor", 1, ret_one),
            f("CreateIcon", 7, ret_clipboard_handle),
            f("EnumThreadWindows", 3, ret_one),
            f("GetSysColorBrush", 1, get_sys_color_brush),
            f("WaitForInputIdle", 2, wait_for_input_idle),
            f("MsgWaitForMultipleObjects", 5, msg_wait_for_multiple_objects),
            f("ExitWindowsEx", 2, exit_windows_ex),
            f("CharNextA", 1, char_next_a),
            f("CharPrevA", 2, char_prev_a),
            f("AnsiNextA", 1, char_next_a),
            f("AnsiPrevA", 2, char_prev_a),
            f("GetWindowThreadProcessId", 2, get_window_thread_process_id),
            f("GetWindowRgn", 2, get_window_rgn),
            f("SetWindowsHookExA", 4, set_windows_hook_ex_a),
            f("UnhookWindowsHookEx", 1, unhook_windows_hook_ex),
            f("CallNextHookEx", 4, call_next_hook_ex),
            f("DialogBoxParamA", 5, dialog_box_param_a),
            f("CreateDialogParamA", 5, create_dialog_param_a),
            f("CreateDialogIndirectParamA", 5, create_dialog_param_a),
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
            f("PostThreadMessageA", 4, post_thread_message_a),
            f("GetQueueStatus", 1, get_queue_status),
            f("wvsprintfA", 3, wvsprintf_a),
            f("SendMessageA", 4, send_message_a),
            f("GetMessageW", 4, get_message_a),
            f("PeekMessageW", 5, peek_message_a),
            f("RegisterWindowMessageA", 1, register_window_message_a),
        ],
    }
}

fn gf(name: &'static str, stack_args: u32, handler: HleHandler) -> HleFunction {
    HleFunction {
        dll: "gdi32.dll",
        name,
        convention: CallingConvention::Stdcall,
        stack_args,
        handler,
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
            HleFunction {
                dll: "gdi32.dll",
                name: "GetTextExtentPointA",
                convention: CallingConvention::Stdcall,
                stack_args: 4,
                handler: get_text_extent_point_a,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "GetTextExtentPoint32A",
                convention: CallingConvention::Stdcall,
                stack_args: 4,
                handler: get_text_extent_point_a,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "GetTextExtentPointW",
                convention: CallingConvention::Stdcall,
                stack_args: 4,
                handler: get_text_extent_point_w,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "GetTextExtentPoint32W",
                convention: CallingConvention::Stdcall,
                stack_args: 4,
                handler: get_text_extent_point_w,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "GetTextMetricsA",
                convention: CallingConvention::Stdcall,
                stack_args: 2,
                handler: get_text_metrics_a,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "GetTextMetricsW",
                convention: CallingConvention::Stdcall,
                stack_args: 2,
                handler: get_text_metrics_a,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "TextOutA",
                convention: CallingConvention::Stdcall,
                stack_args: 5,
                handler: text_out_a,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "TextOutW",
                convention: CallingConvention::Stdcall,
                stack_args: 5,
                handler: text_out_w,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "ExtTextOutA",
                convention: CallingConvention::Stdcall,
                stack_args: 8,
                handler: ext_text_out_a,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "ExtTextOutW",
                convention: CallingConvention::Stdcall,
                stack_args: 8,
                handler: ext_text_out_w,
            },
            gf("AddFontResourceA", 1, add_font_resource_a),
            gf("RemoveFontResourceA", 1, remove_font_resource_a),
            // Objetos/desenho no-op para a UI do instalador (VCL/Inno)
            gf("CreatePalette", 1, create_palette),
            gf("CreateHalftonePalette", 1, create_gdi_object),
            gf("SelectPalette", 3, select_palette),
            gf("RealizePalette", 1, realize_palette),
            gf("UnrealizeObject", 1, unrealize_palette),
            gf("GetPaletteEntries", 4, get_palette_entries),
            gf("GetSystemPaletteEntries", 4, get_system_palette_entries),
            gf("CreatePenIndirect", 1, create_gdi_object),
            gf("CreateBrushIndirect", 1, create_gdi_object),
            gf("CreateSolidBrush", 1, create_gdi_object),
            gf("CreateFontIndirectA", 1, create_gdi_object),
            gf("CreateFontA", 14, create_gdi_object),
            gf("CreateCompatibleDC", 1, create_compatible_dc),
            gf("CreateCompatibleBitmap", 3, create_gdi_object),
            gf("CreateBitmap", 5, create_gdi_object),
            gf("CreateDIBitmap", 6, create_gdi_object),
            gf("CreateDIBSection", 6, create_dib_section),
            gf("CreateRectRgn", 4, create_gdi_object),
            gf("CreateRectRgnIndirect", 1, create_gdi_object),
            gf("SelectObject", 2, select_object),
            gf("DeleteObject", 1, delete_gdi_object),
            gf("DeleteDC", 1, delete_gdi_object),
            gf("GetObjectA", 3, get_object_a),
            gf("BitBlt", 9, draw_noop),
            gf("PatBlt", 6, draw_noop),
            gf("StretchBlt", 11, draw_noop),
            gf("MaskBlt", 12, draw_noop),
            gf("Rectangle", 5, draw_noop),
            gf("SetBkColor", 2, set_bk_color),
            gf("SetTextColor", 2, set_text_color),
            gf("SetBkMode", 2, set_bk_mode),
            gf("SetTextAlign", 2, set_text_align),
            gf("SetStretchBltMode", 2, set_stretch_blt_mode),
            gf("SetROP2", 2, set_rop2),
            gf("MoveToEx", 4, move_to_ex),
            gf("LineTo", 3, draw_noop),
            gf("GetCurrentPositionEx", 2, get_current_position_ex),
            gf("SaveDC", 1, save_dc),
            gf("RestoreDC", 2, restore_dc),
            gf("IntersectClipRect", 5, clip_rect_noop),
            gf("ExcludeClipRect", 5, clip_rect_noop),
            gf("GetPixel", 3, get_pixel),
            gf("SetPixel", 4, set_pixel_gdi),
            gf("EnumFontsA", 4, enum_fonts_noop),
            gf("EnumFontFamiliesExA", 5, enum_fonts_noop),
            gf("GetDIBColorTable", 4, dib_color_table),
            gf("SetDIBColorTable", 4, dib_color_table),
            gf("GetTextExtentI", 4, draw_noop),
            gf("RectVisible", 2, ret_one_gdi),
            gf("PtVisible", 3, ret_one_gdi),
            gf("GetClipBox", 2, get_clip_box),
            gf("TranslateCharsetInfo", 3, translate_charset_info),
            gf("Ellipse", 5, draw_noop),
            gf("RoundRect", 7, draw_noop),
            gf("Polygon", 3, draw_noop),
            gf("Polyline", 3, draw_noop),
            gf("PolyPolygon", 4, draw_noop),
            gf("PolyPolyline", 4, draw_noop),
            gf("Arc", 9, draw_noop),
            gf("Chord", 9, draw_noop),
            gf("Pie", 9, draw_noop),
            gf("FloodFill", 4, draw_noop),
            gf("GetRegionData", 3, ret_zero_gdi),
            gf("CombineRgn", 4, ret_region_gdi),
            gf("ExtCreateRegion", 3, create_gdi_object),
            gf("OffsetRgn", 3, ret_region_gdi),
            gf("StartDocA", 2, ret_one_gdi),
            gf("StartPage", 1, ret_positive_gdi),
            gf("EndPage", 1, ret_positive_gdi),
            gf("EndDoc", 1, ret_positive_gdi),
            gf("AbortDoc", 1, ret_one_gdi),
            gf("GetObjectW", 3, get_object_a),
            gf("GetBitmapBits", 3, ret_zero_gdi),
            gf("SetBitmapBits", 3, ret_zero_gdi),
            gf("GetDIBits", 7, ret_zero_gdi),
            gf("SetDIBits", 7, ret_positive_gdi),
            gf("SetDIBitsToDevice", 12, ret_positive_gdi),
            gf("GetWindowOrgEx", 2, get_window_org_ex),
            gf("GetViewportOrgEx", 2, get_viewport_org_ex),
            gf("GetWindowExtEx", 2, get_window_ext_ex),
            gf("GetViewportExtEx", 2, get_viewport_ext_ex),
            gf("SetWindowOrgEx", 4, set_window_org_ex),
            gf("SetViewportOrgEx", 4, set_viewport_org_ex),
            gf("SetWindowExtEx", 4, set_window_ext_ex),
            gf("SetViewportExtEx", 4, set_viewport_ext_ex),
            gf("ScaleWindowExtEx", 6, scale_window_ext_ex),
            gf("ScaleViewportExtEx", 6, scale_viewport_ext_ex),
            gf("SetMapMode", 2, ret_positive_gdi),
            gf("GetMapMode", 1, ret_one_gdi),
        ],
    }
}

// ---- Stubs de GDI para UI de instalador (VCL/Inno, InstallShield) ----
//
// O instalador do ATV (Delphi/VCL) cria paletas, pincéis, fontes e
// bitmaps no init da UI. Sem estes imports o boot morria no primeiro
// `CreatePalette`. Não há DC real headless: todo handle de objeto GDI
// é sintético (contador), as operações de desenho são no-op TRUE e
// paletas guardam as entradas do LOGPALETTE para `GetPaletteEntries`.
// Nada disto é apresentado — é só para a lógica do instalador fluir.

static NEXT_GDI_HANDLE: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0x2000_0000);
static GDI_PALETTES: std::sync::Mutex<Option<std::collections::HashMap<u32, Vec<[u8; 4]>>>> =
    std::sync::Mutex::new(None);
static GDI_POINTS: std::sync::Mutex<Option<std::collections::HashMap<u32, (i32, i32)>>> =
    std::sync::Mutex::new(None);

/// Um DIB section (`CreateDIBSection`): onde os bits vivem na memória
/// do guest e a geometria — o destino da rasterização de texto quando
/// selecionado num DC (`SelectObject`). `h` negativo = top-down (a
/// linha 0 é a de cima, nos bits); positivo = bottom-up (a linha 0
/// fica no fim do buffer). É o formato que o Bob Esponja usa para o
/// atlas de fonte (256×256/512×512, 32bpp, top-down).
#[derive(Clone, Copy)]
struct DibSection {
    bits: u32,
    w: i32,
    h: i32,
    bpp: u32,
}
static GDI_DIBS: std::sync::Mutex<Option<std::collections::HashMap<u32, DibSection>>> =
    std::sync::Mutex::new(None);

fn gdi_handle() -> u32 {
    NEXT_GDI_HANDLE.fetch_add(4, std::sync::atomic::Ordering::Relaxed)
}

fn create_gdi_object(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(gdi_handle())
}

fn create_dib_section(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // CreateDIBSection(hdc, pbmi, iUsage, ppvBits, hSection, dwOffset):
    // aloca os bits (tamanho do BITMAPINFOHEADER em pbmi) e grava o
    // ponteiro em *ppvBits. Sem isso o chamador (o VCL carregando o
    // bitmap do formulário do setup) copiava os dados do bitmap para
    // um ponteiro de pilha não inicializado. A geometria fica guardada
    // em `GDI_DIBS`: é o destino da rasterização de texto quando o
    // DIB é selecionado num DC (atlas de fonte do Bob Esponja).
    let pbmi = ctx.arg32(1)?;
    let ppv_bits = ctx.arg32(3)?;
    let mut size_image: u32 = 0;
    let (mut w, mut h, mut bpp) = (0i32, 0i32, 32u32);
    if pbmi != 0 {
        let rd = |ctx: &mut dyn HleContext, off: u32| ctx.memory_read_u32(pbmi + off).unwrap_or(0);
        w = rd(ctx, 4) as i32;
        h = rd(ctx, 8) as i32;
        let bpp_v = (rd(ctx, 12) >> 16) & 0xFFFF;
        if bpp_v != 0 {
            bpp = bpp_v;
        }
        size_image = rd(ctx, 20);
        if size_image == 0 && w > 0 && h != 0 {
            let row = (((w as u32) * bpp + 31) / 32) * 4;
            // Altura negativa = DIB top-down: o tamanho usa |h|.
            // `(h as u32)` estourava (ex.: h=-256 → 0xffffff00) e o
            // `guest_alloc` devolvia um buffer de poucas páginas — o
            // Bob Esponja lia bits+3056 além dele e falhava em
            // 0x20027000 (Run 4). `saturating_mul` nunca embrulha.
            size_image = row.saturating_mul(h.unsigned_abs());
        }
    }
    let bits = if size_image > 0 {
        ctx.guest_alloc(size_image, 8)
    } else {
        ctx.guest_alloc(4, 8)
    };
    if ppv_bits != 0 && bits != 0 {
        let _ = ctx.memory_write_u32(ppv_bits, bits);
    }
    let handle = gdi_handle();
    if bits != 0 && w > 0 && h != 0 {
        let mut map = GDI_DIBS.lock().unwrap_or_else(|e| e.into_inner());
        map.get_or_insert_with(Default::default).insert(
            handle,
            DibSection {
                bits,
                w,
                h,
                bpp,
            },
        );
    }
    Ok(handle)
}

/// `CreateCompatibleDC(hdc)`: DC de memória com estado (`DcState`),
/// para o `SelectObject` do DIB + `ExtTextOutA` do atlas de fonte
/// terem onde rasterizar. O handle vem do mesmo espaço dos DCs de
/// janela (`alloc_dc`); o `DeleteDC` o remove do registro.
fn create_compatible_dc(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(alloc_dc(0))
}

fn create_palette(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // CreatePalette(lpLogPalette): guarda as entradas para
    // GetPaletteEntries (palVersion u16, palNumEntries u16, depois
    // PALETTEENTRY de 4 bytes: R,G,B,flags).
    let ptr = ctx.arg32(0)?;
    let h = gdi_handle();
    if ptr != 0 {
        let mut hdr = [0u8; 4];
        if ctx.memory_read_buf(ptr, &mut hdr).is_ok() {
            let n = u16::from_le_bytes([hdr[2], hdr[3]]) as usize;
            if n > 0 && n <= 4096 {
                let mut entries = vec![[0u8; 4]; n];
                let mut buf = vec![0u8; n * 4];
                if ctx.memory_read_buf(ptr + 4, &mut buf).is_ok() {
                    for (e, c) in entries.iter_mut().zip(buf.chunks_exact(4)) {
                        e.copy_from_slice(c);
                    }
                    let mut map = GDI_PALETTES.lock().unwrap_or_else(|e| e.into_inner());
                    map.get_or_insert_with(Default::default).insert(h, entries);
                }
            }
        }
    }
    Ok(h)
}

fn get_palette_entries(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetPaletteEntries(hPal, iStartIndex, nEntries, lppe)
    let h = ctx.arg32(0)?;
    let start = ctx.arg32(1)? as usize;
    let count = ctx.arg32(2)? as usize;
    let out = ctx.arg32(3)?;
    if out == 0 || count == 0 {
        return Ok(0);
    }
    let stored = {
        let map = GDI_PALETTES.lock().unwrap_or_else(|e| e.into_inner());
        map.as_ref().and_then(|m| m.get(&h).cloned())
    };
    let mut written = 0u32;
    for i in 0..count {
        let e = stored
            .as_ref()
            .and_then(|v| v.get(start + i).copied())
            .unwrap_or([0, 0, 0, 0]);
        let _ = ctx.memory_write_buf(out + (i as u32) * 4, &e);
        written += 1;
    }
    Ok(written)
}

fn get_system_palette_entries(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetSystemPaletteEntries(hdc, iStart, nEntries, lppe): rampa de
    // cinzas plausível (as 20 cores estáticas do Windows seriam o
    // ideal; o chamador só precisa de entradas preenchidas).
    let start = ctx.arg32(1)?;
    let count = ctx.arg32(2)?;
    let out = ctx.arg32(3)?;
    if out == 0 {
        return Ok(0);
    }
    for i in 0..count {
        let v = ((start + i) & 0xFF) as u8;
        let _ = ctx.memory_write_buf(out + i * 4, &[v, v, v, 0]);
    }
    Ok(count)
}

fn select_palette(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SelectPalette: devolve um handle de paleta anterior sintético.
    Ok(gdi_handle())
}
fn realize_palette(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(256)
}
fn unrealize_palette(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}
fn delete_gdi_object(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // DeleteObject/DeleteDC: tira o handle dos registros (DIB section
    // e DC). Os espaços de handle não colidem (DCs 0x0002_0000+,
    // objetos GDI 0x2000_0000+), então remover dos dois é seguro.
    let h = ctx.arg32(0)?;
    if let Some(map) = GDI_DIBS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        map.remove(&h);
    }
    DCS.lock().unwrap_or_else(|e| e.into_inner()).remove(&h);
    Ok(1)
}
fn ret_one_gdi(_ctx: &mut dyn HleContext) -> EmuResult<u32> { Ok(1) }
fn ret_zero_gdi(_ctx: &mut dyn HleContext) -> EmuResult<u32> { Ok(0) }
fn ret_positive_gdi(_ctx: &mut dyn HleContext) -> EmuResult<u32> { Ok(1) }
fn ret_region_gdi(_ctx: &mut dyn HleContext) -> EmuResult<u32> { Ok(2) }
fn draw_noop(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // BitBlt/PatBlt/StretchBlt/MaskBlt/Rectangle/TextOut já tratado:
    // sem DC real, desenhar é sucesso silencioso.
    Ok(1)
}
fn set_bk_color(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetBkColor(hdc, color): guarda no DC e devolve a anterior
    // (padrão branco). DC desconhecido devolve o padrão, como antes.
    let hdc = ctx.arg32(0)?;
    let color = ctx.arg32(1)?;
    let mut dcs = DCS.lock().unwrap_or_else(|e| e.into_inner());
    match dcs.get_mut(&hdc) {
        Some(dc) => Ok(std::mem::replace(&mut dc.bk_color, color)),
        None => Ok(0x00FF_FFFF),
    }
}
fn set_text_color(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetTextColor(hdc, color): guarda no DC e devolve a anterior
    // (padrão preto). É a cor dos glifos do atlas de fonte (o Bob
    // Esponja pede branco sobre fundo preto).
    let hdc = ctx.arg32(0)?;
    let color = ctx.arg32(1)?;
    let mut dcs = DCS.lock().unwrap_or_else(|e| e.into_inner());
    match dcs.get_mut(&hdc) {
        Some(dc) => Ok(std::mem::replace(&mut dc.text_color, color)),
        None => Ok(0),
    }
}
fn set_bk_mode(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetBkMode(hdc, mode): 1 = TRANSPARENT, 2 = OPAQUE. Guarda no
    // DC e devolve o anterior (padrão OPAQUE).
    let hdc = ctx.arg32(0)?;
    let mode = ctx.arg32(1)?;
    let mut dcs = DCS.lock().unwrap_or_else(|e| e.into_inner());
    match dcs.get_mut(&hdc) {
        Some(dc) => Ok(std::mem::replace(&mut dc.bk_mode, mode)),
        None => Ok(2),
    }
}
fn set_text_align(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetTextAlign(hdc, fMode): devolve o alinhamento anterior. O HLE
    // não guarda estado de DC, então devolve o padrão do Windows =
    // TA_LEFT|TA_TOP|TA_NOUPDATECP = 0.
    Ok(0)
}
fn set_stretch_blt_mode(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(3)
}
fn set_rop2(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(13)
}
fn select_object(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SelectObject(hdc, h): devolve o objeto anterior sintético (o VCL
    // guarda e restaura). Se `h` é um DIB section e o DC tem estado,
    // o DIB vira o bitmap selecionado — o destino da rasterização de
    // texto. Fontes/pens/brushes não são DIBs e não mexem no bitmap
    // (o DC tem um slot por tipo de objeto).
    let hdc = ctx.arg32(0)?;
    let h = ctx.arg32(1)?;
    let is_dib = GDI_DIBS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|m| m.contains_key(&h));
    if is_dib {
        let mut dcs = DCS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(dc) = dcs.get_mut(&hdc) {
            dc.bitmap = h;
        }
    }
    Ok(gdi_handle())
}
fn get_object_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetObjectA(hObj, cbBuffer, lpvObject): estrutura zerada
    // (BITMAP/LOGFONT/layout) — o chamador headless não depende dos
    // campos. Devolve cbBuffer (bytes escritos).
    let cb = ctx.arg32(1)?;
    let out = ctx.arg32(2)?;
    if out != 0 && cb > 0 {
        let zeros = vec![0u8; cb as usize];
        let _ = ctx.memory_write_buf(out, &zeros);
    }
    Ok(cb)
}
fn move_to_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // MoveToEx(hdc, x, y, lpptOld): guarda a posição por DC.
    let hdc = ctx.arg32(0)?;
    let x = ctx.arg32(1)? as i32;
    let y = ctx.arg32(2)? as i32;
    let old_ptr = ctx.arg32(3)?;
    let mut map = GDI_POINTS.lock().unwrap_or_else(|e| e.into_inner());
    let old = map
        .get_or_insert_with(Default::default)
        .insert(hdc, (x, y))
        .unwrap_or((0, 0));
    drop(map);
    if old_ptr != 0 {
        let _ = ctx.memory_write_u32(old_ptr, old.0 as u32);
        let _ = ctx.memory_write_u32(old_ptr + 4, old.1 as u32);
    }
    Ok(1)
}
fn get_current_position_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let out = ctx.arg32(1)?;
    let (x, y) = {
        let map = GDI_POINTS.lock().unwrap_or_else(|e| e.into_inner());
        map.as_ref().and_then(|m| m.get(&hdc).copied()).unwrap_or((0, 0))
    };
    if out != 0 {
        let _ = ctx.memory_write_u32(out, x as u32);
        let _ = ctx.memory_write_u32(out + 4, y as u32);
    }
    Ok(1)
}
fn save_dc(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(gdi_handle() & 0xFFFF | 1)
}
fn restore_dc(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}
fn clip_rect_noop(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // IntersectClipRect/ExcludeClipRect: SIMPLEREGION (2).
    Ok(2)
}
fn get_pixel(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}
fn set_pixel_gdi(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let _ = ctx.arg32(3)?;
    Ok(0)
}
fn enum_fonts_noop(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // EnumFontsA/EnumFontFamiliesExA: nenhuma fonte (o chamador segue
    // com a padrão). 0 = enumeração terminada sem erro.
    Ok(0)
}
fn translate_charset_info(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // TranslateCharsetInfo(lpCharsetInfo, dwTranslation, dwSourceCharset):
    // preenche CHARSETINFO (16 bytes) com ANSI (1) / CP1252.
    let out = ctx.arg32(0)?;
    if out == 0 {
        return Ok(0);
    }
    let mut buf = [0u8; 16];
    buf[0] = 1; // ciCharset = ANSI_CHARSET
    buf[4..8].copy_from_slice(&1252u32.to_le_bytes()); // ciCodePage
    ctx.memory_write_buf(out, &buf)?;
    Ok(1)
}

fn get_clip_box(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetClipBox(hdc, lprc): retângulo da tela toda, SIMPLEREGION.
    let out = ctx.arg32(1)?;
    if out != 0 {
        let (w, h) = ctx.display_size();
        let _ = ctx.memory_write_u32(out, 0);
        let _ = ctx.memory_write_u32(out + 4, 0);
        let _ = ctx.memory_write_u32(out + 8, w);
        let _ = ctx.memory_write_u32(out + 12, h);
    }
    Ok(1)
}

static GDI_ORG: std::sync::Mutex<
    Option<std::collections::HashMap<u32, [(i32, i32); 4]>>,
> = std::sync::Mutex::new(None);

/// Slots de origem/extensão por DC: [0]=winOrg [1]=vpOrg [2]=winExt [3]=vpExt.
fn dc_org_slot(hdc: u32, slot: usize) -> (i32, i32) {
    let mut map = GDI_ORG.lock().unwrap_or_else(|e| e.into_inner());
    let e = map
        .get_or_insert_with(Default::default)
        .entry(hdc)
        .or_insert([(0, 0), (0, 0), (1, 1), (1, 1)]);
    e[slot]
}
fn dc_org_set(hdc: u32, slot: usize, v: (i32, i32)) -> (i32, i32) {
    let mut map = GDI_ORG.lock().unwrap_or_else(|e| e.into_inner());
    let e = map
        .get_or_insert_with(Default::default)
        .entry(hdc)
        .or_insert([(0, 0), (0, 0), (1, 1), (1, 1)]);
    let old = e[slot];
    e[slot] = v;
    old
}
fn write_point(ctx: &mut dyn HleContext, ptr: u32, v: (i32, i32)) {
    if ptr != 0 {
        let _ = ctx.memory_write_u32(ptr, v.0 as u32);
        let _ = ctx.memory_write_u32(ptr + 4, v.1 as u32);
    }
}
fn get_sys_color_brush(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetSysColorBrush(nIndex): pincel sintético por índice de cor.
    let i = ctx.arg32(0)?;
    Ok(0x3000_2000u32.wrapping_add(i))
}
fn wait_for_input_idle(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // WaitForInputIdle(hProcess, dwMilliseconds): sem processo filho.
    Ok(0) // WAIT_OBJECT_0
}
fn msg_wait_for_multiple_objects(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `MsgWaitForMultipleObjects(nCount, pHandles, bWaitAll, dwMilliseconds,
    // dwWakeMask)`: espera handles sinalizados **ou** mensagem na fila da
    // thread. Retornos: `WAIT_OBJECT_0+i` (handle i), `WAIT_OBJECT_0+nCount`
    // (mensagem), `WAIT_TIMEOUT` (0x102). Antes devolvia sempre
    // `WAIT_OBJECT_0` — a thread de áudio do Nightfire nunca olhava a fila
    // e o `WM_QUIT` do join da thread principal nunca era consumido
    // (deadlock no load da missão).
    let n = ctx.arg32(0)? as usize;
    let handles_ptr = ctx.arg32(1)?;
    let wait_all = ctx.arg32(2)? != 0;
    let timeout = ctx.arg32(3)?;
    let mut handles: Vec<u32> = Vec::new();
    if handles_ptr != 0 {
        for i in 0..n.min(1024) {
            handles.push(ctx.memory_read_u32(handles_ptr + 4 * i as u32)?);
        }
    }
    let signaled = |h: u32, ctx: &dyn HleContext| -> bool {
        if let Some(c) = ctx.sync_count(h) {
            return c > 0;
        }
        matches!(ctx.thread_state(h), Some(2))
    };
    // Mensagem tem prioridade sobre handle sinalizado: é o que destrava o
    // processamento de WM_QUIT em loops cujo handle fica sinalizado quase
    // sempre (thread de áudio do Nightfire: sem isto o join da thread
    // principal nunca terminava). Sem mensagem, vale o handle — e um
    // evento auto-reset bem-sucedido é consumido, como no Wait real.
    if ctx.peek_msg_hwnd(0).is_some() {
        return Ok(n as u32); // WAIT_OBJECT_0 + nCount: mensagem disponível
    }
    if !handles.is_empty() {
        if wait_all {
            if handles.iter().all(|&h| signaled(h, ctx)) {
                ctx.consume_auto_reset(handles[0]);
                return Ok(0);
            }
        } else if let Some(i) = handles.iter().position(|&h| signaled(h, ctx)) {
            let h = handles[i];
            ctx.consume_auto_reset(h);
            return Ok(i as u32);
        }
    }
    if timeout == 0 {
        return Ok(0x102); // WAIT_TIMEOUT
    }
    // Bloqueia até sinalar/timeout/mensagem: acorda no primeiro handle (o
    // escalonador acorda sentinela do MsgWait quando a fila recebe item).
    let wake = handles
        .first()
        .copied()
        .unwrap_or(emu_api::hle::MSGWAIT_WAKE_HANDLE);
    ctx.block_current_thread_timeout(wake, timeout);
    if ctx.peek_msg_hwnd(0).is_some() && handles.is_empty() {
        Ok(n as u32)
    } else {
        Ok(0)
    }
}
fn exit_windows_ex(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // ExitWindowsEx: não desliga nada; TRUE (o chamador segue).
    Ok(1)
}

fn char_next_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // CharNextA(lpString): ponteiro do próximo char (ANSI; DBCS simples:
    // byte líder 0x81..0x9F/0xE0..0xFC consome 2 se o 2º não for NUL).
    let ptr = ctx.arg32(0)?;
    if ptr == 0 {
        return Ok(0);
    }
    let first = ctx.memory_read_u32(ptr).unwrap_or(0) as u8;
    if first == 0 {
        return Ok(ptr);
    }
    if (0x81..=0x9F).contains(&first) || (0xE0..=0xFC).contains(&first) {
        let second = ctx.memory_read_u32(ptr + 1).unwrap_or(0) as u8;
        if second != 0 {
            return Ok(ptr + 2);
        }
    }
    Ok(ptr + 1)
}
fn char_prev_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // CharPrevA(lpStringBegin, lpString): char anterior (ANSI = -1,
    // sem voltar antes do início).
    let begin = ctx.arg32(0)?;
    let ptr = ctx.arg32(1)?;
    if ptr <= begin {
        return Ok(begin);
    }
    Ok(ptr - 1)
}

fn get_window_org_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let out = ctx.arg32(1)?;
    write_point(ctx, out, dc_org_slot(hdc, 0));
    Ok(1)
}
fn get_viewport_org_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let out = ctx.arg32(1)?;
    write_point(ctx, out, dc_org_slot(hdc, 1));
    Ok(1)
}
fn get_window_ext_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let out = ctx.arg32(1)?;
    write_point(ctx, out, dc_org_slot(hdc, 2));
    Ok(1)
}
fn get_viewport_ext_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let out = ctx.arg32(1)?;
    write_point(ctx, out, dc_org_slot(hdc, 3));
    Ok(1)
}
fn set_window_org_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let x = ctx.arg32(1)? as i32;
    let y = ctx.arg32(2)? as i32;
    let out = ctx.arg32(3)?;
    let old = dc_org_set(hdc, 0, (x, y));
    write_point(ctx, out, old);
    Ok(1)
}
fn set_viewport_org_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let x = ctx.arg32(1)? as i32;
    let y = ctx.arg32(2)? as i32;
    let out = ctx.arg32(3)?;
    let old = dc_org_set(hdc, 1, (x, y));
    write_point(ctx, out, old);
    Ok(1)
}
fn set_window_ext_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let x = ctx.arg32(1)? as i32;
    let y = ctx.arg32(2)? as i32;
    let out = ctx.arg32(3)?;
    let old = dc_org_set(hdc, 2, (x, y));
    write_point(ctx, out, old);
    Ok(1)
}
fn set_viewport_ext_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let x = ctx.arg32(1)? as i32;
    let y = ctx.arg32(2)? as i32;
    let out = ctx.arg32(3)?;
    let old = dc_org_set(hdc, 3, (x, y));
    write_point(ctx, out, old);
    Ok(1)
}

fn scale_window_ext_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // ScaleWindowExtEx(hdc, xn, xd, yn, yd, lpSize): nova extensão =
    // antiga * num/denom por eixo; devolve a antiga em *lpSize.
    // NÃO pode reutilizar `set_window_ext_ex`: lá o `lpSize` é o arg 3,
    // aqui é o arg 5 — o arg 3 é o numerador y (um inteiro, não um
    // ponteiro; escrever nele corromperia a memória do guest).
    scale_ext_ex(ctx, 2)
}
fn scale_viewport_ext_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // ScaleViewportExtEx(hdc, xn, xd, yn, yd, lpSize): idem, slot 3.
    scale_ext_ex(ctx, 3)
}
fn scale_ext_ex(ctx: &mut dyn HleContext, slot: usize) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let xn = ctx.arg32(1)? as i32;
    let xd = ctx.arg32(2)? as i32;
    let yn = ctx.arg32(3)? as i32;
    let yd = ctx.arg32(4)? as i32;
    let out = ctx.arg32(5)?;
    if xd == 0 || yd == 0 {
        return Ok(0);
    }
    let old = dc_org_slot(hdc, slot);
    let new = (
        ((old.0 as i64 * xn as i64) / xd as i64) as i32,
        ((old.1 as i64 * yn as i64) / yd as i64) as i32,
    );
    let _ = dc_org_set(hdc, slot, new);
    write_point(ctx, out, old);
    Ok(1)
}

fn dib_color_table(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetDIBColorTable/SetDIBColorTable: nenhuma cor definida (0).
    let _ = ctx.arg32(0)?;
    Ok(0)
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

/// Métricas da fonte padrão do sistema (fonte virtual, 8pt a 96 DPI).
/// O HLE não carrega fontes reais: `GetTextExtentPointA`/`GetTextMetricsA`
/// medem com estas métricas fixas — plausíveis para layout de UI (o
/// `launch.exe` do Antz, VB6, mede texto para posicionar controles) e
/// autoconsistentes (ascent + descent = height; o internal leading vive
/// dentro do ascent). A largura é por caractere médio: a métrica exata
/// não importa para um launcher, só precisa ser plausível e crescer com
/// o tamanho da string.
const TEXT_AVE_CHAR_WIDTH: i64 = 8;
const TEXT_MAX_CHAR_WIDTH: i32 = 16;
const TEXT_HEIGHT: i32 = 16;
const TEXT_ASCENT: i32 = 12;
const TEXT_DESCENT: i32 = 4;
const TEXT_INTERNAL_LEADING: i32 = 2;

/// Largura de uma string com `nchars` caracteres na fonte padrão,
/// saturada em `i32::MAX` (um `cbString` enorme não pode estourar).
fn text_width(nchars: i64) -> i32 {
    (nchars * TEXT_AVE_CHAR_WIDTH).clamp(0, i32::MAX as i64) as i32
}

/// Nº de caracteres de uma string ANSI para `GetTextExtentPointA`:
/// `cb == -1` lê até o NUL (`memory_read_cstr`, no máximo 4096 bytes);
/// `cb >= 0` é o nº de bytes (não lê o conteúdo — a largura só depende
/// do nº de caracteres); outro negativo é tratado como 0. Ponteiro NULL
/// é string vazia (defensivo, como o `lstrcmp`).
fn text_len_a(ctx: &mut dyn HleContext, s: u32, cb: i32) -> EmuResult<i64> {
    if s == 0 {
        return Ok(0);
    }
    if cb == -1 {
        Ok(ctx.memory_read_cstr(s, 4096)?.len() as i64)
    } else if cb >= 0 {
        Ok(cb as i64)
    } else {
        Ok(0)
    }
}

/// Nº de caracteres de uma string wide para `GetTextExtentPointW`:
/// igual ao `text_len_a`, em unidades UTF-16 (`cb` é o nº de caracteres,
/// não de bytes).
fn text_len_w(ctx: &mut dyn HleContext, s: u32, cb: i32) -> EmuResult<i64> {
    if s == 0 {
        return Ok(0);
    }
    if cb == -1 {
        Ok(ctx.memory_read_wide(s, 4096)?.len() as i64)
    } else if cb >= 0 {
        Ok(cb as i64)
    } else {
        Ok(0)
    }
}

/// Escreve um SIZE {cx, cy} (dois LONGs, 8 bytes) em `addr`.
fn write_size(ctx: &mut dyn HleContext, addr: u32, cx: i32, cy: i32) -> EmuResult<()> {
    let mut buf = [0u8; 8];
    buf[0..4].copy_from_slice(&cx.to_le_bytes());
    buf[4..8].copy_from_slice(&cy.to_le_bytes());
    ctx.memory_write_buf(addr, &buf)
}

/// `BOOL GetTextExtentPointA(HDC hdc, LPCSTR lpString, int cbString,
/// LPSIZE lpSize)`: mede a largura e a altura de uma string na fonte
/// padrão. A altura é sempre `TEXT_HEIGHT` (não depende do conteúdo,
/// nem da string vazia); a largura é `nchars * TEXT_AVE_CHAR_WIDTH`.
/// Devolve TRUE; 0 com hdc/lpSize NULL. O `launch.exe` do Antz (VB6,
/// via MSVBVM60.DLL) é o import que faltava depois do `lstrcmpiW`.
fn get_text_extent_point_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let s = ctx.arg32(1)?;
    let cb = ctx.arg32(2)? as i32;
    let out = ctx.arg32(3)?;
    if hdc == 0 || out == 0 {
        return Ok(0);
    }
    let nchars = text_len_a(ctx, s, cb)?;
    write_size(ctx, out, text_width(nchars), TEXT_HEIGHT)?;
    Ok(1)
}

/// `BOOL GetTextExtentPointW(HDC hdc, LPCWSTR lpString, int cbString,
/// LPSIZE lpSize)`: igual ao `GetTextExtentPointA`, em UTF-16.
fn get_text_extent_point_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let s = ctx.arg32(1)?;
    let cb = ctx.arg32(2)? as i32;
    let out = ctx.arg32(3)?;
    if hdc == 0 || out == 0 {
        return Ok(0);
    }
    let nchars = text_len_w(ctx, s, cb)?;
    write_size(ctx, out, text_width(nchars), TEXT_HEIGHT)?;
    Ok(1)
}

/// `BOOL GetTextMetricsA(HDC hdc, LPTEXTMETRICA lptm)`: preenche um
/// TEXTMETRIC (56 bytes) com as métricas da fonte padrão do sistema
/// (ver `TEXT_*`); 0 com hdc/lptm NULL. O `GetTextMetricsW` usa o
/// mesmo layout (os campos de caractere são BYTE nas duas versões).
fn get_text_metrics_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let tm = ctx.arg32(1)?;
    if hdc == 0 || tm == 0 {
        return Ok(0);
    }
    let mut b = [0u8; 56];
    let put = |b: &mut [u8; 56], off: usize, v: i32| {
        b[off..off + 4].copy_from_slice(&v.to_le_bytes());
    };
    put(&mut b, 0, TEXT_HEIGHT); // tmHeight
    put(&mut b, 4, TEXT_ASCENT); // tmAscent
    put(&mut b, 8, TEXT_DESCENT); // tmDescent
    put(&mut b, 12, TEXT_INTERNAL_LEADING); // tmInternalLeading
    put(&mut b, 16, 0); // tmExternalLeading
    put(&mut b, 20, TEXT_AVE_CHAR_WIDTH as i32); // tmAveCharWidth
    put(&mut b, 24, TEXT_MAX_CHAR_WIDTH); // tmMaxCharWidth
    put(&mut b, 28, 400); // tmWeight (FW_NORMAL)
    put(&mut b, 32, 0); // tmOverhang
    put(&mut b, 36, 96); // tmDigitizedAspectX (96 DPI)
    put(&mut b, 40, 96); // tmDigitizedAspectY (96 DPI)
    b[44] = 32; // tmFirstChar (' ')
    b[45] = 255; // tmLastChar
    b[46] = 63; // tmDefaultChar ('?')
    b[47] = 32; // tmBreakChar (' ')
    b[48] = 0; // tmItalic
    b[49] = 0; // tmUnderlined
    b[50] = 0; // tmStruckOut
    b[51] = 0x31; // tmPitchAndFamily (VARIABLE_PITCH | FF_SWISS)
    b[52] = 0; // tmCharSet (ANSI_CHARSET)
    ctx.memory_write_buf(tm, &b)?;
    Ok(1)
}

/// Fonte bitmap 8×16 embutida (ASCII imprimível 0x20..=0x7E, 16
/// bytes por glifo, bit 7 = pixel da esquerda; caixa-alta nas linhas
/// 1..=12, altura-x 5..=12, descendentes até 15). É a fonte do
/// rasterizador de `ExtTextOutA`/`TextOutA`: o HLE não carrega as
/// fontes do jogo (os .ttf/.pfb do `AddFontResourceA`), então os
/// glifos saem nesta fonte genérica — legível e com as métricas que
/// o `GetTextExtentPoint32A` reporta (avanço 8, altura 16), para o
/// atlas que o jogo monta por medição fechar com a rasterização.
/// Sem rasterizar, o atlas de fonte do Bob Esponja nascia vazio
/// (DIB zerado) e todo o texto desenhado dele — legendas de diálogo,
/// rótulos de hotspot ("Open Chest") — ficava invisível.
const FONT_8X16: [[u8; 16]; 95] = [
    // 0x20 ' '  !        "        #        $        %        &        '
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x00, 0x18, 0x18, 0x00, 0x00, 0x00],
    [0x00, 0x66, 0x66, 0x66, 0x24, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x24, 0x24, 0x7E, 0x24, 0x24, 0x24, 0x7E, 0x24, 0x24, 0x24, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x10, 0x3C, 0x76, 0x70, 0x70, 0x70, 0x3C, 0x16, 0x16, 0x16, 0x76, 0x76, 0x3C, 0x10, 0x00, 0x00],
    [0x00, 0x61, 0x92, 0x92, 0x64, 0x08, 0x08, 0x10, 0x10, 0x26, 0x49, 0x49, 0x86, 0x00, 0x00, 0x00],
    [0x00, 0x38, 0x44, 0x44, 0x28, 0x10, 0x2A, 0x44, 0x48, 0x50, 0x62, 0x64, 0x3B, 0x00, 0x00, 0x00],
    [0x00, 0x18, 0x18, 0x18, 0x30, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    // (        )        *        +        ,        -        .        /
    [0x00, 0x0C, 0x18, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x18, 0x0C, 0x00, 0x00, 0x00],
    [0x00, 0x30, 0x18, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x18, 0x30, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x92, 0x54, 0x38, 0x7C, 0x38, 0x54, 0x92, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x18, 0x7E, 0x18, 0x18, 0x18, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x30, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x01, 0x01, 0x02, 0x02, 0x04, 0x04, 0x08, 0x08, 0x10, 0x10, 0x20, 0x20, 0x40, 0x40, 0x00],
    // 0        1        2        3        4        5        6        7
    [0x00, 0x3C, 0x66, 0x6E, 0x76, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x18, 0x38, 0x78, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x7E, 0x00, 0x00, 0x00],
    [0x00, 0x3C, 0x66, 0x06, 0x06, 0x0C, 0x18, 0x30, 0x60, 0x60, 0x60, 0x60, 0x7E, 0x00, 0x00, 0x00],
    [0x00, 0x3C, 0x66, 0x06, 0x06, 0x1C, 0x06, 0x06, 0x06, 0x06, 0x66, 0x66, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x0C, 0x1C, 0x3C, 0x6C, 0xCC, 0xCC, 0xFE, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x00, 0x00, 0x00],
    [0x00, 0x7E, 0x60, 0x60, 0x60, 0x7C, 0x06, 0x06, 0x06, 0x06, 0x66, 0x66, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x3C, 0x66, 0x60, 0x60, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x7E, 0x06, 0x06, 0x0C, 0x0C, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x00, 0x00],
    // 8        9        :        ;        <        =        >        ?
    [0x00, 0x3C, 0x66, 0x66, 0x66, 0x3C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x3C, 0x66, 0x66, 0x66, 0x66, 0x3E, 0x06, 0x06, 0x06, 0x66, 0x66, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x18, 0x18, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x18, 0x18, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x30, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x06, 0x0C, 0x18, 0x30, 0x60, 0x30, 0x18, 0x0C, 0x06, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x60, 0x30, 0x18, 0x0C, 0x06, 0x0C, 0x18, 0x30, 0x60, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x3C, 0x66, 0x06, 0x06, 0x0C, 0x18, 0x18, 0x18, 0x00, 0x00, 0x18, 0x18, 0x00, 0x00, 0x00],
    // @        A        B        C        D        E        F        G
    [0x00, 0x3C, 0x66, 0x6E, 0x6A, 0x6A, 0x6E, 0x60, 0x3C, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x18, 0x24, 0x42, 0x42, 0x42, 0x7E, 0x42, 0x42, 0x42, 0x42, 0x42, 0x42, 0x00, 0x00, 0x00],
    [0x00, 0x7C, 0x66, 0x66, 0x66, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x7C, 0x00, 0x00, 0x00],
    [0x00, 0x3C, 0x66, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x66, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x78, 0x6C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x6C, 0x78, 0x00, 0x00, 0x00],
    [0x00, 0x7E, 0x60, 0x60, 0x60, 0x7C, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x7E, 0x00, 0x00, 0x00],
    [0x00, 0x7E, 0x60, 0x60, 0x60, 0x7C, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x00, 0x00, 0x00],
    [0x00, 0x3C, 0x66, 0x60, 0x60, 0x60, 0x6E, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3E, 0x00, 0x00, 0x00],
    // H        I        J        K        L        M        N        O
    [0x00, 0x66, 0x66, 0x66, 0x66, 0x66, 0x7E, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x00, 0x00, 0x00],
    [0x00, 0x3C, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x3E, 0x06, 0x06, 0x06, 0x06, 0x06, 0x06, 0x06, 0x06, 0x66, 0x66, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x66, 0x66, 0x6C, 0x78, 0x70, 0x60, 0x70, 0x78, 0x6C, 0x66, 0x66, 0x66, 0x00, 0x00, 0x00],
    [0x00, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x7E, 0x00, 0x00, 0x00],
    [0x00, 0x63, 0x77, 0x7F, 0x6B, 0x63, 0x63, 0x63, 0x63, 0x63, 0x63, 0x63, 0x63, 0x00, 0x00, 0x00],
    [0x00, 0x66, 0x76, 0x7E, 0x7E, 0x6E, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x00, 0x00, 0x00],
    [0x00, 0x3C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00, 0x00, 0x00],
    // P        Q        R        S        T        U        V        W
    [0x00, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x7C, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x00, 0x00, 0x00],
    [0x00, 0x3C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x6A, 0x6C, 0x66, 0x3A, 0x00, 0x00, 0x00],
    [0x00, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x7C, 0x6C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x00, 0x00, 0x00],
    [0x00, 0x3C, 0x66, 0x60, 0x60, 0x60, 0x3C, 0x06, 0x06, 0x06, 0x66, 0x66, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x7E, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x00, 0x00],
    [0x00, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x24, 0x18, 0x00, 0x00, 0x00],
    [0x00, 0x63, 0x63, 0x63, 0x63, 0x63, 0x63, 0x6B, 0x7F, 0x77, 0x63, 0x63, 0x63, 0x00, 0x00, 0x00],
    // X        Y        Z        [        \        ]        ^        _
    [0x00, 0x66, 0x66, 0x24, 0x24, 0x18, 0x18, 0x18, 0x24, 0x24, 0x66, 0x66, 0x66, 0x00, 0x00, 0x00],
    [0x00, 0x66, 0x66, 0x66, 0x66, 0x24, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x00, 0x00],
    [0x00, 0x7E, 0x06, 0x06, 0x0C, 0x18, 0x18, 0x30, 0x30, 0x60, 0x60, 0x60, 0x7E, 0x00, 0x00, 0x00],
    [0x00, 0x3C, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x40, 0x40, 0x20, 0x20, 0x10, 0x10, 0x08, 0x08, 0x04, 0x04, 0x02, 0x02, 0x01, 0x01, 0x00],
    [0x00, 0x3C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x18, 0x24, 0x42, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7E, 0x00, 0x00],
    // `        a        b        c        d        e        f        g
    [0x00, 0x30, 0x30, 0x18, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x3C, 0x06, 0x3E, 0x66, 0x66, 0x66, 0x66, 0x3E, 0x00, 0x00, 0x00],
    [0x00, 0x60, 0x60, 0x60, 0x60, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x7C, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x3C, 0x66, 0x60, 0x60, 0x60, 0x60, 0x66, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x06, 0x06, 0x06, 0x06, 0x3E, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3E, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x3C, 0x66, 0x7E, 0x60, 0x60, 0x60, 0x66, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x1C, 0x30, 0x30, 0x7C, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x3E, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3E, 0x06, 0x66, 0x66, 0x3C],
    // h        i        j        k        l        m        n        o
    [0x00, 0x60, 0x60, 0x60, 0x60, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x00, 0x00, 0x00],
    [0x00, 0x18, 0x18, 0x00, 0x00, 0x38, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x0C, 0x0C, 0x00, 0x00, 0x1C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x6C, 0x38],
    [0x00, 0x60, 0x60, 0x60, 0x60, 0x66, 0x6C, 0x78, 0x70, 0x78, 0x6C, 0x66, 0x66, 0x00, 0x00, 0x00],
    [0x00, 0x38, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x6A, 0x7F, 0x6B, 0x6B, 0x6B, 0x6B, 0x6B, 0x6B, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x3C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00, 0x00, 0x00],
    // p        q        r        s        t        u        v        w
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x7C, 0x60, 0x60, 0x60, 0x60],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x3E, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3E, 0x06, 0x06, 0x06, 0x06],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x6C, 0x76, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x3C, 0x66, 0x60, 0x3C, 0x06, 0x06, 0x66, 0x3C, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x30, 0x30, 0x7C, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x1C, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3E, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x24, 0x18, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x63, 0x63, 0x63, 0x63, 0x6B, 0x7F, 0x77, 0x63, 0x00, 0x00, 0x00],
    // x        y        z        {        |        }        ~
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x66, 0x24, 0x18, 0x18, 0x18, 0x24, 0x66, 0x66, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3E, 0x06, 0x06, 0x66, 0x3C],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x7E, 0x0C, 0x18, 0x18, 0x30, 0x30, 0x60, 0x7E, 0x00, 0x00, 0x00],
    [0x00, 0x0E, 0x18, 0x18, 0x18, 0x18, 0x70, 0x18, 0x18, 0x18, 0x18, 0x18, 0x0E, 0x00, 0x00, 0x00],
    [0x00, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x00, 0x00],
    [0x00, 0x70, 0x18, 0x18, 0x18, 0x18, 0x0E, 0x18, 0x18, 0x18, 0x18, 0x18, 0x70, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x32, 0x4C, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
];

/// Rasteriza `chars` no DIB selecionado no DC, a partir de (x, y),
/// com a fonte embutida 8×16 e as cores do DC. Sem DC com estado ou
/// sem DIB selecionado é sucesso silencioso (o comportamento antigo:
/// o launcher desenha para a janela, que não existe headless). Só
/// 24/32bpp; o byte alfa do 32bpp NÃO é tocado (o GDI real também
/// não o escreve — o jogo deriva o alfa do atlas da luminância).
/// Devolve TRUE; 0 só com hdc NULL (o contrato antigo).
fn rasterize_text(
    ctx: &mut dyn HleContext,
    hdc: u32,
    x: i32,
    y: i32,
    chars: &[u8],
) -> EmuResult<u32> {
    if hdc == 0 {
        return Ok(0);
    }
    let (bitmap, text_color, bk_color, bk_mode) = {
        let dcs = DCS.lock().unwrap_or_else(|e| e.into_inner());
        match dcs.get(&hdc) {
            Some(dc) => (dc.bitmap, dc.text_color, dc.bk_color, dc.bk_mode),
            None => return Ok(1),
        }
    };
    if bitmap == 0 {
        return Ok(1);
    }
    let dib = {
        let map = GDI_DIBS.lock().unwrap_or_else(|e| e.into_inner());
        match map.as_ref().and_then(|m| m.get(&bitmap).copied()) {
            Some(d) => d,
            None => return Ok(1),
        }
    };
    if dib.bpp != 32 && dib.bpp != 24 {
        return Ok(1);
    }
    let bytes_pp = (dib.bpp / 8) as i32;
    let row_bytes = (((dib.w as u32) * dib.bpp + 31) / 32) * 4;
    let height = dib.h.unsigned_abs() as i32;
    // COLORREF 0x00BBGGRR -> bytes do DIB (B, G, R).
    let rgb = |c: u32| [(c >> 16) as u8, (c >> 8) as u8, c as u8];
    let fg = rgb(text_color);
    let bg = rgb(bk_color);
    for (i, &ch) in chars.iter().enumerate() {
        let glyph = if (0x20..=0x7E).contains(&ch) {
            &FONT_8X16[(ch - 0x20) as usize]
        } else {
            &FONT_8X16[(b'?' - 0x20) as usize]
        };
        let cell_x = x + (i as i32) * (TEXT_AVE_CHAR_WIDTH as i32);
        for (r, &bits_row) in glyph.iter().enumerate() {
            let py = y + r as i32;
            if py < 0 || py >= height {
                continue;
            }
            // Top-down (h<0): a linha 0 é a de cima. Bottom-up: a
            // linha 0 fica no fim do buffer.
            let row = if dib.h < 0 { py } else { height - 1 - py };
            for col in 0..8i32 {
                let px = cell_x + col;
                if px < 0 || px >= dib.w {
                    continue;
                }
                let on = bits_row & (0x80 >> col) != 0;
                let color = if on {
                    Some(fg)
                } else if bk_mode == 2 {
                    Some(bg)
                } else {
                    None
                };
                if let Some(c) = color {
                    let addr = dib.bits
                        .wrapping_add((row as u32).wrapping_mul(row_bytes))
                        .wrapping_add((px * bytes_pp) as u32);
                    let _ = ctx.memory_write_buf(addr, &c);
                }
            }
        }
    }
    Ok(1)
}

/// Lê a string ANSI de um `TextOut`/`ExtTextOut`: `cb` caracteres
/// (teto 4096); `cb < 0` lê até o NUL. Ponteiro NULL = vazia.
fn text_chars_a(ctx: &mut dyn HleContext, s: u32, cb: i32) -> EmuResult<Vec<u8>> {
    if s == 0 {
        return Ok(Vec::new());
    }
    if cb < 0 {
        return ctx.memory_read_cstr(s, 4096);
    }
    let n = (cb as usize).min(4096);
    let mut buf = vec![0u8; n];
    if n > 0 {
        ctx.memory_read_buf(s, &mut buf)?;
    }
    Ok(buf)
}

/// Idem, UTF-16: unidades fora do ASCII viram '?' na rasterização.
fn text_chars_w(ctx: &mut dyn HleContext, s: u32, cb: i32) -> EmuResult<Vec<u8>> {
    if s == 0 {
        return Ok(Vec::new());
    }
    let units = if cb < 0 {
        ctx.memory_read_wide(s, 4096)?
    } else {
        let n = (cb as usize).min(4096);
        let mut buf = vec![0u8; n * 2];
        if n > 0 {
            ctx.memory_read_buf(s, &mut buf)?;
        }
        buf.chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect()
    };
    Ok(units
        .iter()
        .map(|&u| if u < 0x80 { u as u8 } else { b'?' })
        .collect())
}

/// `TextOutA(hdc, x, y, lpString, cbString)`.
fn text_out_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let x = ctx.arg32(1)? as i32;
    let y = ctx.arg32(2)? as i32;
    let (s, cb) = (ctx.arg32(3)?, ctx.arg32(4)? as i32);
    let chars = text_chars_a(ctx, s, cb)?;
    rasterize_text(ctx, hdc, x, y, &chars)
}

/// `TextOutW(hdc, x, y, lpString, cbString)`.
fn text_out_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let x = ctx.arg32(1)? as i32;
    let y = ctx.arg32(2)? as i32;
    let (s, cb) = (ctx.arg32(3)?, ctx.arg32(4)? as i32);
    let chars = text_chars_w(ctx, s, cb)?;
    rasterize_text(ctx, hdc, x, y, &chars)
}

/// `ExtTextOutA(hdc, x, y, fuOptions, lprc, lpString, cbCount, lpDx)`.
/// É o call site do atlas de fonte do Bob Esponja (0x407936, um por
/// glifo). `fuOptions`/`lprc`/`lpDx` são ignorados (sem clipping nem
/// espaçamento por caractere — o avanço é o da métrica fixa).
fn ext_text_out_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let x = ctx.arg32(1)? as i32;
    let y = ctx.arg32(2)? as i32;
    let (s, cb) = (ctx.arg32(5)?, ctx.arg32(6)? as i32);
    let chars = text_chars_a(ctx, s, cb)?;
    rasterize_text(ctx, hdc, x, y, &chars)
}

/// `ExtTextOutW(hdc, x, y, fuOptions, lprc, lpString, cbCount, lpDx)`.
fn ext_text_out_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let hdc = ctx.arg32(0)?;
    let x = ctx.arg32(1)? as i32;
    let y = ctx.arg32(2)? as i32;
    let (s, cb) = (ctx.arg32(5)?, ctx.arg32(6)? as i32);
    let chars = text_chars_w(ctx, s, cb)?;
    rasterize_text(ctx, hdc, x, y, &chars)
}

/// `int AddFontResourceA(LPCSTR lpszFilename)`: regista as fontes do
/// arquivo e devolve o nº de fontes adicionadas. O arquivo NÃO é
/// carregado de verdade — a rasterização de texto usa a fonte bitmap
/// embutida (`FONT_8X16`), não os .ttf/.pfb do jogo — mas o retorno
/// é o contrato: o Bob Esponja (sb4.exe, call sites 0x40cc45/
/// 0x40cc4c / 0x40cc53) CHECA o retorno (`test %eax,%eax`) e vai para
/// o erro "could not load multiple file font" se for 0. Devolve 1 para
/// qualquer caminho não-vazio e 0 só com ponteiro NULL ou string vazia.
/// A forma multi-arquivo (`fonts\bikibr18.pfm|fonts\bikibr18.pfb`, um
/// só cstr com `|` separando .pfm/.pfb) conta como um caminho válido.
/// LIMITAÇÃO: o caminho NÃO é verificado no VFS — `Vfs::resolve` só
/// resolve caminhos com letra de unidade (`C:\...`) e o jogo passa
/// caminhos relativos (`fonts\...`, resolvidos no Windows contra o
/// diretório do jogo); o HLE não tem diretório corrente. O jogo só usa
/// o retorno como "carregou ou não", então devolver 1 sem verificar é
/// o comportamento certo até haver rasterização/CWD no HLE.
fn add_font_resource_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let path = ctx.arg32(0)?;
    if path == 0 {
        return Ok(0);
    }
    let name = ctx.memory_read_cstr(path, 4096)?;
    Ok(if name.is_empty() { 0 } else { 1 })
}

/// `BOOL RemoveFontResourceA(LPCSTR lpszFilename)`: remove as fontes
/// registadas por `AddFontResourceA`; devolve TRUE em sucesso. O jogo
/// (call sites 0x40d045 / 0x40d04c / 0x40d053) não checa o retorno,
/// mas sem o handler o próximo bloqueio seria ele. Mesma validação do
/// `AddFontResourceA`: 0 só com ponteiro NULL ou string vazia.
fn remove_font_resource_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let path = ctx.arg32(0)?;
    if path == 0 {
        return Ok(0);
    }
    let name = ctx.memory_read_cstr(path, 4096)?;
    Ok(if name.is_empty() { 0 } else { 1 })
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
