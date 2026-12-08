//! `emu-mem` — memória do guest.
//!
//! Reserva 4 GB do espaço de endereços do guest com `mmap(MAP_NORESERVE)` e
//! mantém `endereço_host = base + endereço_guest`. As leituras/escritas são
//! `read_unaligned`/`write_unaligned`, sem checagem de limites no caminho
//! quente (o `unsafe` fica confinado aqui e é comentado com `// SAFETY:`).

#![deny(unsafe_op_in_unsafe_fn)]

pub mod paging;

use emu_api::memory::{perms, GuestMemory};
use emu_api::{Address, EmuError, EmuResult};

/// Tamanho do espaço de endereços do guest: 4 GB.
pub const GUEST_ADDRESS_SPACE: usize = 1 << 32;

/// Memória do guest mapeada diretamente no host.
pub struct GuestArena {
    base: *mut u8,
    /// Bitmap de páginas (4 KiB) para `is_mapped` e permissões.
    pages: Vec<u8>,
    /// Contador de escrita por página (`u32`), usado pelo JIT para saber se o
    /// código de um bloco pode ter sido modificado desde a compilação. Uma
    /// escrita em qualquer byte da página incrementa o contador.
    write_epoch: Vec<u32>,
    len: usize,
}

// O ponteiro aponta para memória própria; o acesso concorrente é serializado
// pelo `&mut self` da API pública.
unsafe impl Send for GuestArena {}

impl GuestArena {
    /// Reserva o espaço de endereços do guest (sem commitar tudo).
    pub fn reserve() -> EmuResult<Self> {
        let len = GUEST_ADDRESS_SPACE;
        // SAFETY: mmap com MAP_NORESERVE só reserva o espaço de endereços;
        // PROT_NONE evita commit de páginas físicas.
        let base = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
                -1,
                0,
            )
        };
        if base == libc::MAP_FAILED {
            return Err(EmuError::MemoryFault {
                address: 0,
                kind: emu_api::MemAccess::Read,
            });
        }
        let pages = vec![0u8; len / 4096];
        let write_epoch = vec![0u32; len / 4096];
        Ok(Self {
            base: base as *mut u8,
            pages,
            write_epoch,
            len,
        })
    }

    /// Endereço-base do mapeamento (para o JIT/memória executável).
    pub fn base(&self) -> usize {
        self.base as usize
    }

    /// Converte um endereço do guest num ponteiro do host.
    #[inline]
    fn host(&self, addr: Address) -> *mut u8 {
        self.base.wrapping_add(addr as usize)
    }

    /// Como `is_mapped`, mas exige permissão de escrita (bit 1) em toda a faixa.
    pub fn is_writable(&self, addr: Address, len: usize) -> bool {
        if len == 0 {
            return true;
        }
        let end = addr as usize + len;
        if end < addr as usize || end > self.len {
            return false;
        }
        let start_page = addr as usize / 4096;
        let end_page = end.div_ceil(4096);
        if end_page > self.pages.len() {
            return false;
        }
        self.pages[start_page..end_page]
            .iter()
            .all(|p| p & 0x80 != 0 && p & 0x02 != 0)
    }

    /// Marca um intervalo como mapeado e o torna acessível (PROT_READ|WRITE).
    pub fn map_region(&mut self, addr: Address, len: usize, permission: u32) -> EmuResult<()> {
        if addr as usize + len > self.len {
            return Err(EmuError::Internal("região fora do espaço de 4 GB".into()));
        }
        let mut prot = libc::PROT_NONE;
        if permission & perms::READ != 0 {
            prot |= libc::PROT_READ;
        }
        if permission & perms::WRITE != 0 {
            prot |= libc::PROT_WRITE;
        }
        if permission & perms::EXEC != 0 {
            prot |= libc::PROT_EXEC;
        }
        // SAFETY: o intervalo é subconjunto da reserva de 4 GB.
        let rc = unsafe {
            libc::mprotect(
                self.base.wrapping_add(addr as usize) as *mut libc::c_void,
                len,
                prot,
            )
        };
        if rc != 0 {
            return Err(EmuError::Internal("mprotect falhou".into()));
        }
        self.set_map_bits(addr, len, (permission != 0) as u8);
        self.set_perm_bits(addr, len, permission);
        Ok(())
    }

    fn set_map_bits(&mut self, addr: Address, len: usize, v: u8) {
        let start = addr as usize / 4096;
        let end = (addr as usize + len).div_ceil(4096);
        let len = self.pages.len();
        for p in &mut self.pages[start..end.min(len)] {
            *p = if v == 0 { *p & !0x80 } else { *p | 0x80 };
        }
    }

    fn set_perm_bits(&mut self, addr: Address, len: usize, permission: u32) {
        let start = addr as usize / 4096;
        let end = (addr as usize + len).div_ceil(4096);
        let len = self.pages.len();
        for p in &mut self.pages[start..end.min(len)] {
            *p = (*p & 0x80) | ((permission & 0x7) as u8);
        }
    }

    /// `unsafe`: leitura sem checagem, usada pelo interpretador em caminho quente.
    ///
    /// # Safety
    /// O chamador garante que `addr..addr+4` está mapeado e acessível para leitura.
    #[inline]
    pub unsafe fn read_u32_unchecked(&self, addr: Address) -> u32 {
        // SAFETY: garantido pelo chamador.
        unsafe { std::ptr::read_unaligned(self.host(addr) as *const u32) }
    }

    /// `unsafe`: escrita sem checagem, usada pelo interpretador em caminho quente.
    ///
    /// # Safety
    /// O chamador garante que `addr..addr+4` está mapeado e acessível para escrita.
    #[inline]
    pub unsafe fn write_u32_unchecked(&mut self, addr: Address, v: u32) {
        // SAFETY: garantido pelo chamador.
        unsafe { std::ptr::write_unaligned(self.host(addr) as *mut u32, v) }
        let p = addr as usize / 4096;
        if let Some(e) = self.write_epoch.get_mut(p) {
            *e = e.wrapping_add(1);
        }
    }

    /// Contador de escrita da página que contém `addr`. Muda a cada escrita na
    /// página; o JIT guarda o valor na compilação e invalida o bloco se mudou.
    pub fn page_write_epoch(&self, addr: Address) -> u32 {
        self.write_epoch
            .get(addr as usize / 4096)
            .copied()
            .unwrap_or(0)
    }

    /// Ponteiro para a tabela de épocas de escrita por página + tamanho.
    /// O `Vec` nunca realoca depois de criado (o tamanho da arena é fixo),
    /// então o ponteiro é estável e o JIT pode lê-lo diretamente para
    /// validar blocos encadeados sem chamar de volta ao `Machine`.
    pub fn write_epoch_table(&self) -> (*const u32, usize) {
        (self.write_epoch.as_ptr(), self.write_epoch.len())
    }
}

