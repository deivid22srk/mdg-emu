//! `emu-pe` — loader e inspetor de binários PE32 (x86).
//!
//! Esta frente (A) começa pela **radiografia** (marco M2): parsear cabeçalhos,
//! seções, tabela de importações, exportações, relocações e TLS. O carregamento
//! em memória do guest vem no M3.

#![forbid(unsafe_code)]

pub mod loader;
pub mod parse;

pub use loader::{load_bytes, LoadedImage, PeImage, PeLoader};
pub use parse::{parse, ImportDll, ImportRef, PeError, PeFile, Section, TlsDir};

/// Formato do PE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeFormat {
    Pe32,
    Pe32Plus,
}
