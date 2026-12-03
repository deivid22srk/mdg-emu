//! Contrato de memória do guest.
//!
//! A memória do guest é uma reserva contígua de 4 GB (espaço de endereços de
//! 32 bits) com o mapeamento `endereço_host = base + endereço_guest`. Todas as
//! leituras/escritas passam por este trait; a implementação (`emu-mem`) é o
//! único lugar onde a aritmética de ponteiros acontece (módulo `unsafe`).

use crate::{Address, EmuResult};

/// Direitos de acesso de uma região.
pub mod perms {
    pub const READ: u32 = 1 << 0;
    pub const WRITE: u32 = 1 << 1;
    pub const EXEC: u32 = 1 << 2;
}

/// Memória do guest, vista pelos demais crates.
pub trait GuestMemory {
    /// Lê `len` bytes a partir de `addr`.
    fn read(&self, addr: Address, dst: &mut [u8]) -> EmuResult<()>;

    /// Escreve `len` bytes a partir de `addr`.
    fn write(&mut self, addr: Address, src: &[u8]) -> EmuResult<()>;

    /// Fatia imutável da memória do guest.
    fn slice(&self, addr: Address, len: usize) -> EmuResult<&[u8]>;

    /// Fatia mutável da memória do guest.
    fn slice_mut(&mut self, addr: Address, len: usize) -> EmuResult<&mut [u8]>;

    /// Lê um `u8`.
    fn read_u8(&self, addr: Address) -> EmuResult<u8> {
        let mut b = [0u8; 1];
        self.read(addr, &mut b)?;
        Ok(b[0])
    }

    /// Lê um `u16` little-endian.
    fn read_u16(&self, addr: Address) -> EmuResult<u16> {
        let mut b = [0u8; 2];
        self.read(addr, &mut b)?;
        Ok(u16::from_le_bytes(b))
    }

    /// Lê um `u32` little-endian.
    fn read_u32(&self, addr: Address) -> EmuResult<u32> {
        let mut b = [0u8; 4];
        self.read(addr, &mut b)?;
        Ok(u32::from_le_bytes(b))
    }

    /// Escreve um `u8`.
    fn write_u8(&mut self, addr: Address, v: u8) -> EmuResult<()> {
        self.write(addr, &[v])
    }

    /// Escreve um `u16` little-endian.
    fn write_u16(&mut self, addr: Address, v: u16) -> EmuResult<()> {
        self.write(addr, &v.to_le_bytes())
    }

    /// Escreve um `u32` little-endian.
    fn write_u32(&mut self, addr: Address, v: u32) -> EmuResult<()> {
        self.write(addr, &v.to_le_bytes())
    }

    /// Lê uma string C (terminada em NUL), com limite de tamanho.
    fn read_cstr(&self, addr: Address, max: usize) -> EmuResult<Vec<u8>> {
        let mut out = Vec::new();
        let mut cur = addr;
        while out.len() < max {
            let b = self.read_u8(cur)?;
            if b == 0 {
                break;
            }
            out.push(b);
            cur = cur.wrapping_add(1);
        }
        Ok(out)
    }

    /// Informa se `addr..addr+len` está toda mapeada.
    fn is_mapped(&self, addr: Address, len: usize) -> bool;
}