impl GuestMemory for GuestArena {
    #[inline]
    fn read(&self, addr: Address, dst: &mut [u8]) -> EmuResult<()> {
        if !self.is_mapped(addr, dst.len()) {
            return Err(EmuError::MemoryFault {
                address: addr,
                kind: emu_api::MemAccess::Read,
            });
        }
        // SAFETY: verificado por is_mapped acima.
        unsafe {
            std::ptr::copy_nonoverlapping(
                self.host(addr) as *const u8,
                dst.as_mut_ptr(),
                dst.len(),
            );
        }
        Ok(())
    }

    #[inline]
    fn write(&mut self, addr: Address, src: &[u8]) -> EmuResult<()> {
        if !self.is_writable(addr, src.len()) {
            return Err(EmuError::MemoryFault {
                address: addr,
                kind: emu_api::MemAccess::Write,
            });
        }
        // SAFETY: verificado por is_writable acima.
        unsafe {
            std::ptr::copy_nonoverlapping(src.as_ptr(), self.host(addr), src.len());
        }
        // Marca as páginas tocadas: o JIT usa isto para invalidar blocos cujo
        // código-fonte pode ter mudado (auto-patch).
        let start = addr as usize / 4096;
        let end = (addr as usize + src.len()).div_ceil(4096);
        let we_len = self.write_epoch.len();
        for e in &mut self.write_epoch[start..end.min(we_len)] {
            *e = e.wrapping_add(1);
        }
        Ok(())
    }

    fn slice(&self, addr: Address, len: usize) -> EmuResult<&[u8]> {
        if !self.is_mapped(addr, len) {
            return Err(EmuError::MemoryFault {
                address: addr,
                kind: emu_api::MemAccess::Read,
            });
        }
        // SAFETY: verificado acima; o tempo de vida é amarrado a `&self`.
        Ok(unsafe { std::slice::from_raw_parts(self.host(addr), len) })
    }

    fn slice_mut(&mut self, addr: Address, len: usize) -> EmuResult<&mut [u8]> {
        if !self.is_writable(addr, len) {
            return Err(EmuError::MemoryFault {
                address: addr,
                kind: emu_api::MemAccess::Write,
            });
        }
        // SAFETY: verificado acima; o tempo de vida é amarrado a `&mut self`.
        Ok(unsafe { std::slice::from_raw_parts_mut(self.host(addr), len) })
    }

    fn is_mapped(&self, addr: Address, len: usize) -> bool {
        if len == 0 {
            return true;
        }
        let end = addr as usize + len;
        // Detecta overflow (endereço além do espaço de 4 GB).
        if end < addr as usize || end > self.len {
            return false;
        }
        let start_page = addr as usize / 4096;
        let end_page = end.div_ceil(4096);
        if end_page > self.pages.len() {
            return false;
        }
        self.pages[start_page..end_page]
            .iter()
            .all(|p| p & 0x80 != 0)
    }
}

impl Drop for GuestArena {
    fn drop(&mut self) {
        // SAFETY: desfaz exatamente o mmap feito em `reserve`.
        unsafe {
            libc::munmap(self.base as *mut libc::c_void, self.len);
        }
    }
}
