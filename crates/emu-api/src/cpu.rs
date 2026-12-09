//! Contrato de CPU x86-32.

use crate::{Address, EmuResult};

/// Registradores de propósito geral e de controle de 32 bits.
///
/// Mantido como struct plano e `Copy` de propósito: o interpretador e o JIT
/// produzem o mesmo estado, o que permite o teste diferencial.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(C)]
pub struct Registers {
    pub eax: u32,
    pub ecx: u32,
    pub edx: u32,
    pub ebx: u32,
    pub esp: u32,
    pub ebp: u32,
    pub esi: u32,
    pub edi: u32,
    pub eip: u32,
    pub eflags: u32,
    pub cs: u16,
    pub ds: u16,
    pub es: u16,
    pub fs: u16,
    pub gs: u16,
    pub ss: u16,
    /// Base do segmento FS (aponta para o TEB). Segmentos planos usam 0.
    pub fs_base: u32,
    /// Base do segmento GS.
    pub gs_base: u32,
    /// Registradores XMM (128 bits cada), em 4 palavras little-endian.
    pub xmm: [[u32; 4]; 8],
    /// `MXCSR` (controle/status SSE).
    pub mxcsr: u32,
    /// Registradores MMX (64 bits cada, `mm0`..`mm7`).
    ///
    /// No hardware real eles são um alias dos 80 bits dos registradores
    /// x87; aqui são um arquivo separado porque o x87 do emulador guarda
    /// `f64` (a conversão bit-exata do alias é lossy). `EMMS` marca os
    /// registradores x87 como vazios, mas os valores MMX permanecem aqui
    /// (só são lidos por instruções MMX). O JIT não traduz `movq` MMX:
    /// o bloco termina antes dele e o interpretador o executa.
    pub mm: [u64; 8],
}

bitflags::bitflags! {
    /// Flags de `EFLAGS` que interessam ao emulador.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct EFlags: u32 {
        const CF = 1 << 0;
        const PF = 1 << 2;
        const AF = 1 << 4;
        const ZF = 1 << 6;
        const SF = 1 << 7;
        const TF = 1 << 8;
        const IF = 1 << 9;
        const DF = 1 << 10;
        const OF = 1 << 11;
        // bits 12-13: IOPL
        const NT = 1 << 14;
        const RF = 1 << 16;
        const VM = 1 << 17;
        const AC = 1 << 18;
        const ID = 1 << 21;
    }
}

/// Uma exceção parada a ser despachada (SEH do guest).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exception {
    pub code: u32,
    pub address: Address,
    /// Endereço da instrução que falhou.
    pub faulting_eip: Address,
}

/// Resultado de um passo ou bloco de execução.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepResult {
    /// Executou instruções; pode continuar.
    Continue,
    /// O guest pediu para sair.
    Exit(u32),
    /// Uma chamada HLE foi disparada (tratada por quem chamou).
    HleCall,
    /// Uma exceção precisa ser despachada (SEH).
    Raise(Exception),
    /// Uma instrução não implementada foi atingida.
    Unimplemented { len: u8, bytes: [u8; 15] },
}

/// Backend de execução da CPU. O interpretador e o JIT implementam isto.
pub trait CpuBackend {
    /// Executa uma única instrução.
    fn step(
        &mut self,
        regs: &mut Registers,
        mem: &mut dyn crate::memory::GuestMemory,
    ) -> EmuResult<StepResult>;

    /// Executa até `budget` instruções (ou um evento).
    ///
    /// Retorna o número de instruções executadas e o motivo da parada.
    fn run(
        &mut self,
        regs: &mut Registers,
        mem: &mut dyn crate::memory::GuestMemory,
        budget: u64,
    ) -> EmuResult<(u64, StepResult)>;

    /// Nome do backend ("interp", "jit-aarch64").
    fn name(&self) -> &'static str;
}
