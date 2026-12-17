//! Parser de PE32 (image). Lê cabeçalhos, seções e tabelas de imports/exports.
//!
//! Só leitura e sem dependências: trabalha sobre um `Vec<u8>` em memória.

use crate::PeFormat;

/// Uma seção do PE.
#[derive(Debug, Clone)]
pub struct Section {
    pub name: String,
    pub virtual_address: u32,
    pub virtual_size: u32,
    pub raw_offset: u32,
    pub raw_size: u32,
    pub characteristics: u32,
}

impl Section {
    /// `true` se a seção contém código executável.
    pub fn is_executable(&self) -> bool {
        self.characteristics & 0x2000_0000 != 0
    }

    /// `true` se a seção é gravável.
    pub fn is_writable(&self) -> bool {
        self.characteristics & 0x8000_0000 != 0
    }

    /// `true` se a seção pode ser lida.
    pub fn is_readable(&self) -> bool {
        self.characteristics & 0x4000_0000 != 0
    }
}

/// Uma importação: ou por nome, ou por ordinal.
#[derive(Debug, Clone)]
pub enum ImportRef {
    Name(String),
    Ordinal(u16),
}

/// Importações de uma DLL.
#[derive(Debug, Clone)]
pub struct ImportDll {
    pub dll: String,
    pub functions: Vec<ImportRef>,
}

/// Diretório TLS do PE (`IMAGE_TLS_DIRECTORY32`, 24 bytes).
#[derive(Debug, Clone, Copy)]
pub struct TlsDir {
    /// VA do início dos dados crus do template.
    pub start_raw: u32,
    /// VA do fim dos dados crus do template.
    pub end_raw: u32,
    /// VA do dword que o loader preenche com o índice do slot.
    pub address_of_index: u32,
    /// VA do array de callbacks (terminado em 0).
    pub address_of_callbacks: u32,
    /// Bytes zerados após o template.
    pub zero_fill: u32,
}

/// PE carregado (só os metadados que interessam nesta fase).
#[derive(Debug, Clone)]
pub struct PeFile {
    pub format: PeFormat,
    pub machine: u16,
    pub image_base: u32,
    pub entry_point: u32,
    pub size_of_image: u32,
    pub size_of_headers: u32,
    pub checksum: u32,
    pub sections: Vec<Section>,
    pub imports: Vec<ImportDll>,
    /// Exportações: `(nome, RVA)`.
    pub exports: Vec<(String, u32)>,
    pub has_tls: bool,
    /// Diretório TLS (índice 9), se presente: faixas VA do template,
    /// endereço do índice, callbacks e zero-fill.
    pub tls_dir: Option<TlsDir>,
    pub has_relocations: bool,
    pub relocation_size: u32,
    /// Dados brutos do arquivo (para o loader no M3).
    pub bytes: Vec<u8>,
}

impl PeFile {
    /// Converte RVA → offset no arquivo.
    ///
    /// ACHADO-041: o offset resultante é validado contra o tamanho do
    /// arquivo — RVA dentro do span virtual da seção mas além do EOF
    /// (seção truncada, `raw_offset` mentiroso, cauda BSS) devolve
    /// `None`, e os chamadores já tratam `None` como erro tipado.
    /// Antes o offset inválido alimentava fatias sem bounds e um PE
    /// malformado panicava o loader em vez de falhar limpo.
    pub fn rva_to_offset(&self, rva: u32) -> Option<u32> {
        for s in &self.sections {
            let span = s.virtual_size.max(s.raw_size);
            if rva >= s.virtual_address && rva < s.virtual_address.saturating_add(span) {
                let off = s.raw_offset as u64 + (rva - s.virtual_address) as u64;
                return (off < self.bytes.len() as u64).then_some(off as u32);
            }
        }
        // Cabeçalhos.
        if rva < self.size_of_headers && (rva as usize) < self.bytes.len() {
            return Some(rva);
        }
        None
    }

    /// Lê uma string C terminada em NUL no arquivo.
    fn cstr_at(&self, offset: usize, max: usize) -> Option<String> {
        // ACHADO-041: `get` em vez de fatia direta — offset além do
        // EOF (derivado de RVA não confiável) é `None`, não panic.
        let tail = self.bytes.get(offset..)?;
        let end = tail.iter().take(max).position(|&b| b == 0)?;
        Some(String::from_utf8_lossy(&tail[..end]).into_owned())
    }
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    d.get(o..o + 2).map(|s| u16::from_le_bytes([s[0], s[1]]))
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Erro de parsing.
#[derive(Debug)]
pub enum PeError {
    NotMz,
    NotPe,
    Unsupported(String),
    Truncated,
}

impl std::fmt::Display for PeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PeError::NotMz => write!(f, "não é um arquivo MZ"),
            PeError::NotPe => write!(f, "assinatura PE ausente"),
            PeError::Unsupported(s) => write!(f, "não suportado: {s}"),
            PeError::Truncated => write!(f, "arquivo truncado"),
        }
    }
}

