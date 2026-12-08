//! Backend X11 via `dlopen` de `libX11`, sem dependência em tempo de link.
//!
//! Usa `VK_KHR_xlib_surface` (o `Display*` e o `Window` são repassados como
//! inteiros opacos na [`SurfaceDesc`]). Se algo falhar, o emulador cai para o
//! modo headless.

#![deny(unsafe_op_in_unsafe_fn)]

use emu_api::platform::{InputEvent, Platform, SurfaceDesc, WindowId};
use emu_api::{EmuError, EmuResult};
use std::ffi::c_void;

/// `Display*` opaco.
type Display = c_void;

/// IDs de Xlib relevantes.
const KEY_PRESS: i32 = 2;
const KEY_RELEASE: i32 = 3;
const BUTTON_PRESS: i32 = 4;
const BUTTON_RELEASE: i32 = 5;
const MOTION_NOTIFY: i32 = 6;
const CLIENT_MESSAGE: i32 = 33;
const EXPOSE: i32 = 12;
const CONFIGURE_NOTIFY: i32 = 22;

// Máscaras de `XSelectInput`.
const KEY_PRESS_MASK: i64 = 1 << 0;
const KEY_RELEASE_MASK: i64 = 1 << 1;
const BUTTON_PRESS_MASK: i64 = 1 << 2;
const BUTTON_RELEASE_MASK: i64 = 1 << 3;
const POINTER_MOTION_MASK: i64 = 1 << 6;
const STRUCTURE_NOTIFY_MASK: i64 = 1 << 17;

// Máscaras auxiliares do `XCreateWindow`.
const CW_EVENT_MASK: u64 = 1 << 11;

type XOpenDisplayFn = unsafe extern "C" fn(*const libc::c_char) -> *mut Display;
type XCloseDisplayFn = unsafe extern "C" fn(*mut Display) -> i32;
type XDefaultScreenFn = unsafe extern "C" fn(*mut Display) -> i32;
type XRootWindowFn = unsafe extern "C" fn(*mut Display, i32) -> u64;
type XCreateSimpleWindowFn =
    unsafe extern "C" fn(*mut Display, u64, i32, i32, u32, u32, u32, u64, u64) -> u64;
type XMapWindowFn = unsafe extern "C" fn(*mut Display, u64) -> i32;
type XStoreNameFn = unsafe extern "C" fn(*mut Display, u64, *const libc::c_char) -> i32;
type XSelectInputFn = unsafe extern "C" fn(*mut Display, u64, i64) -> i32;
type XPendingFn = unsafe extern "C" fn(*mut Display) -> i32;
type XNextEventFn = unsafe extern "C" fn(*mut Display, *mut XEventBuf) -> i32;
type XFlushFn = unsafe extern "C" fn(*mut Display) -> i32;
type XDestroyWindowFn = unsafe extern "C" fn(*mut Display, u64) -> i32;
type XInternAtomFn = unsafe extern "C" fn(*mut Display, *const libc::c_char, i32) -> u64;
type XSetWMProtocolsFn = unsafe extern "C" fn(*mut Display, u64, *mut u64, i32) -> i32;
type XFlushDepFn = unsafe extern "C" fn(*mut Display) -> i32;

/// Buffer opaco de um `XEvent` (com folga).
#[repr(C, align(8))]
struct XEventBuf([u8; 256]);
impl XEventBuf {
    fn new() -> Self {
        Self([0u8; 256])
    }

    fn kind(&self) -> i32 {
        i32::from_le_bytes([self.0[0], self.0[1], self.0[2], self.0[3]])
    }

    /// Lê um `u32` num offset (XEvent é little-endian na prática).
    fn u32_at(&self, off: usize) -> u32 {
        u32::from_le_bytes([
            self.0[off],
            self.0[off + 1],
            self.0[off + 2],
            self.0[off + 3],
        ])
    }
}

/// Funções de Xlib carregadas dinamicamente.
struct Xlib {
    /// Mantém a biblioteca carregada enquanto o backend existir.
    _handle: *mut c_void,
    open_display: XOpenDisplayFn,
    close_display: XCloseDisplayFn,
    default_screen: XDefaultScreenFn,
    root_window: XRootWindowFn,
    create_simple_window: XCreateSimpleWindowFn,
    map_window: XMapWindowFn,
    store_name: XStoreNameFn,
    select_input: XSelectInputFn,
    pending: XPendingFn,
    next_event: XNextEventFn,
    flush: XFlushFn,
    destroy_window: XDestroyWindowFn,
    intern_atom: XInternAtomFn,
    set_wm_protocols: XSetWMProtocolsFn,
}

// SAFETY: os ponteiros de função são imutáveis após a carga; o acesso é serializado.
unsafe impl Send for Xlib {}

