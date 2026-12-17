//! Loader PE: mapeia um PE no espaço do guest, aplica relocações e resolve
//! imports para thunks HLE.
//!
//! Usa um mapa de endereços simbólico: o loader trabalha com um vetor de bytes
//! do "imagem" e devolve o `image_base`; a cópia para o guest é feita pelo
//! [`crate::PeImage::write_to`].

use crate::parse::{parse, ImportRef, PeFile};
use emu_api::{Address, EmuError, EmuResult};

/// Imagem PE já mapeada num buffer linear (ainda não copiada ao guest).
#[derive(Debug, Clone)]
pub struct PeImage {
    pub base: Address,
    pub entry_point: Address,
    pub size_of_image: u32,
    pub data: Vec<u8>,
    /// Relocações de 32 bits: offsets (absolutos na imagem) a ajustar.
    pub relocs: Vec<(u32, u16)>,
    /// Seções, para o loader aplicar permissões.
    pub sections: Vec<(Address, u32, u32)>,
}

/// Resultado do carregamento.
#[derive(Debug, Clone)]
pub struct LoadedImage {
    pub base: Address,
    pub entry_point: Address,
    pub size_of_image: u32,
    /// Endereço-base preferido do PE (para checar relocação).
    pub original_base: Address,
}

/// Carrega imagens PE.
pub struct PeLoader {
    /// Próxima base livre sugerida.
    pub fallback_base: Address,
}

impl Default for PeLoader {
    fn default() -> Self {
        Self::new()
    }
}

impl PeLoader {
    pub fn new() -> Self {
        Self {
            fallback_base: 0x1000_0000,
        }
    }

    /// Mapeia o PE num buffer linear aplicando relocações.
    ///
    /// `load_base` = onde a imagem será de fato carregada. Se diferente do
    /// `image_base` preferido, as relocações são aplicadas.
    pub fn map(&self, pe: &PeFile, load_base: Address) -> EmuResult<PeImage> {
        // ACHADO-041: `size_of_image` é dado não confiável e alimenta
        // um `vec![0; size]` — um PE malformado com 4 GiB declarados
        // abortava por OOM. Teto generoso (os jogos da era têm dezenas
        // de MiB; o espaço guest útil fica bem abaixo disso).
        const MAX_IMAGE_SIZE: u32 = 512 * 1024 * 1024;
        if pe.size_of_image > MAX_IMAGE_SIZE {
            return Err(EmuError::Pe(format!(
                "size_of_image implausível: {} bytes",
                pe.size_of_image
            )));
        }
        let size = pe.size_of_image.max(1) as usize;
        let mut data = vec![0u8; size];

        // Cabeçalhos. ACHADO-041: `size_of_headers` maior que o arquivo
        // é truncamento explícito (erro), não clamp silencioso nem
        // fatia sem bounds (antes `pe.bytes[..headers]` panicava).
        if pe.size_of_headers as usize > pe.bytes.len() {
            return Err(EmuError::Pe(
                "size_of_headers maior que o arquivo (truncado)".into(),
            ));
        }
        let headers = pe.size_of_headers.min(size as u32) as usize;
        data[..headers].copy_from_slice(&pe.bytes[..headers]);

        // Seções.
        for s in &pe.sections {
            let dst = s.virtual_address as usize;
            let src = s.raw_offset as usize;
            let n = s.raw_size.min(s.virtual_size.max(s.raw_size)) as usize;
            if dst + n <= data.len() && src + n <= pe.bytes.len() {
                data[dst..dst + n].copy_from_slice(&pe.bytes[src..src + n]);
            }
        }

        // Relocações.
        let mut relocs = Vec::new();
        if load_base != pe.image_base && pe.has_relocations {
            let delta = load_base.wrapping_sub(pe.image_base);
            let mut off = pe
                .rva_to_offset(reloc_dir_rva(pe)?)
                .ok_or_else(|| EmuError::Pe("diretório de relocação inválido".into()))?
                as usize;
            let end = off + pe.relocation_size as usize;
            while off + 8 <= end && off + 8 <= pe.bytes.len() {
                let page_rva = read_u32(&pe.bytes, off)?;
                let block_size = read_u32(&pe.bytes, off + 4)? as usize;
                if block_size < 8 {
                    break;
                }
                let n_entries = (block_size - 8) / 2;
                for i in 0..n_entries {
                    let entry = read_u16(&pe.bytes, off + 8 + i * 2)?;
                    let typ = entry >> 12;
                    let ofs = entry & 0xFFF;
                    let target = page_rva + ofs as u32;
                    if typ == 3 {
                        relocs.push((target, 0));
                    }
                }
                off += block_size;
            }
            for (rva, _) in &relocs {
                let o = *rva as usize;
                if o + 4 <= data.len() {
                    let v = read_u32(&data, o)?;
                    let nv = v.wrapping_add(delta);
                    data[o..o + 4].copy_from_slice(&nv.to_le_bytes());
                }
            }
        }

        // Ajusta o cabeçalho para o novo image_base (o guest lê daqui).
        // ACHADO-041: `e_lfanew` malformado apontando além da imagem
        // panicava na fatia — agora é erro tipado.
        let e_lfanew = read_u32(&data, 0x3c)? as usize;
        let opt = e_lfanew + 24;
        let image_base_field = data
            .get_mut(opt + 28..opt + 32)
            .ok_or_else(|| EmuError::Pe("e_lfanew fora da imagem".into()))?;
        image_base_field.copy_from_slice(&load_base.to_le_bytes());

        let sections = pe
            .sections
            .iter()
            .map(|s| {
                let mut perm = 0u32;
                if s.is_readable() {
                    perm |= emu_api::memory::perms::READ;
                }
                if s.is_writable() {
                    perm |= emu_api::memory::perms::WRITE;
                }
                if s.is_executable() {
                    perm |= emu_api::memory::perms::EXEC;
                }
                (s.virtual_address, s.raw_size.max(s.virtual_size), perm)
            })
            .collect();

        Ok(PeImage {
            base: load_base,
            entry_point: load_base.wrapping_add(pe.entry_point),
            size_of_image: pe.size_of_image,
            data,
            relocs,
            sections,
        })
    }

