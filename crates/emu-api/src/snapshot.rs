//! Contrato de savestate.

use crate::EmuResult;

/// Implementado por **todo** componente com estado relevante para o jogo.
///
/// A serialização é feita por um `Serializer` simples (implementado em
/// `emu-state`) para manter este crate livre de dependências.
pub trait Snapshot {
    /// Versão do formato; muda quando o layout do estado muda.
    fn snapshot_version(&self) -> u32;

    /// Grava o estado no `writer`.
    fn save(&self, w: &mut dyn SnapshotWriter) -> EmuResult<()>;

    /// Restaura o estado a partir do `reader`.
    fn load(&mut self, r: &mut dyn SnapshotReader) -> EmuResult<()>;
}

/// Escrita de estado (inteiros little-endian e bytes).
pub trait SnapshotWriter {
    fn write_u8(&mut self, v: u8) -> EmuResult<()>;
    fn write_u16(&mut self, v: u16) -> EmuResult<()>;
    fn write_u32(&mut self, v: u32) -> EmuResult<()>;
    fn write_u64(&mut self, v: u64) -> EmuResult<()>;
    fn write_bytes(&mut self, v: &[u8]) -> EmuResult<()>;
}

/// Leitura de estado.
pub trait SnapshotReader {
    fn read_u8(&mut self) -> EmuResult<u8>;
    fn read_u16(&mut self) -> EmuResult<u16>;
    fn read_u32(&mut self) -> EmuResult<u32>;
    fn read_u64(&mut self) -> EmuResult<u64>;
    fn read_bytes(&mut self, len: usize) -> EmuResult<Vec<u8>>;
    /// Avança `len` bytes sem materializar (pré-validação de payload
    /// grande, ex.: páginas da arena no savestate transacional).
    fn skip_bytes(&mut self, len: usize) -> EmuResult<()> {
        self.read_bytes(len).map(|_| ())
    }
}