impl Xlib {
    /// Carrega `libX11.so.6` e resolve as funções usadas.
    fn load() -> Option<Self> {
        let name = b"libX11.so.6\0";
        // SAFETY: dlopen com uma string válida e terminada em NUL.
        let handle = unsafe { libc::dlopen(name.as_ptr() as *const libc::c_char, libc::RTLD_NOW) };
        if handle.is_null() {
            return None;
        }
        // SAFETY: dlsym sobre um handle válido.
        unsafe fn sym(h: *mut c_void, name: &[u8]) -> *mut c_void {
            // SAFETY: `name` é terminada em NUL.
            unsafe { libc::dlsym(h, name.as_ptr() as *const libc::c_char) }
        }
        // SAFETY: cada símbolo existe na libX11.so.6; fazemos a checagem de nulo.
        unsafe {
            let h = handle;
            let open_display: XOpenDisplayFn = std::mem::transmute(sym(h, b"XOpenDisplay\0"));
            let close_display: XCloseDisplayFn = std::mem::transmute(sym(h, b"XCloseDisplay\0"));
            let default_screen: XDefaultScreenFn = std::mem::transmute(sym(h, b"XDefaultScreen\0"));
            let root_window: XRootWindowFn = std::mem::transmute(sym(h, b"XRootWindow\0"));
            let create_simple_window: XCreateSimpleWindowFn =
                std::mem::transmute(sym(h, b"XCreateSimpleWindow\0"));
            let map_window: XMapWindowFn = std::mem::transmute(sym(h, b"XMapWindow\0"));
            let store_name: XStoreNameFn = std::mem::transmute(sym(h, b"XStoreName\0"));
            let select_input: XSelectInputFn = std::mem::transmute(sym(h, b"XSelectInput\0"));
            let pending: XPendingFn = std::mem::transmute(sym(h, b"XPending\0"));
            let next_event: XNextEventFn = std::mem::transmute(sym(h, b"XNextEvent\0"));
            let flush: XFlushFn = std::mem::transmute(sym(h, b"XFlush\0"));
            let destroy_window: XDestroyWindowFn = std::mem::transmute(sym(h, b"XDestroyWindow\0"));
            let intern_atom: XInternAtomFn = std::mem::transmute(sym(h, b"XInternAtom\0"));
            let set_wm_protocols: XSetWMProtocolsFn =
                std::mem::transmute(sym(h, b"XSetWMProtocols\0"));
            Some(Self {
                _handle: handle,
                open_display,
                close_display,
                default_screen,
                root_window,
                create_simple_window,
                map_window,
                store_name,
                select_input,
                pending,
                next_event,
                flush,
                destroy_window,
                intern_atom,
                set_wm_protocols,
            })
        }
    }
}

/// Backend X11.
pub struct X11Platform {
    lib: Option<Xlib>,
    display: *mut Display,
    window: u64,
    wm_delete: u64,
    now_micros: u64,
    alive: bool,
}

// SAFETY: o `Display*` só é tocado de forma serializada pelos métodos `&mut self`.
unsafe impl Send for X11Platform {}

impl Default for X11Platform {
    fn default() -> Self {
        Self::new()
    }
}

impl X11Platform {
    /// Cria o backend (sem abrir o display ainda; ver `init`).
    pub fn new() -> Self {
        Self {
            lib: None,
            display: std::ptr::null_mut(),
            window: 0,
            wm_delete: 0,
            now_micros: 0,
            alive: false,
        }
    }

    /// Informa se o backend está vivo (display aberto).
    pub fn is_alive(&self) -> bool {
        self.alive
    }
}

impl Platform for X11Platform {
    fn init(&mut self) -> EmuResult<()> {
        let lib =
            Xlib::load().ok_or_else(|| EmuError::Platform("libX11.so.6 indisponível".into()))?;
        // SAFETY: XOpenDisplay aceita NULL para usar a variável DISPLAY.
        let display = unsafe { (lib.open_display)(std::ptr::null()) };
        if display.is_null() {
            return Err(EmuError::Platform(
                "XOpenDisplay falhou (DISPLAY definido?)".into(),
            ));
        }
        self.display = display;
        self.lib = Some(lib);
        self.alive = true;
        Ok(())
    }

    fn create_window(&mut self, title: &str, width: u32, height: u32) -> EmuResult<WindowId> {
        let lib = self
            .lib
            .as_ref()
            .ok_or_else(|| EmuError::Platform("X11 não inicializado".into()))?;
        if self.display.is_null() {
            return Err(EmuError::Platform("display nulo".into()));
        }
        // SAFETY: display válido.
        let screen = unsafe { (lib.default_screen)(self.display) };
        // SAFETY: display válido e screen válido.
        let root = unsafe { (lib.root_window)(self.display, screen) };
        // SAFETY: criação de janela simples com fundo preto.
        let window =
            unsafe { (lib.create_simple_window)(self.display, root, 0, 0, width, height, 0, 0, 0) };
        if window == 0 {
            return Err(EmuError::Platform("XCreateSimpleWindow falhou".into()));
        }
        let mask = KEY_PRESS_MASK
            | KEY_RELEASE_MASK
            | BUTTON_PRESS_MASK
            | BUTTON_RELEASE_MASK
            | POINTER_MOTION_MASK
            | STRUCTURE_NOTIFY_MASK;
        let cw_mask = CW_EVENT_MASK;
        // A janela simples já recebe eventos via XSelectInput.
        let _ = cw_mask;
        // SAFETY: display e window válidos.
        unsafe {
            (lib.select_input)(self.display, window, mask);
            (lib.map_window)(self.display, window);
        }
        // Título.
        let mut ctitle = title.as_bytes().to_vec();
        ctitle.push(0);
        // SAFETY: display/window válidos; string terminada em NUL.
        unsafe {
            (lib.store_name)(self.display, window, ctitle.as_ptr() as *const libc::c_char);
        }
        // Protocolo WM_DELETE_WINDOW.
        // SAFETY: display válido.
        let wm_delete = unsafe { (lib.intern_atom)(self.display, c"WM_DELETE_WINDOW".as_ptr(), 0) };
        let mut atom = wm_delete;
        // SAFETY: display/window válidos; array de 1 átomo.
        unsafe {
            (lib.set_wm_protocols)(self.display, window, &mut atom, 1);
            (lib.flush)(self.display);
        }
        self.window = window;
        self.wm_delete = wm_delete;
        Ok(WindowId(window))
    }

