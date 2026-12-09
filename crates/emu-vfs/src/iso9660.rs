//! Leitor ISO9660 somente leitura (PVD + Joliet).
//!
//! Abre um `.iso` (setores lógicos de 2048 bytes), lê o Primary Volume
//! Descriptor (setor 16) e, se houver, o Supplementary Volume Descriptor
//! Joliet (escape `%/@`, `%/C` ou `%/E` → nomes UCS-2). Lista diretórios e
//! lê arquivos por caminho, sem diferenciar caixa — o mesmo contrato que o
//! VFS já oferece para diretórios do host.
//!
//! Referência de formato: `android/app/.../install/Iso9660.kt` (o leitor
//! do instalador, validado contra o BIN do Antz). Este módulo é uma
//! reimplementação em Rust, não uma tradução linha a linha.
//!
//! Limitações conhecidas (documentadas, não silenciosas):
//! - Setores de 2048 bytes apenas (ISOs "cozidos"; `.bin` MODE2/2352 não
//!   são aceitos — o instalador Android já converte esses via `CdImage`).
//! - Arquivos multi-extent (flag 0x80) não são suportados: só a primeira
//!   extensão é lida (na prática, ISOs de jogos não usam multi-extent).
//! - Sem Rock Ridge (extensão Unix); ISOs de jogos Windows usam Joliet.

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::Path;

/// Tamanho de um setor lógico ISO9660.
pub const SECTOR_SIZE: u64 = 2048;
/// Setor do Primary Volume Descriptor.
pub const PVD_SECTOR: u64 = 16;

/// Um arquivo ou diretório dentro do ISO.
#[derive(Debug, Clone)]
pub struct IsoFile {
    /// Caminho relativo, com `/` (ex.: `"Data/Batman.exe"`).
    pub path: String,
    /// Tamanho em bytes (0 para diretórios).
    pub size: u64,
    /// LBA (setor lógico) onde os dados começam.
    pub lba: u32,
    /// `true` para diretório.
    pub is_dir: bool,
}

/// Uma imagem ISO9660 aberta (somente leitura).
pub struct IsoImage {
    file: File,
    file_len: u64,
    joliet: bool,
    volume_label: String,
    /// Todos os arquivos e diretórios, ordenados por caminho minúsculo.
    files: Vec<IsoFile>,
    /// Caminho minúsculo (`/` como separador) -> índice em `files`.
    index: HashMap<String, usize>,
}

impl IsoImage {
    /// Abre um `.iso` e indexa seu conteúdo.
    pub fn open(path: &Path) -> Result<IsoImage, String> {
        let file = File::open(path).map_err(|e| format!("não consegui abrir {}: {e}", path.display()))?;
        let file_len = file
            .metadata()
            .map_err(|e| format!("não consegui ler metadados de {}: {e}", path.display()))?
            .len();
        let mut img = IsoImage {
            file,
            file_len,
            joliet: false,
            volume_label: String::new(),
            files: Vec::new(),
            index: HashMap::new(),
        };
        img.parse()?;
        Ok(img)
    }

    /// Rótulo do volume (ex.: `"BATMAN"`), ou `""` se vazio.
    pub fn volume_label(&self) -> &str {
        &self.volume_label
    }

    /// `true` se o ISO tem um Supplementary Volume Descriptor Joliet e os
    /// nomes vieram dele (nomes longos, UCS-2).
    pub fn is_joliet(&self) -> bool {
        self.joliet
    }

    /// Todos os arquivos e diretórios (recursivo), ordenados por caminho.
    pub fn list_files(&self) -> &[IsoFile] {
        &self.files
    }

    /// Soma dos tamanhos de todos os arquivos (para cálculo de espaço).
    pub fn total_file_bytes(&self) -> u64 {
        self.files.iter().filter(|f| !f.is_dir).map(|f| f.size).sum()
    }

    /// Procura um arquivo ou diretório por caminho (relativo, `/` ou `\`,
    /// sem diferenciar caixa). Devolve `None` se não existir.
    pub fn find(&self, path: &str) -> Option<&IsoFile> {
        let key = normalize_iso_path(path);
        self.index.get(&key).map(|&i| &self.files[i])
    }