impl std::error::Error for PeError {}

/// Faz o parse de um PE a partir dos bytes do arquivo.
pub fn parse(data: &[u8]) -> Result<PeFile, PeError> {
    if data.len() < 0x40 || &data[0..2] != b"MZ" {
        return Err(PeError::NotMz);
    }
    let e_lfanew = u32_at(data, 0x3c).ok_or(PeError::Truncated)? as usize;
    if data.get(e_lfanew..e_lfanew + 4) != Some(b"PE\0\0") {
        return Err(PeError::NotPe);
    }
    let coff = e_lfanew + 4;
    let machine = u16_at(data, coff).ok_or(PeError::Truncated)?;
    let num_sections = u16_at(data, coff + 2).ok_or(PeError::Truncated)? as usize;
    let size_of_optional = u16_at(data, coff + 16).ok_or(PeError::Truncated)? as usize;
    let optional = coff + 20;

    let magic = u16_at(data, optional).ok_or(PeError::Truncated)?;
    let format = match magic {
        0x10b => PeFormat::Pe32,
        0x20b => PeFormat::Pe32Plus,
        m => return Err(PeError::Unsupported(format!("magic {m:#x}"))),
    };
    if format != PeFormat::Pe32 {
        return Err(PeError::Unsupported("apenas PE32 (32 bits)".into()));
    }

    let entry_point = u32_at(data, optional + 16).ok_or(PeError::Truncated)?;
    let image_base = u32_at(data, optional + 28).ok_or(PeError::Truncated)?;
    let size_of_image = u32_at(data, optional + 56).ok_or(PeError::Truncated)?;
    let size_of_headers = u32_at(data, optional + 60).ok_or(PeError::Truncated)?;
    let checksum = u32_at(data, optional + 64).ok_or(PeError::Truncated)?;
    // Número de data directories.
    let num_rva = u32_at(data, optional + 92).ok_or(PeError::Truncated)?;
    let data_dirs = optional + 96;

    let dir = |i: usize| -> (u32, u32) {
        if (i as u32) < num_rva {
            let o = data_dirs + i * 8;
            (
                u32_at(data, o).unwrap_or(0),
                u32_at(data, o + 4).unwrap_or(0),
            )
        } else {
            (0, 0)
        }
    };

    // Seções.
    let sec_off = optional + size_of_optional;
    let mut sections = Vec::with_capacity(num_sections);
    for i in 0..num_sections {
        let o = sec_off + i * 40;
        let name_bytes = data.get(o..o + 8).ok_or(PeError::Truncated)?;
        let name = String::from_utf8_lossy(
            &name_bytes[..name_bytes.iter().position(|&b| b == 0).unwrap_or(8)],
        )
        .into_owned();
        sections.push(Section {
            name,
            virtual_size: u32_at(data, o + 8).unwrap_or(0),
            virtual_address: u32_at(data, o + 12).unwrap_or(0),
            raw_size: u32_at(data, o + 16).unwrap_or(0),
            raw_offset: u32_at(data, o + 20).unwrap_or(0),
            characteristics: u32_at(data, o + 36).unwrap_or(0),
        });
    }

    let mut pe = PeFile {
        format,
        machine,
        image_base,
        entry_point,
        size_of_image,
        size_of_headers,
        checksum,
        sections,
        imports: Vec::new(),
        exports: Vec::new(),
        has_tls: dir(9).0 != 0,
        tls_dir: None,
        has_relocations: dir(5).0 != 0,
        relocation_size: dir(5).1,
        bytes: data.to_vec(),
    };

    // Diretório TLS (9): 24 bytes com VAs do template/índice/callbacks.
    if dir(9).0 != 0 {
        if let Some(off) = pe.rva_to_offset(dir(9).0).map(|o| o as usize) {
            let rd = |i: usize| u32_at(&pe.bytes, off + i * 4).unwrap_or(0);
            pe.tls_dir = Some(TlsDir {
                start_raw: rd(0),
                end_raw: rd(1),
                address_of_index: rd(2),
                address_of_callbacks: rd(3),
                zero_fill: rd(4),
            });
        }
    }

    // Importações (diretório 1).
    pe.imports = parse_imports(&pe).unwrap_or_default();

    // Exportações (diretório 0) — nome de cada função exportada.
    pe.exports = parse_exports(&pe).unwrap_or_default();

    Ok(pe)
}