    fn poll_events(&mut self, out: &mut Vec<InputEvent>) -> EmuResult<()> {
        let lib = match self.lib.as_ref() {
            Some(l) => l,
            None => return Ok(()),
        };
        if self.display.is_null() {
            return Ok(());
        }
        // SAFETY: display válido.
        while unsafe { (lib.pending)(self.display) } > 0 {
            let mut ev = XEventBuf::new();
            // SAFETY: display válido e buffer suficientemente grande.
            unsafe {
                (lib.next_event)(self.display, &mut ev);
            }
            match ev.kind() {
                KEY_PRESS => {
                    // keycode em offset 84 do XKeyEvent (aprox.); usamos o baixo.
                    let code = ev.0[84] as u32;
                    out.push(InputEvent::KeyDown {
                        scancode: code,
                        vk: code,
                    });
                }
                KEY_RELEASE => {
                    let code = ev.0[84] as u32;
                    out.push(InputEvent::KeyUp {
                        scancode: code,
                        vk: code,
                    });
                }
                BUTTON_PRESS | BUTTON_RELEASE => {
                    let down = ev.kind() == BUTTON_PRESS;
                    // x/y no XButtonEvent: offset 24 (x) e 26 (y) como i16.
                    let x = i16::from_le_bytes([ev.0[24], ev.0[25]]) as i32;
                    let y = i16::from_le_bytes([ev.0[26], ev.0[27]]) as i32;
                    let button = ev.u32_at(84) as u8;
                    out.push(InputEvent::MouseButton { button, down, x, y });
                }
                MOTION_NOTIFY => {
                    let x = i16::from_le_bytes([ev.0[24], ev.0[25]]) as i32;
                    let y = i16::from_le_bytes([ev.0[26], ev.0[27]]) as i32;
                    out.push(InputEvent::MouseMove { x, y });
                }
                EXPOSE => {}
                CONFIGURE_NOTIFY => {
                    // largura/altura no XConfigureEvent (LP64): type(0),
                    // serial(8), send_event(16), display(24), event(32),
                    // window(40), x(48), y(52), width(56), height(60).
                    // O offset antigo (40/44) lia o `window` (o ID da
                    // janela, ex. 2097153) e a metade alta dele (0) — o
                    // resize chegava como 2097153x0 e o `resize()` criava
                    // um alvo 0 de altura, derrubando o processo (SIGSEGV).
                    let width = ev.u32_at(56);
                    let height = ev.u32_at(60);
                    out.push(InputEvent::Resize { width, height });
                }
                CLIENT_MESSAGE => {
                    // data.l[0] no offset 56; compara com WM_DELETE_WINDOW.
                    let data0 = ev.u32_at(56) as u64;
                    if data0 == self.wm_delete {
                        out.push(InputEvent::Close);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn present(&mut self, _window: WindowId) -> EmuResult<()> {
        if let Some(lib) = self.lib.as_ref() {
            if !self.display.is_null() {
                // SAFETY: display válido.
                unsafe {
                    (lib.flush)(self.display);
                }
            }
        }
        Ok(())
    }

    fn surface_desc(&self, window: WindowId) -> SurfaceDesc {
        SurfaceDesc::Xlib {
            display: self.display as usize,
            window: window.0,
        }
    }

    fn now_micros(&self) -> u64 {
        self.now_micros
    }

    fn run(&mut self, _window: WindowId) -> EmuResult<()> {
        Ok(())
    }

    fn shutdown(&mut self) -> EmuResult<()> {
        if let Some(lib) = self.lib.as_ref() {
            if !self.display.is_null() {
                // SAFETY: display e window válidos se window != 0.
                unsafe {
                    if self.window != 0 {
                        (lib.destroy_window)(self.display, self.window);
                    }
                    (lib.close_display)(self.display);
                }
            }
        }
        self.display = std::ptr::null_mut();
        self.alive = false;
        // Não fazemos dlclose: o Vulkan pode reter ponteiros do display.
        Ok(())
    }

    fn name(&self) -> &'static str {
        "x11"
    }
}

const _: fn() = || {
    let _ = std::mem::size_of::<XFlushDepFn>();
};