    /// `true` se o caminho existe (arquivo ou diretório).
    pub fn exists(&self, path: &str) -> bool {
        self.find(path).is_some()
    }

    /// `true` se o caminho é um diretório.
    pub fn is_dir(&self, path: &str) -> bool {
        self.find(path).map(|f| f.is_dir).unwrap_or(false)
    }

    /// Tamanho de um arquivo, ou `None` se não existir / for diretório.
    pub fn file_size(&self, path: &str) -> Option<u64> {
        self.find(path).filter(|f| !f.is_dir).map(|f| f.size)
    }

    /// Lê o conteúdo completo de um arquivo por caminho. `None` se não
    /// existir ou for diretório.
    pub fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        let f = self.find(path)?;
        if f.is_dir {
            return None;
        }
        self.read_range(f.lba, 0, f.size as usize)
    }

    /// Entradas imediatas de um diretório (para `FindFirstFileA`): filhas
    /// diretas de `dir` (`""` = raiz). Devolve `(nome, is_dir, size)`.
    pub fn list_dir(&self, dir: &str) -> Vec<&IsoFile> {
        let key = normalize_iso_path(dir);
        let prefix = if key.is_empty() {
            String::new()
        } else {
            format!("{key}/")
        };
        self.files
            .iter()
            .filter(|f| {
                let p = f.path.to_ascii_lowercase();
                if !p.starts_with(&prefix) {
                    return false;
                }
                let rest = &p[prefix.len()..];
                !rest.is_empty() && !rest.contains('/')
            })
            .collect()
    }

    /// Encontra o executável principal do jogo dentro do ISO (para
    /// `emu run jogo.iso` e para o JNI).
    ///
    /// Espelha `GameGrouping.selectDefaultExe` (Kotlin): exclui
    /// instaladores (tokens no nome ou pastas de instalador), prefere o
    /// `.exe` cujo nome casa com a pasta imediata (fora pastas de dados)
    /// ou com o rótulo do volume; entre os candidatos, o mais próximo da
    /// raiz, depois o maior, desempate alfabético. Sem nome igual, vale o
    /// maior `.exe`. Se todos forem excluídos, devolve `None` — nunca
    /// devolve um launcher/instalador excluído (antes voltava o maior
    /// `.exe` de qualquer forma, e o `launch.exe` do Antz era escolhido
    /// quando o ISO não tinha o `antzextremeracing.exe`, quebrando com
    /// `lstrcmpiW` e depois com o `ThunRTMain` do VB6, que não é
    /// implementável; melhor um erro claro "nenhum .exe encontrado no
    /// ISO" do que rodar um launcher que não funciona).
    pub fn game_exe(&self) -> Option<&IsoFile> {
        let mut exes: Vec<&IsoFile> = self
            .files
            .iter()
            .filter(|f| !f.is_dir && f.path.to_ascii_lowercase().ends_with(".exe"))
            .collect();
        if exes.is_empty() {
            return None;
        }
        let kept: Vec<&IsoFile> = exes
            .iter()
            .copied()
            .filter(|f| !is_excluded_exe(f))
            .collect();
        if kept.is_empty() {
            // Todos os .exe são launchers/instaladores excluídos — não há
            // executável de jogo neste ISO. Devolver o maior excluído só
            // levaria a um erro confuso depois (ex.: launch.exe do Antz
            // quebrando no lstrcmpiW/ThunRTMain do VB6).
            return None;
        }
        exes = kept;
        // Nome casa com a pasta imediata (fora pastas de dados) ou com o
        // rótulo do volume.
        let label_norm = normalized(&self.volume_label);
        let named: Vec<&IsoFile> = exes
            .iter()
            .copied()
            .filter(|f| {
                let file_name = f.path.rsplit('/').next().unwrap_or(&f.path);
                let base = file_name
                    .rsplit_once('.')
                    .map(|(b, _)| b)
                    .unwrap_or(file_name);
                let base_norm = normalized(base);
                if base_norm.is_empty() {
                    return false;
                }
                if base_norm == label_norm {
                    return true;
                }
                let parent = f
                    .path
                    .rsplit_once('/')
                    .map(|(p, _)| p.rsplit('/').next().unwrap_or(p))
                    .unwrap_or("");
                !parent.is_empty()
                    && base_norm == normalized(parent)
                    && !DATA_FOLDERS.contains(&normalized(parent).as_str())
            })
            .collect();
        let candidates = if named.is_empty() { exes } else { named };
        // Mais próximo da raiz, depois o maior, desempate alfabético.
        let mut sorted = candidates;
        sorted.sort_by(|a, b| {
            let da = a.path.matches('/').count();
            let db = b.path.matches('/').count();
            da.cmp(&db)
                .then_with(|| b.size.cmp(&a.size))
                .then_with(|| a.path.to_ascii_lowercase().cmp(&b.path.to_ascii_lowercase()))
        });
        sorted.into_iter().next()
    }

    /// Lê `len` bytes a partir de `offset` dentro dos dados que começam
    /// no setor `lba` (atravessa setores). `None` se sair do arquivo.
    fn read_range(&self, lba: u32, offset: u64, len: usize) -> Option<Vec<u8>> {
        let start = lba as u64 * SECTOR_SIZE + offset;
        let end = start.checked_add(len as u64)?;
        if end > self.file_len {
            return None;
        }
        let mut buf = vec![0u8; len];
        let mut read = 0usize;
        while read < len {
            match self.file.read_at(&mut buf[read..], start + read as u64) {
                Ok(0) => return None,
                Ok(n) => read += n,
                Err(_) => return None,
            }
        }
        Some(buf)
    }

    /// Lê um setor lógico completo.
    fn read_sector(&self, lba: u64) -> io::Result<Vec<u8>> {
        let mut buf = vec![0u8; SECTOR_SIZE as usize];
        let mut read = 0usize;
        while read < buf.len() {
            match self.file.read_at(&mut buf[read..], lba * SECTOR_SIZE + read as u64) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "fim do arquivo ao ler setor",
                    ))
                }
                Ok(n) => read += n,
                Err(e) => return Err(e),
            }
        }
        Ok(buf)
    }

    /// Parse do PVD + SVD Joliet + caminhada dos diretórios.
    fn parse(&mut self) -> Result<(), String> {
        let pvd = self
            .read_sector(PVD_SECTOR)
            .map_err(|e| format!("não consegui ler o setor 16 (PVD): {e}"))?;
        if pvd[0] != 1 {
            return Err("o setor 16 não é um Primary Volume Descriptor".to_string());
        }
        if &pvd[1..6] != b"CD001" {
            return Err("assinatura ISO9660 (CD001) ausente no setor 16".to_string());
        }
        if pvd[6] != 1 {
            return Err("versão do PVD diferente de 1".to_string());
        }
        self.volume_label = String::from_utf8_lossy(&pvd[40..72])
            .trim_matches(|c: char| c == ' ' || c == '\0')
            .to_string();
        let (mut root_lba, mut root_size) = root_record(&pvd);
        if root_size == 0 || root_lba as u64 * SECTOR_SIZE >= self.file_len {
            return Err(format!(
                "diretório raiz inválido (LBA={root_lba}, tamanho={root_size})"
            ));
        }
        // Procura um SVD Joliet (tipo 2) até o terminador (tipo 255).
        let mut sector = PVD_SECTOR + 1;
        loop {
            let desc = match self.read_sector(sector) {
                Ok(d) => d,
                Err(_) => break,
            };
            if desc[0] == 255 || desc[0] == 0 {
                break;
            }
            if &desc[1..6] != b"CD001" {
                break;
            }
            if desc[0] == 2 && is_joliet_escape(&desc[88..91]) {
                let (jlba, jsize) = root_record(&desc);
                if jsize > 0 && jlba as u64 * SECTOR_SIZE < self.file_len {
                    self.joliet = true;
                    root_lba = jlba;
                    root_size = jsize;
                }
                break;
            }
            sector += 1;
            if sector > PVD_SECTOR + 64 {
                break;
            }
        }
        let root_data = self
            .read_range(root_lba, 0, root_size as usize)
            .ok_or_else(|| "não consegui ler o diretório raiz".to_string())?;
        let mut files = Vec::new();
        self.walk_dir(&root_data, "", &mut files)?;
        files.sort_by(|a, b| {
            a.path
                .to_ascii_lowercase()
                .cmp(&b.path.to_ascii_lowercase())
        });
        for (i, f) in files.iter().enumerate() {
            self.index
                .insert(f.path.to_ascii_lowercase(), i);
        }
        self.files = files;
        Ok(())
    }

    /// Caminha um diretório (dados já lidos) e coleta arquivos/diretórios.
    fn walk_dir(&self, data: &[u8], prefix: &str, out: &mut Vec<IsoFile>) -> Result<(), String> {
        let mut pos = 0usize;
        while pos < data.len() {
            let rec_len = data[pos] as usize;
            if rec_len == 0 {
                // Fim dos registros neste setor: pula para o próximo.
                pos = ((pos / SECTOR_SIZE as usize) + 1) * SECTOR_SIZE as usize;
                continue;
            }
            if pos + rec_len > data.len() {
                break;
            }
            let rec = &data[pos..pos + rec_len];
            let lba = u32_le(rec, 2);
            let size = u32_le(rec, 10);
            let flags = rec[25];
            let name_len = rec[32] as usize;
            if 33 + name_len > rec.len() {
                break;
            }
            let raw_name = &rec[33..33 + name_len];
            let is_dir = flags & 0x02 != 0;
            if raw_name.len() == 1 && (raw_name[0] == 0 || raw_name[0] == 1) {
                // "." e ".." — ignora.
            } else {
                let name = decode_name(raw_name, self.joliet);
                if !name.is_empty() {
                    let path = if prefix.is_empty() {
                        name.clone()
                    } else {
                        format!("{prefix}/{name}")
                    };
                    if is_dir {
                        out.push(IsoFile {
                            path: path.clone(),
                            size: 0,
                            lba,
                            is_dir: true,
                        });
                        let sub = self
                            .read_range(lba, 0, size as usize)
                            .ok_or_else(|| format!("não consegui ler o diretório {path}"))?;
                        self.walk_dir(&sub, &path, out)?;
                    } else {
                        out.push(IsoFile {
                            path,
                            size: size as u64,
                            lba,
                            is_dir: false,
                        });
                    }
                }
            }
            pos += rec_len;
        }
        Ok(())
    }
}

