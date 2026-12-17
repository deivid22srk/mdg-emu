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
        // Bump das DUAS páginas se cruza a fronteira de 4 KiB
        // (ACHADO-012: antes só a primeira) — sem bumpar a mesma
        // página duas vezes quando não cruza (rodada 2).
        let p0 = addr as usize / 4096;
        let p1 = addr.wrapping_add(3) as usize / 4096;
        if let Some(e) = self.write_epoch.get_mut(p0) {
            *e = e.wrapping_add(1);
        }
        if p1 != p0 {
            if let Some(e) = self.write_epoch.get_mut(p1) {
                *e = e.wrapping_add(1);
            }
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

    /// Lista as páginas (índices de 4 KiB) atualmente mapeadas, legíveis E
    /// graváveis. Só essas entram no snapshot noskip, pelos dois lados:
    /// - sem READ o emulador não consegue ler a página (o acesso falha
    ///   no host), então nenhum bloco pode observar o conteúdo dela;
    /// - sem WRITE a página não pode mudar durante um bloco (um store do
    ///   guest falharia do mesmo jeito no JIT e no interpretador), então
    ///   não há o que restaurar — e tentar escrever nela no restore dá
    ///   SIGSEGV (foi o crash no `.text` R-X em 0x401000).
    /// Páginas R-X (código) e R-only ficam fora com segurança.
    pub fn mapped_page_list(&self) -> Vec<u32> {
        self.pages
            .iter()
            .enumerate()
            .filter(|(_, p)| **p & 0x83 == 0x83)
            .map(|(i, _)| i as u32)
            .collect()
    }

    /// Quantas páginas mapeadas ficam fora do snapshot (diagnóstico noskip).
    pub fn nonsnapshot_mapped_pages(&self) -> usize {
        self.pages
            .iter()
            .filter(|p| **p & 0x80 != 0 && **p & 0x03 != 0x03)
            .count()
    }

    /// Quantos bytes estão mapeados no momento.
    pub fn mapped_bytes(&self) -> usize {
        self.pages.iter().filter(|p| **p & 0x80 != 0).count() * 4096
    }

    /// Hash FNV-1a (64 bits) do conteúdo de uma página mapeada.
    /// Usado pelo `EMU_STATE_HASH` (bisseção por hash de estado, rodada 4
    /// do JIT zero-interpretador): compara a memória do guest entre runs
    /// do JIT e do interpretador para achar o primeiro intervalo em que
    /// os valores escritos divergem. Lê em palavras de 8 bytes; a página
    /// tem 4096 bytes (múltiplo de 8). O chamador garante que a página
    /// está mapeada e legível (só páginas de `mapped_page_list`).
    pub fn hash_page(&self, page: u32) -> u64 {
        // SAFETY: a página está mapeada e legível, então o intervalo de
        // 4096 bytes a partir de `base + page*4096` é legível.
        let ptr = unsafe { self.base.add(page as usize * 4096) as *const u64 };
        let mut h: u64 = 0xcbf29ce484222325;
        for i in 0..512 {
            // SAFETY: `i < 512`, dentro da página.
            let w = unsafe { std::ptr::read_unaligned(ptr.add(i)) };
            h ^= w;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    }

    /// Snapshot com escopo (pilha + TEB): tira a foto só das páginas que
    /// uma cadeia costuma tocar — a pilha ao redor de `esp` (128 KiB
    /// abaixo a 16 KiB acima, onde vivem os contadores/ponteiros locais
    /// que os loops incrementam) e as 2 páginas do TEB (`fs_base`, onde
    /// vive `fs:[0]`, a cabeça da cadeia SEH). É ~70× menor que o
    /// snapshot integral (36 páginas vs 2634 no boot) e elimina a classe
    /// dominante de falsos positivos do noskip-lite. Contadores globais
    /// e heap continuam fora — esses vão para a blocklist
    /// (`EMU_JIT_VERIFY_NOSKIP_SKIP`). Devolve as páginas fotografadas
    /// (só as mapeadas RW, mesma regra de `mapped_page_list`).
    pub fn snapshot_scoped(&self, esp: u32, fs_base: u32, buf: &mut Vec<u8>) -> Vec<u32> {
        let mut pages: Vec<u32> = Vec::with_capacity(40);
        let lo = esp.saturating_sub(0x20000) & !0xfff;
        let hi = esp.saturating_add(0x4000) & !0xfff;
        let mut a = lo;
        while a < hi {
            let pg = a >> 12;
            if (pg as usize) < self.pages.len() && self.pages[pg as usize] & 0x83 == 0x83 {
                pages.push(pg);
            }
            a = a.wrapping_add(0x1000);
        }
        for b in [fs_base, fs_base.wrapping_add(0x1000)] {
            let pg = b >> 12;
            if (pg as usize) < self.pages.len()
                && self.pages[pg as usize] & 0x83 == 0x83
                && !pages.contains(&pg)
            {
                pages.push(pg);
            }
        }
        self.snapshot_pages(&pages, buf);
        pages
    }

    /// Copia o conteúdo das páginas listadas para `buf` (redimensionado).
    /// Usado pelo `EMU_JIT_VERIFY_NOSKIP`: tira uma foto da memória do
    /// guest antes do JIT executar, para restaurá-la antes do replay do
    /// interpretador. Só é seguro copiar páginas mapeadas (bit 0x80).
    pub fn snapshot_pages(&self, pages: &[u32], buf: &mut Vec<u8>) {
        buf.resize(pages.len() * 4096, 0);
        for (i, p) in pages.iter().enumerate() {
            // SAFETY: a página está mapeada e é legível+gravável (ver
            // `mapped_page_list`), então o intervalo é legível; `buf`
            // tem o tamanho exato.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    self.base.add(*p as usize * 4096),
                    buf.as_mut_ptr().add(i * 4096),
                    4096,
                );
            }
        }
    }

    /// Restaura o conteúdo das páginas a partir de um snapshot feito por
    /// `snapshot_pages` (mesma lista, na mesma ordem).
    pub fn restore_pages(&mut self, pages: &[u32], buf: &[u8]) {
        debug_assert_eq!(buf.len(), pages.len() * 4096);
        for (i, p) in pages.iter().enumerate() {
            // SAFETY: a página está mapeada, então o intervalo é gravável;
            // `buf` tem o tamanho exato. Não toca `write_epoch` de
            // propósito: a restauração repõe o estado pré-bloco, não é
            // uma escrita do guest.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    buf.as_ptr().add(i * 4096),
                    self.base.add(*p as usize * 4096),
                    4096,
                );
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use emu_api::memory::perms;

    #[test]
    fn hash_page_detects_one_bit() {
        let mut arena = GuestArena::reserve().unwrap();
        arena
            .map_region(0x1000, 4096, perms::READ | perms::WRITE)
            .unwrap();
        arena.write(0x1000, &[0xAA; 4096]).unwrap();
        let h1 = arena.hash_page(1);
        assert_eq!(h1, arena.hash_page(1), "hash determinístico");
        arena.write(0x1000, &[0xAB]).unwrap();
        let h2 = arena.hash_page(1);
        assert_ne!(h1, h2, "1 bit muda o hash");
        arena.write(0x1000, &[0xAA]).unwrap();
        assert_eq!(h1, arena.hash_page(1), "voltou ao valor original");
    }

    #[test]
    fn write_u32_unchecked_bump_uma_vez_por_pagina() {
        // Rodada 2: sem cruzar fronteira, a época sobe 1 (não 2);
        // cruzando, as duas páginas sobem 1 cada.
        let mut arena = GuestArena::reserve().unwrap();
        arena
            .map_region(0x1000, 8192, perms::READ | perms::WRITE)
            .unwrap();
        let e0 = arena.page_write_epoch(0x1000);
        // SAFETY: região mapeada acima.
        unsafe { arena.write_u32_unchecked(0x1000, 0x1122_3344) };
        assert_eq!(arena.page_write_epoch(0x1000), e0 + 1);
        let (a, b) = (arena.page_write_epoch(0x1FFC), arena.page_write_epoch(0x2000));
        // SAFETY: 0x1FFE..0x2002 dentro da região mapeada.
        unsafe { arena.write_u32_unchecked(0x1FFE, 0x5566_7788) };
        assert_eq!(arena.page_write_epoch(0x1FFC), a + 1);
        assert_eq!(arena.page_write_epoch(0x2000), b + 1);
    }

    #[test]
    fn snapshot_restore_roundtrip() {
        let mut arena = GuestArena::reserve().unwrap();
        arena
            .map_region(0x1000, 8192, perms::READ | perms::WRITE)
            .unwrap();
        arena.write(0x1000, &[1, 2, 3, 4]).unwrap();
        arena.write(0x2000, &[9, 9, 9]).unwrap();
        let pages = arena.mapped_page_list();
        assert_eq!(pages, vec![1, 2]);
        assert_eq!(arena.mapped_bytes(), 8192);
        let mut buf = Vec::new();
        arena.snapshot_pages(&pages, &mut buf);
        // Muta tudo e restaura: tem que voltar ao estado do snapshot.
        arena.write(0x1000, &[0, 0, 0, 0]).unwrap();
        arena.write(0x2000, &[0, 0, 0]).unwrap();
        arena.restore_pages(&pages, &buf);
        let mut out = [0u8; 4];
        arena.read(0x1000, &mut out).unwrap();
        assert_eq!(out, [1, 2, 3, 4]);
        let mut out3 = [0u8; 3];
        arena.read(0x2000, &mut out3).unwrap();
        assert_eq!(out3, [9, 9, 9]);
    }

    /// Writer/reader mínimos p/ o snapshot da arena.
    struct VecWriter(Vec<u8>);
    impl emu_api::snapshot::SnapshotWriter for VecWriter {
        fn write_u8(&mut self, v: u8) -> EmuResult<()> {
            self.0.push(v);
            Ok(())
        }
        fn write_u16(&mut self, v: u16) -> EmuResult<()> {
            self.0.extend_from_slice(&v.to_le_bytes());
            Ok(())
        }
        fn write_u32(&mut self, v: u32) -> EmuResult<()> {
            self.0.extend_from_slice(&v.to_le_bytes());
            Ok(())
        }
        fn write_u64(&mut self, v: u64) -> EmuResult<()> {
            self.0.extend_from_slice(&v.to_le_bytes());
            Ok(())
        }
        fn write_bytes(&mut self, v: &[u8]) -> EmuResult<()> {
            self.0.extend_from_slice(v);
            Ok(())
        }
    }
    struct SliceReader<'a> {
        data: &'a [u8],
        pos: usize,
    }
    impl emu_api::snapshot::SnapshotReader for SliceReader<'_> {
        fn read_u8(&mut self) -> EmuResult<u8> {
            let v = *self
                .data
                .get(self.pos)
                .ok_or_else(|| EmuError::Io("truncado".into()))?;
            self.pos += 1;
            Ok(v)
        }
        fn read_u16(&mut self) -> EmuResult<u16> {
            Ok(u16::from_le_bytes(self.read_bytes(2)?.try_into().unwrap()))
        }
        fn read_u32(&mut self) -> EmuResult<u32> {
            Ok(u32::from_le_bytes(self.read_bytes(4)?.try_into().unwrap()))
        }
        fn read_u64(&mut self) -> EmuResult<u64> {
            Ok(u64::from_le_bytes(self.read_bytes(8)?.try_into().unwrap()))
        }
        fn read_bytes(&mut self, len: usize) -> EmuResult<Vec<u8>> {
            let end = self.pos + len;
            let v = self
                .data
                .get(self.pos..end)
                .ok_or_else(|| EmuError::Io("truncado".into()))?
                .to_vec();
            self.pos = end;
            Ok(v)
        }
    }

    #[test]
    fn snapshot_pagina_sem_read_zera_no_load() {
        use emu_api::snapshot::Snapshot;
        let mut arena = GuestArena::reserve().unwrap();
        arena
            .map_region(0x1000, 4096, perms::READ | perms::WRITE)
            .unwrap();
        arena.write(0x1000, &[0xAB; 4096]).unwrap();
        // Sem READ o save grava só o mapa (tipo 2).
        arena.map_region(0x1000, 4096, perms::WRITE).unwrap();
        let mut w = VecWriter(Vec::new());
        arena.save(&mut w).unwrap();
        // Trajetória descartada suja a página.
        arena
            .map_region(0x1000, 4096, perms::READ | perms::WRITE)
            .unwrap();
        arena.write(0x1000, &[0xCD; 4096]).unwrap();
        // Pré-validação aceita o payload bom e recusa kind inválido.
        let mut r = SliceReader { data: &w.0, pos: 0 };
        GuestArena::validate_snapshot(&mut r).unwrap();
        assert_eq!(r.pos, w.0.len());
        let mut bad = w.0.clone();
        bad[13] = 9; // kind da 1ª página
        let mut r = SliceReader { data: &bad, pos: 0 };
        assert!(GuestArena::validate_snapshot(&mut r).is_err());
        // Load: página volta sem READ e ZERADA (não com 0xCD).
        let mut r = SliceReader { data: &w.0, pos: 0 };
        arena.load(&mut r).unwrap();
        arena.map_region(0x1000, 4096, perms::READ).unwrap();
        let mut out = [0xFFu8; 4096];
        arena.read(0x1000, &mut out).unwrap();
        assert!(out.iter().all(|b| *b == 0), "página sem READ zerada");
    }
}