    /// Compatibilidade com a interface antiga.
    pub fn load(&mut self, pe: &PeFile) -> EmuResult<LoadedImage> {
        let img = self.map(pe, pe.image_base)?;
        Ok(LoadedImage {
            base: img.base,
            entry_point: img.entry_point,
            size_of_image: img.size_of_image,
            original_base: pe.image_base,
        })
    }

    /// Lista os imports resolvidos de um PE (DLL, nome).
    pub fn imports(&self, pe: &PeFile) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for dll in &pe.imports {
            for f in &dll.functions {
                let name = match f {
                    ImportRef::Name(n) => n.clone(),
                    ImportRef::Ordinal(o) => format!("ord#{o}"),
                };
                out.push((dll.dll.clone(), name));
            }
        }
        out
    }
}

fn reloc_dir_rva(pe: &PeFile) -> EmuResult<u32> {
    // Diretório 5 (basereloc) fica em optional+96+5*8.
    let e_lfanew = read_u32(&pe.bytes, 0x3c)? as usize;
    let optional = e_lfanew + 24;
    read_u32(&pe.bytes, optional + 96 + 5 * 8)
}

fn read_u16(d: &[u8], o: usize) -> EmuResult<u16> {
    d.get(o..o + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or(EmuError::Pe("leitura fora dos limites".into()))
}

fn read_u32(d: &[u8], o: usize) -> EmuResult<u32> {
    d.get(o..o + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or(EmuError::Pe("leitura fora dos limites".into()))
}

/// Conveniência: faz o parse e o map num passo.
pub fn load_bytes(bytes: &[u8], load_base: Address) -> EmuResult<(PeFile, PeImage)> {
    let pe = parse(bytes).map_err(|e| EmuError::Pe(e.to_string()))?;
    let img = PeLoader::new().map(&pe, load_base)?;
    Ok((pe, img))
}
