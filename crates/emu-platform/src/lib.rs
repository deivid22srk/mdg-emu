//! `emu-platform` — janela, entrada e tempo.
//!
//! Backends:
//! - [`headless`] — sem display; usado nos testes e no fallback obrigatório.
//! - [`x11`] — Termux:X11 via `dlopen` de `libX11`/`libxcb`, sem dependência
//!   em tempo de link.
//!
//! (O backend Android fica em `emu-platform-android`, na Fase 2.)

#![deny(unsafe_op_in_unsafe_fn)]

pub mod headless;
pub mod image;
pub mod x11;

pub use headless::HeadlessPlatform;
pub use image::{write_png, write_ppm, Image};
pub use x11::X11Platform;

/// Tipo do backend de plataforma escolhido em tempo de execução.
pub enum Backend {
    Headless(HeadlessPlatform),
    X11(X11Platform),
}
