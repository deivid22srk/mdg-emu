//! `emu-cpu-jit` — JIT x86-32 → AArch64.
//!
//! Traduz um bloco básico de x86 para AArch64 e executa o código nativo.
//! A corretude é garantida pelo **teste diferencial** contra o interpretador
//! de `emu-cpu` (o JIT deve produzir o mesmo estado de registradores).
//!
//! Estado atual (M9 inicial): o JIT cobre um subconjunto de instruções de
//! registrador/imediato (`mov`, `add`/`sub`/`and`/`or`/`xor`/`cmp`, `inc`/`dec`,
//! `nop`, `ret`). Memória e flags entram nos próximos passos.

#![deny(unsafe_op_in_unsafe_fn)]
// A infraestrutura de emissão/sincronismo (constantes `W_*`/`RK_*`,
// `regs_to_array`/`array_to_regs`/`libm_addrs`, campos de perfil) só tem
// uso sob `#[cfg(target_arch = "aarch64")]`. Compilado no host x86 (onde
// o CI de testes Rust roda), o compilador vê esses símbolos como mortos.
// Allow condicional em vez de apagar: no ARM eles são vivos e auditados.
#![cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]

pub mod aarch64;
pub mod block;
pub mod jit;

pub use jit::{Jit, JitError};
