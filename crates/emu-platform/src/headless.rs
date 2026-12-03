//! Backend headless: sem display, renderiza offscreen e permite readback.

use emu_api::platform::{InputEvent, Platform, SurfaceDesc, WindowId};
use emu_api::EmuResult;

/// Plataforma sem display.
#[derive(Default)]
pub struct HeadlessPlatform {
    /// Tempo virtual em microssegundos, controlado pelo emulador.
    now_micros: u64,
    /// Eventos enfileirados manualmente (testes).
    queue: Vec<InputEvent>,
    /// Tamanho da janela lógica.
    size: (u32, u32),
}

impl HeadlessPlatform {
    /// Cria uma plataforma headless.
    pub fn new() -> Self {
        Self::default()
    }

    /// Avança o relógio virtual.
    pub fn advance(&mut self, micros: u64) {
        self.now_micros += micros;
    }

    /// Enfileira um evento de entrada (para replay determinístico).
    pub fn push_event(&mut self, ev: InputEvent) {
        self.queue.push(ev);
    }

    /// Tamanho lógico atual.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }
}

impl Platform for HeadlessPlatform {
    fn init(&mut self) -> EmuResult<()> {
        Ok(())
    }

    fn create_window(&mut self, _title: &str, width: u32, height: u32) -> EmuResult<WindowId> {
        self.size = (width, height);
        Ok(WindowId(0))
    }

    fn poll_events(&mut self, out: &mut Vec<InputEvent>) -> EmuResult<()> {
        out.append(&mut self.queue);
        Ok(())
    }

    fn present(&mut self, _window: WindowId) -> EmuResult<()> {
        Ok(())
    }

    fn surface_desc(&self, _window: WindowId) -> SurfaceDesc {
        SurfaceDesc::Headless
    }

    fn now_micros(&self) -> u64 {
        self.now_micros
    }

    fn run(&mut self, _window: WindowId) -> EmuResult<()> {
        // Headless não tem loop de eventos próprio.
        Ok(())
    }

    fn shutdown(&mut self) -> EmuResult<()> {
        Ok(())
    }

    fn name(&self) -> &'static str {
        "headless"
    }
}
