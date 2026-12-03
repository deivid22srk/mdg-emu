//! `emu-cpu` — decodificador e interpretador x86-32.
//!
//! Referência de corretude (o JIT de `emu-cpu-jit` implementa o mesmo
//! `CpuBackend` e é validado por teste diferencial contra este).
//!
//! M3: subconjunto inteiro suficiente para os PEs de teste.
//! M4: completa x87, MMX, SSE/SSE2, SEH.

#![deny(unsafe_op_in_unsafe_fn)]

pub mod decode;
pub mod flags;
pub mod interp;
pub mod sse;
pub mod x87;

pub use decode::{decode, insn_len, Insn, MemOperand, Operand};
pub use interp::Interpreter;
pub use x87::{BinOp, Fpu, X87MemKind, X87};