/// LBA e tamanho do registro de diretório raiz dentro de um descritor
/// de volume (offset 156, 34 bytes).
fn root_record(desc: &[u8]) -> (u32, u32) {
    (u32_le(desc, 156 + 2), u32_le(desc, 156 + 10))
}

/// Escape Joliet: `%/@` (nível 1), `%/C` (nível 2) ou `%/E` (nível 3).
fn is_joliet_escape(esc: &[u8]) -> bool {
    esc.len() >= 3
        && esc[0] == b'%'
        && esc[1] == b'/'
        && (esc[2] == b'@' || esc[2] == b'C' || esc[2] == b'E')
}

/// u32 little-endian em `buf[offset..offset+4]`.
fn u32_le(buf: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        buf[offset],
        buf[offset + 1],
        buf[offset + 2],
        buf[offset + 3],
    ])
}

/// Decodifica o nome de um registro de diretório. Joliet: UCS-2
/// (UTF-16BE); senão ASCII 8.3. Nos dois casos tira o sufixo de versão
/// (`;1`).
fn decode_name(raw: &[u8], joliet: bool) -> String {
    if joliet {
        let units: Vec<u16> = raw
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
            .split(';')
            .next()
            .unwrap_or("")
            .to_string()
    } else {
        String::from_utf8_lossy(raw)
            .split(';')
            .next()
            .unwrap_or("")
            .to_string()
    }
}