/// Savestate (ACHADO-045): páginas mapeadas esparsas — nunca a arena
/// de 4 GB inteira. Por página: índice, permissões, época de escrita
/// (o JIT valida blocos por ela; restaurá-la evita invalidação em
/// massa e mantém a semântica SMC) e conteúdo, com elisão de página
/// zerada. Página mapeada sem READ (só EXEC/WRITE) grava só o mapa:
/// o conteúdo não é legível pelo host — na prática as páginas de
/// código são R-X e entram com conteúdo.

/// Uma página decodificada do snapshot da arena.
struct SnapshotPage {
    idx: u32,
    perm: u8,
    epoch: u32,
    /// `None` = página sem READ no save (conteúdo não gravado;
    /// o load zera a página).
    content: Option<Vec<u8>>,
}

/// Decodifica/valida o payload da arena sem tocar em nenhuma arena.
/// Com `keep_content=false` só valida a estrutura (contagem, ordem,
/// permissões, tipos, limites) pulando os bytes de conteúdo — é a
/// pré-validação transacional do savestate: payload adulterado com
/// CRC recalculado falha aqui, antes de qualquer apply.
fn parse_snapshot_pages(
    r: &mut dyn emu_api::snapshot::SnapshotReader,
    max_pages: usize,
    keep_content: bool,
) -> EmuResult<Vec<SnapshotPage>> {
    let count = r.read_u32()?;
    if count as usize > max_pages {
        return Err(EmuError::Io(format!("savestate: páginas demais: {count}")));
    }
    let mut pages = Vec::with_capacity(if keep_content { count as usize } else { 0 });
    let mut prev: Option<u32> = None;
    for _ in 0..count {
        let idx = r.read_u32()?;
        let perm = r.read_u8()?;
        let epoch = r.read_u32()?;
        let kind = r.read_u8()?;
        if idx as usize >= max_pages || perm > 0x07 || perm == 0 {
            return Err(EmuError::Io(format!(
                "savestate: página inválida idx={idx} perm={perm}"
            )));
        }
        if prev.is_some_and(|p| idx <= p) {
            return Err(EmuError::Io(
                "savestate: páginas fora de ordem/duplicadas".into(),
            ));
        }
        prev = Some(idx);
        // Tipo 2 (sem conteúdo) só é legítimo sem READ; com READ o
        // save sempre grava 0/1 — aceitar 2 com READ esconderia
        // conteúdo adulterado atrás de uma página zerada.
        if kind == 2 && perm & (perms::READ as u8) != 0 {
            return Err(EmuError::Io(format!(
                "savestate: página {idx} com READ sem conteúdo"
            )));
        }
        let content = match kind {
            0 => keep_content.then(|| vec![0u8; 4096]),
            1 => {
                if keep_content {
                    Some(r.read_bytes(4096)?)
                } else {
                    r.skip_bytes(4096)?;
                    None
                }
            }
            2 => None,
            k => {
                return Err(EmuError::Io(format!(
                    "savestate: tipo de página inválido: {k}"
                )))
            }
        };
        if keep_content {
            pages.push(SnapshotPage {
                idx,
                perm,
                epoch,
                content,
            });
        }
    }
    Ok(pages)
}

