//! Decodificador e interpretador x86-32 (int, x87, SSE/SSE2).

/// Reexport dos contratos compartilhados (mantém a dependência em uso
/// enquanto o crate é um esqueleto).
pub use emu_api as api;