/// Normaliza um caminho para a chave do índice: `\` vira `/`, tira as
/// barras iniciais/finais, minúsculo.
fn normalize_iso_path(path: &str) -> String {
    path.replace('\\', "/")
        .trim_matches('/')
        .to_ascii_lowercase()
}

/// Normaliza um nome para comparação (minúsculo, só letras e dígitos) —
/// igual ao `normalized` de `GameGrouping` (Kotlin).
fn normalized(name: &str) -> String {
    name.to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

/// Tokens de nome de arquivo que denunciam instalador/desinstalador
/// (espelha `GameGrouping.EXCLUDE_TOKENS`).
const EXCLUDE_TOKENS: &[&str] = &[
    "setup", "install", "unins", "uninstall", "vcredist", "dxsetup", "dxweb", "directx",
    "redist", "autorun", "launcher", "launch", "config", "graphicsetup", "update", "dx80",
    "dx81", "dx90", "dx8", "dx9", "dxnt", "dxdiag", "dsetup", "cabpack", "oalinst",
    "physx", "dotnet", "gfwlivesetup", "xna",
];

/// Pastas que só contêm instaladores/utilitários (espelha
/// `GameGrouping.INSTALLER_FOLDERS`).
const INSTALLER_FOLDERS: &[&str] = &["setup", "install", "installer", "redist", "vcredist", "dxsetup"];

/// Pastas que guardam dados/ativos, não o jogo (espelha
/// `GameGrouping.DATA_FOLDERS`).
const DATA_FOLDERS: &[&str] = &[
    "data", "assets", "resources", "content", "bin", "binaries", "files", "common",
    "install", "installer", "setup", "build", "release", "debug", "temp", "tmp", "docs",
    "doc", "movies", "music", "sound", "audio", "textures", "models", "levels", "save",
    "saves", "config", "support", "extras", "bonus", "tools", "utils", "util", "editor",
    "sdk", "directx", "directx8", "directx9", "redist", "vcredist",
];

/// Um `.exe` é instalador/utilitário (não é jogo) quando o nome contém um
/// token de instalador, ou quando está numa subpasta de instalador.
/// Espelha `GameGrouping.isExcludedExe` (a pasta do jogo em si nunca
/// exclui — aqui não há "pasta do jogo", então todos os segmentos contam).
fn is_excluded_exe(f: &IsoFile) -> bool {
    let file_name = f.path.rsplit('/').next().unwrap_or(&f.path);
    let base = file_name
        .rsplit_once('.')
        .map(|(b, _)| b)
        .unwrap_or(file_name)
        .to_ascii_lowercase();
    if EXCLUDE_TOKENS.iter().any(|t| base.contains(t)) {
        return true;
    }
    for seg in f.path.split('/').take(f.path.matches('/').count()) {
        let s = seg.to_ascii_lowercase();
        if s.contains("directx") || INSTALLER_FOLDERS.contains(&s.as_str()) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Monta um ISO mínimo em memória (PVD + raiz + 1 subdir) e o escreve
    /// num arquivo temporário. Retorna o caminho.
    /// Layout (setores de 2048):
    /// - 16: PVD (raiz LBA 20, com ou sem SVD Joliet no setor 17).
    /// - 17: SVD Joliet (se `joliet`), senão terminador.
    /// - 18: terminador (tipo 255).
    /// - 20: diretório raiz; 21: `Data/`; 22: dados de `Data/Game.exe`;
    ///   23: dados de `Readme.txt`.
    fn build_test_iso(joliet: bool) -> std::path::PathBuf {
        let mut img = vec![0u8; 24 * SECTOR_SIZE as usize];
        // PVD (setor 16).
        let pvd = 16 * SECTOR_SIZE as usize;
        img[pvd] = 1;
        img[pvd + 1..pvd + 6].copy_from_slice(b"CD001");
        img[pvd + 6] = 1;
        img[pvd + 40..pvd + 40 + 4].copy_from_slice(b"TEST");
        // Registro da raiz no PVD (offset 156): LBA 20, tamanho 2048.
        write_dir_record(&mut img, pvd + 156, 20, 2048, 0x02, &[0]);
        if joliet {
            // SVD Joliet (setor 17), escape %/@, raiz LBA 20.
            let svd = 17 * SECTOR_SIZE as usize;
            img[svd] = 2;
            img[svd + 1..svd + 6].copy_from_slice(b"CD001");
            img[svd + 6] = 1;
            img[svd + 88..svd + 91].copy_from_slice(b"%/@");
            write_dir_record(&mut img, svd + 156, 20, 2048, 0x02, &[0]);
            // Terminador no setor 18.
            let term = 18 * SECTOR_SIZE as usize;
            img[term] = 255;
            img[term + 1..term + 6].copy_from_slice(b"CD001");
            img[term + 6] = 1;
        } else {
            let term = 17 * SECTOR_SIZE as usize;
            img[term] = 255;
            img[term + 1..term + 6].copy_from_slice(b"CD001");
            img[term + 6] = 1;
        }
        // Diretório raiz (setor 20): ".", "..", "Data" (dir, LBA 21),
        // "Readme.txt;1" (arquivo, LBA 23, 5 bytes).
        let root = 20 * SECTOR_SIZE as usize;
        let mut pos = root;
        pos += write_dir_record(&mut img, pos, 20, 2048, 0x02, &[0]);
        pos += write_dir_record(&mut img, pos, 20, 2048, 0x02, &[1]);
        if joliet {
            let name = utf16be("Data");
            pos += write_dir_record(&mut img, pos, 21, 2048, 0x02, &name);
            let name = utf16be("Readme.txt;1");
            pos += write_dir_record(&mut img, pos, 23, 5, 0x00, &name);
        } else {
            pos += write_dir_record(&mut img, pos, 21, 2048, 0x02, b"DATA");
            pos += write_dir_record(&mut img, pos, 23, 5, 0x00, b"README.TXT;1");
        }
        let _ = pos;
        // Diretório Data/ (setor 21): ".", "..", "Game.exe;1" (LBA 22, 4 bytes).
        let data_dir = 21 * SECTOR_SIZE as usize;
        let mut pos = data_dir;
        pos += write_dir_record(&mut img, pos, 21, 2048, 0x02, &[0]);
        pos += write_dir_record(&mut img, pos, 20, 2048, 0x02, &[1]);
        if joliet {
            let name = utf16be("Game.exe;1");
            pos += write_dir_record(&mut img, pos, 22, 4, 0x00, &name);
        } else {
            pos += write_dir_record(&mut img, pos, 22, 4, 0x00, b"GAME.EXE;1");
        }
        let _ = pos;
        // Dados.
        img[22 * SECTOR_SIZE as usize..22 * SECTOR_SIZE as usize + 4].copy_from_slice(b"MZ\x90\x00");
        img[23 * SECTOR_SIZE as usize..23 * SECTOR_SIZE as usize + 5].copy_from_slice(b"Hello");
        // Nome único por chamada (contador atômico): os testes rodam em
        // paralelo no mesmo processo (mesmo PID) e dois `build_test_iso`
        // com o mesmo `joliet` colidiriam no mesmo arquivo.
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "emu-iso-test-{}-{}-{}.iso",
            if joliet { "joliet" } else { "pvd" },
            std::process::id(),
            n
        ));
        let mut f = File::create(&path).unwrap();
        f.write_all(&img).unwrap();
        path
    }

    /// Escreve um registro de diretório em `buf` no offset dado; devolve
    /// o tamanho do registro.
    fn write_dir_record(buf: &mut [u8], at: usize, lba: u32, size: u32, flags: u8, name: &[u8]) -> usize {
        let rec_len = 33 + name.len();
        buf[at] = rec_len as u8;
        buf[at + 2..at + 6].copy_from_slice(&lba.to_le_bytes());
        buf[at + 6..at + 10].copy_from_slice(&lba.to_be_bytes());
        buf[at + 10..at + 14].copy_from_slice(&size.to_le_bytes());
        buf[at + 14..at + 18].copy_from_slice(&size.to_be_bytes());
        buf[at + 25] = flags;
        buf[at + 32] = name.len() as u8;
        buf[at + 33..at + 33 + name.len()].copy_from_slice(name);
        rec_len
    }

    fn utf16be(s: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for u in s.encode_utf16() {
            out.extend_from_slice(&u.to_be_bytes());
        }
        out
    }

    #[test]
    fn pvd_parse_lista_e_le() {
        let path = build_test_iso(false);
        let img = IsoImage::open(&path).unwrap();
        assert!(!img.is_joliet());
        assert_eq!(img.volume_label(), "TEST");
        // Nomes 8.3 do PVD, sem ";1".
        assert!(img.find("Data").map(|f| f.is_dir).unwrap_or(false));
        assert!(img.find("data").map(|f| f.is_dir).unwrap_or(false));
        let game = img.find("Data/GAME.EXE").expect("Game.exe no PVD");
        assert!(!game.is_dir);
        assert_eq!(game.size, 4);
        assert_eq!(img.read_file("data/game.exe").unwrap(), b"MZ\x90\x00");
        assert_eq!(img.read_file("README.TXT").unwrap(), b"Hello");
        assert!(img.find("naoexiste.txt").is_none());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn joliet_parse_nomes_longos() {
        let path = build_test_iso(true);
        let img = IsoImage::open(&path).unwrap();
        assert!(img.is_joliet());
        assert_eq!(img.volume_label(), "TEST");
        // Nomes longos do Joliet, com a caixa original.
        assert!(img.find("Data").map(|f| f.is_dir).unwrap_or(false));
        let game = img.find("Data/Game.exe").expect("Game.exe no Joliet");
        assert_eq!(game.size, 4);
        assert_eq!(img.read_file("DATA/GAME.EXE").unwrap(), b"MZ\x90\x00");
        assert_eq!(img.read_file("Readme.txt").unwrap(), b"Hello");
        // list_dir da raiz: Data + Readme.txt.
        let root = img.list_dir("");
        assert_eq!(root.len(), 2);
        let data = img.list_dir("Data");
        assert_eq!(data.len(), 1);
        assert_eq!(data[0].path, "Data/Game.exe");
        // Seletor de exe do jogo: o único .exe é o Game.exe.
        assert_eq!(img.game_exe().map(|f| f.path.as_str()), Some("Data/Game.exe"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn game_exe_exclui_instalador_e_prefere_maior() {
        // ISO sintético com setup.exe (grande, instalador), um utilitário
        // em DirectX8/ e o jogo em Data/ (menor que o setup).
        let path = build_test_iso(true);
        let mut img = IsoImage::open(&path).unwrap();
        // Injeta entradas extras (só para o seletor; o parse real já foi
        // validado acima). O seletor lê `files`, não o índice.
        img.files.push(IsoFile {
            path: "Setup.exe".to_string(),
            size: 1_000_000,
            lba: 0,
            is_dir: false,
        });
        img.files.push(IsoFile {
            path: "DirectX8/dx8eng.exe".to_string(),
            size: 500_000,
            lba: 0,
            is_dir: false,
        });
        assert_eq!(img.game_exe().map(|f| f.path.as_str()), Some("Data/Game.exe"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn game_exe_todos_excluidos_devolve_none() {
        // ISO com só o launch.exe do Antz (launcher VB6, excluído): o
        // seletor NÃO deve devolver o launcher — devolve None para o
        // chamador dar o erro claro "nenhum .exe encontrado no ISO".
        // Antes, o fallback devolvia o maior .exe excluído e o launch.exe
        // era escolhido quando o ISO não tinha o antzextremeracing.exe,
        // quebrando com lstrcmpiW e depois com o ThunRTMain do VB6.
        let path = build_test_iso(true);
        let mut img = IsoImage::open(&path).unwrap();
        img.files.retain(|f| !f.path.ends_with(".exe"));
        img.files.push(IsoFile {
            path: "launch.exe".to_string(),
            size: 974_848,
            lba: 0,
            is_dir: false,
        });
        assert!(img.game_exe().is_none());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn arquivo_invalido_erro() {
        let path = std::env::temp_dir().join(format!("emu-iso-bad-{}.iso", std::process::id()));
        std::fs::write(&path, vec![0u8; 32 * 2048]).unwrap();
        assert!(IsoImage::open(&path).is_err());
        let _ = std::fs::remove_file(&path);
    }
}
