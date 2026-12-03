//! Contrato da camada de plataforma: janela, entrada, tempo, áudio, armazenamento.
//!
//! Backends: `x11` (Termux:X11), `headless` (testes) e `android` (depois).

use crate::EmuResult;

/// Identificador opaco de janela do host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowId(pub u64);

/// Evento de entrada vindo da plataforma.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEvent {
    KeyDown {
        scancode: u32,
        vk: u32,
    },
    KeyUp {
        scancode: u32,
        vk: u32,
    },
    MouseMove {
        x: i32,
        y: i32,
    },
    MouseButton {
        button: u8,
        down: bool,
        x: i32,
        y: i32,
    },
    Resize {
        width: u32,
        height: u32,
    },
    Close,
}

/// Opções de criação de janela.
#[derive(Debug, Clone, Copy)]
pub struct WindowDesc {
    pub title_max: usize,
    pub width: u32,
    pub height: u32,
}

/// Backend de plataforma.
pub trait Platform {
    /// Inicializa a plataforma (abre display, carrega WSI...).
    fn init(&mut self) -> EmuResult<()>;

    /// Cria a superfície de apresentação e devolve um identificador.
    fn create_window(&mut self, title: &str, width: u32, height: u32) -> EmuResult<WindowId>;

    /// Bombeia eventos pendentes da plataforma.
    fn poll_events(&mut self, out: &mut Vec<InputEvent>) -> EmuResult<()>;

    /// Marca a superfície como pronta para apresentar.
    fn present(&mut self, window: WindowId) -> EmuResult<()>;

    /// Descrição para o backend Vulkan criar a `VkSurfaceKHR`.
    fn surface_desc(&self, window: WindowId) -> SurfaceDesc;

    /// Tempo virtual em microssegundos (controlado pelo emulador).
    fn now_micros(&self) -> u64;

    /// Loop principal da plataforma (proteção/eventos); `headless` não usa.
    fn run(&mut self, window: WindowId) -> EmuResult<()>;

    /// Encerra a plataforma.
    fn shutdown(&mut self) -> EmuResult<()>;

    /// Nome do backend ("x11", "headless", "android").
    fn name(&self) -> &'static str;
}

/// Descrição usada pela GPU para criar a superfície nativa.
#[derive(Debug, Clone, Copy)]
pub enum SurfaceDesc {
    /// X11 sobre XCB: `(connection ptr, window id)`.
    Xcb { connection: usize, window: u32 },
    /// X11 sobre Xlib: `(display ptr, window id)`.
    Xlib { display: usize, window: u64 },
    /// Android: `ANativeWindow*` (opaco).
    Android { window: usize },
    /// Sem superfície: renderiza offscreen.
    Headless,
}