impl GuestArena {
    /// Pré-valida o payload da arena (savestate transacional): mesma
    /// decodificação do `load`, sem aplicar e sem copiar conteúdo.
    /// O chamador ainda exige consumo exato (`finish`).
    pub fn validate_snapshot(r: &mut dyn emu_api::snapshot::SnapshotReader) -> EmuResult<()> {
        parse_snapshot_pages(r, GUEST_ADDRESS_SPACE / 4096, false)?;
        Ok(())
    }
}

impl emu_api::snapshot::Snapshot for GuestArena {
    fn snapshot_version(&self) -> u32 {
        1
    }

    fn save(
        &self,
        w: &mut dyn emu_api::snapshot::SnapshotWriter,
    ) -> EmuResult<()> {
        let mapped: Vec<(u32, u8)> = self
            .pages
            .iter()
            .enumerate()
            .filter(|(_, p)| **p & 0x80 != 0)
            .map(|(i, p)| (i as u32, *p & 0x07))
            .collect();
        w.write_u32(mapped.len() as u32)?;
        for (idx, perm) in mapped {
            w.write_u32(idx)?;
            w.write_u8(perm)?;
            w.write_u32(self.write_epoch[idx as usize])?;
            if perm & (perms::READ as u8) == 0 {
                w.write_u8(2)?; // sem conteúdo legível
                continue;
            }
            // SAFETY: página mapeada e legível (bit READ).
            let page = unsafe {
                std::slice::from_raw_parts(self.base.add(idx as usize * 4096), 4096)
            };
            if page.iter().all(|b| *b == 0) {
                w.write_u8(0)?; // zerada (elisão)
            } else {
                w.write_u8(1)?;
                w.write_bytes(page)?;
            }
        }
        Ok(())
    }

