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

/// Savestate (ACHADO-045): registradores completos (GPR/EIP/EFLAGS,
/// segmentos+bases, XMM/MXCSR, MMX). O x87 vive no `Fpu` (emu-cpu).
impl crate::snapshot::Snapshot for Registers {
    fn snapshot_version(&self) -> u32 {
        1
    }

    fn save(&self, w: &mut dyn crate::snapshot::SnapshotWriter) -> EmuResult<()> {
        for v in [
            self.eax, self.ecx, self.edx, self.ebx, self.esp, self.ebp, self.esi, self.edi,
            self.eip, self.eflags,
        ] {
            w.write_u32(v)?;
        }
        for v in [self.cs, self.ds, self.es, self.fs, self.gs, self.ss] {
            w.write_u16(v)?;
        }
        w.write_u32(self.fs_base)?;
        w.write_u32(self.gs_base)?;
        for xmm in &self.xmm {
            for v in xmm {
                w.write_u32(*v)?;
            }
        }
        w.write_u32(self.mxcsr)?;
        for v in &self.mm {
            w.write_u64(*v)?;
        }
        Ok(())
    }

    fn load(&mut self, r: &mut dyn crate::snapshot::SnapshotReader) -> EmuResult<()> {
        // Lê tudo antes de tocar em `self` (payload truncado não deixa
        // registradores pela metade).
        let mut gpr = [0u32; 10];
        for v in &mut gpr {
            *v = r.read_u32()?;
        }
        let mut seg = [0u16; 6];
        for v in &mut seg {
            *v = r.read_u16()?;
        }
        let fs_base = r.read_u32()?;
        let gs_base = r.read_u32()?;
        let mut xmm = [[0u32; 4]; 8];
        for reg in &mut xmm {
            for v in reg {
                *v = r.read_u32()?;
            }
        }
        let mxcsr = r.read_u32()?;
        let mut mm = [0u64; 8];
        for v in &mut mm {
            *v = r.read_u64()?;
        }
        *self = Registers {
            eax: gpr[0],
            ecx: gpr[1],
            edx: gpr[2],
            ebx: gpr[3],
            esp: gpr[4],
            ebp: gpr[5],
            esi: gpr[6],
            edi: gpr[7],
            eip: gpr[8],
            eflags: gpr[9],
            cs: seg[0],
            ds: seg[1],
            es: seg[2],
            fs: seg[3],
            gs: seg[4],
            ss: seg[5],
            fs_base,
            gs_base,
            xmm,
            mxcsr,
            mm,
        };
        Ok(())
    }
}
