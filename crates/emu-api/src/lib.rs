//! `emu-api` — contratos compartilhados de todo o emulador.
//!
//! Este crate **só contém traits e tipos**. Nenhuma lógica pesada, nenhum
//! `unsafe`. Os crates de implementação (`emu-cpu`, `emu-gpu`, `emu-pe`, ...)
//! dependem dele e nunca uns dos outros diretamente, exceto através das
//! fronteiras definidas aqui.
//!
//! Mapa de contratos:
//! - [`memory::GuestMemory`] — memória do guest (reserva de 4 GB).
//! - [`cpu::CpuBackend`] — interpretador e JIT implementam o mesmo trait.
//! - [`hle::HleRegistry`] / [`hle::Machine`] — ABI de chamadas HLE.
//! - [`platform::Platform`] — X11, headless, Android.
//! - [`gpu::GpuBackend`] — a camada D3D8 só fala com este trait.
//! - [`snapshot::Snapshot`] — salvar/restaurar todo componente com estado.

#![forbid(unsafe_code)]

pub mod cpu;
pub mod diag;
pub mod error;
pub mod gpu;
pub mod hle;
pub mod memory;
pub mod platform;
pub mod snapshot;

/// Endereço virtual de 32 bits do guest.
pub type Address = u32;

/// Valor de 32 bits do guest.
pub type U32 = u32;

pub use error::{EmuError, EmuResult, MemAccess};
