//! HLE kernel32: threads, heap, tempo, SEH, msvcrt.

/// Reexport dos contratos compartilhados (mantém a dependência em uso
/// enquanto o crate é um esqueleto).
pub use emu_api as api;