fn parse_imports(pe: &PeFile) -> Option<Vec<ImportDll>> {
    // Lê o diretório de importação a partir do cabeçalho.
    let e_lfanew = u32_at(&pe.bytes, 0x3c)? as usize;
    let coff = e_lfanew + 4;
    let optional = coff + 20;
    let num_rva = u32_at(&pe.bytes, optional + 92)? as usize;
    if num_rva < 2 {
        return None;
    }
    let imp_rva = u32_at(&pe.bytes, optional + 96 + 8)?;
    if imp_rva == 0 {
        return None;
    }
    let mut off = pe.rva_to_offset(imp_rva)? as usize;
    let mut out = Vec::new();
    loop {
        let desc = pe.bytes.get(off..off + 20)?;
        if desc.iter().all(|&b| b == 0) {
            break;
        }
        let original_first_thunk = u32_at(&pe.bytes, off)?;
        let first_thunk = u32_at(&pe.bytes, off + 16)?;
        let name_rva = u32_at(&pe.bytes, off + 12)?;
        off += 20;
        let name_off = pe.rva_to_offset(name_rva)? as usize;
        let dll = pe.cstr_at(name_off, 256)?;
        let thunk_rva = if original_first_thunk != 0 {
            original_first_thunk
        } else {
            first_thunk
        };
        let mut functions = Vec::new();
        if thunk_rva != 0 {
            let mut t = pe.rva_to_offset(thunk_rva)? as usize;
            loop {
                let val = u32_at(&pe.bytes, t)?;
                if val == 0 {
                    break;
                }
                if val & 0x8000_0000 != 0 {
                    functions.push(ImportRef::Ordinal((val & 0xffff) as u16));
                } else if let Some(no) = pe.rva_to_offset(val) {
                    // Avança 2 bytes (hint) antes do nome.
                    if let Some(name) = pe.cstr_at(no as usize + 2, 256) {
                        functions.push(ImportRef::Name(name));
                    }
                }
                t += 4;
            }
        }
        out.push(ImportDll { dll, functions });
    }
    Some(out)
}

fn parse_exports(pe: &PeFile) -> Option<Vec<(String, u32)>> {
    let e_lfanew = u32_at(&pe.bytes, 0x3c)? as usize;
    let coff = e_lfanew + 4;
    let optional = coff + 20;
    let num_rva = u32_at(&pe.bytes, optional + 92)? as usize;
    if num_rva < 1 {
        return None;
    }
    let exp_rva = u32_at(&pe.bytes, optional + 96)?;
    if exp_rva == 0 {
        return None;
    }
    let exp_off = pe.rva_to_offset(exp_rva)? as usize;
    let num_names = u32_at(&pe.bytes, exp_off + 24)? as usize;
    // ACHADO-041: `num_names` é dado não confiável e alimenta um
    // `Vec::with_capacity` — um valor gigante abortava por OOM/capacity
    // overflow. Cada nome exige ao menos uma entrada de 4 bytes no
    // arquivo; acima disso o diretório é inválido.
    if num_names > pe.bytes.len() / 4 + 1 {
        return None;
    }
    let names_rva = u32_at(&pe.bytes, exp_off + 32)?;
    let funcs_rva = u32_at(&pe.bytes, exp_off + 28)?;
    let ords_rva = u32_at(&pe.bytes, exp_off + 36)?;
    let names_off = pe.rva_to_offset(names_rva)? as usize;
    let funcs_off = pe.rva_to_offset(funcs_rva)? as usize;
    let ords_off = pe.rva_to_offset(ords_rva)? as usize;
    let mut out = Vec::with_capacity(num_names);
    for i in 0..num_names {
        let nr = u32_at(&pe.bytes, names_off + i * 4)?;
        let ord = u16_at(&pe.bytes, ords_off + i * 2)? as usize;
        let func_rva = u32_at(&pe.bytes, funcs_off + ord * 4)?;
        if let Some(no) = pe.rva_to_offset(nr) {
            if let Some(n) = pe.cstr_at(no as usize, 256) {
                out.push((n, func_rva));
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejeita_nao_mz() {
        assert!(matches!(parse(b"hello world"), Err(PeError::NotMz)));
    }
}