    fn load(
        &mut self,
        r: &mut dyn emu_api::snapshot::SnapshotReader,
    ) -> EmuResult<()> {
        // Decodifica e valida tudo antes de tocar na arena viva.
        let pages = parse_snapshot_pages(r, self.pages.len(), true)?;

        // Desmapeia tudo o que está mapeado hoje (coalescido em faixas
        // contíguas p/ não fazer um mprotect por página).
        let mut i = 0usize;
        while i < self.pages.len() {
            if self.pages[i] & 0x80 == 0 {
                i += 1;
                continue;
            }
            let start = i;
            while i < self.pages.len() && self.pages[i] & 0x80 != 0 {
                i += 1;
            }
            // SAFETY: faixa dentro da reserva de 4 GB.
            unsafe {
                libc::mprotect(
                    self.base.add(start * 4096) as *mut libc::c_void,
                    (i - start) * 4096,
                    libc::PROT_NONE,
                );
            }
        }
        for p in &mut self.pages {
            *p = 0;
        }
        for e in &mut self.write_epoch {
            *e = 0;
        }

        // Mapeia as páginas do snapshot (coalescendo faixas contíguas
        // de mesma permissão), escreve o conteúdo e restaura épocas.
        let mut j = 0usize;
        while j < pages.len() {
            let start = pages[j].idx;
            let perm = pages[j].perm;
            let mut n = 1usize;
            while j + n < pages.len()
                && pages[j + n].idx == start + n as u32
                && pages[j + n].perm == perm
            {
                n += 1;
            }
            // Mapeia RW primeiro (conteúdo pode ir p/ página R-X), e
            // só depois aplica a permissão final da faixa.
            self.map_region(
                start * 4096,
                n * 4096,
                perms::READ | perms::WRITE,
            )?;
            for page in &pages[j..j + n] {
                // SAFETY: faixa recém-mapeada RW acima.
                unsafe {
                    let dst = self.base.add(page.idx as usize * 4096);
                    match &page.content {
                        Some(content) => {
                            std::ptr::copy_nonoverlapping(content.as_ptr(), dst, 4096);
                        }
                        // Página sem READ no save (conteúdo não
                        // gravado): zera — sem isto os bytes da
                        // trajetória descartada sobreviviam no load
                        // e vazavam p/ o guest se a permissão
                        // mudasse depois (Fase 5, rodada 2).
                        None => std::ptr::write_bytes(dst, 0, 4096),
                    }
                }
                self.write_epoch[page.idx as usize] = page.epoch;
            }
            if perm as u32 != perms::READ | perms::WRITE {
                self.map_region(start * 4096, n * 4096, perm as u32)?;
            }
            j += n;
        }
        Ok(())
    }
}
