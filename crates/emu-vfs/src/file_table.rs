//! Tabela de arquivos do guest: mapeia caminhos Windows para o host, mantém
//! handles de arquivo e enumeração de diretórios (`FindFirstFileA`/`FindNextFileA`).
//!
//! Fica em `emu-vfs` (o crate dono de caminhos). O VFS é montado com a pasta do
//! jogo como `C:\`.

#![forbid(unsafe_code)]

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Uma entrada de diretório para `FindFirstFileA`/`FindNextFileA`.
#[derive(Debug, Clone)]
pub struct FindEntry {
    pub name: String,
    pub attributes: u32,
    pub size: u32,
    pub creation_lo: u32,
    pub creation_hi: u32,
}

struct OpenFile {
    handle: u32,
    file: File,
}

struct FindState {
    handle: u32,
    entries: Vec<FindEntry>,
    index: usize,
}

/// Tabela de arquivos e caminhos virtuais.
pub struct FileTable {
    /// Raiz do jogo no host (vira `C:\`).
    pub game_root: Option<PathBuf>,
    /// Diretório virtual atual (`GetCurrentDirectoryA`).
    pub cwd: String,
    files: Vec<OpenFile>,
    finds: Vec<FindState>,
    next_handle: u32,
}

impl Default for FileTable {
    fn default() -> Self {
        Self::new()
    }
}

impl FileTable {
    /// Cria uma tabela vazia.
    pub fn new() -> Self {
        Self {
            game_root: None,
            cwd: "C:\\".to_string(),
            files: Vec::new(),
            finds: Vec::new(),
            next_handle: 0x2000,
        }
    }

    /// Define a raiz do jogo (diretório que contém o exe).
    pub fn set_root(&mut self, root: PathBuf) {
        self.cwd = "C:\\".to_string();
        self.game_root = Some(root);
    }

    /// Resolve um caminho Windows para um caminho do host (sem caixa).
    pub fn resolve(&self, win_path: &str) -> Option<PathBuf> {
        let root = self.game_root.as_ref()?;
        let mut p = win_path.replace('/', "\\");
        if p.len() >= 2 && p.as_bytes()[1] == b':' {
            p = p[2..].to_string();
        }
        let p = p.trim_start_matches('\\');
        if p.is_empty() {
            return Some(root.clone());
        }
        let mut cur = root.clone();
        for comp in p.split('\\').filter(|s| !s.is_empty() && *s != ".") {
            cur = resolve_case_insensitive(&cur, comp)?;
        }
        Some(cur)
    }

    /// Caminho do host para a raiz.
    pub fn root(&self) -> Option<&Path> {
        self.game_root.as_deref()
    }

    /// Abre um arquivo, devolvendo um handle (0 em falha).
    pub fn open(&mut self, win_path: &str, write: bool, create: bool, truncate: bool) -> u32 {
        let trace = std::env::var("EMU_FILE_TRACE").is_ok();
        let path = match self.resolve(win_path) {
            Some(p) => p,
            None => {
                if trace {
                    eprintln!("[file] open FALHA(resolve) {win_path:?}");
                }
                if create {
                    // Caminho relativo sem resolução: usa a raiz + caminho limpo.
                    return self.create_new(win_path);
                }
                return 0;
            }
        };
        if trace {
            eprintln!("[file] open {win_path:?} -> {}", path.display());
        }
        let mut opts = std::fs::OpenOptions::new();
        opts.read(true);
        if write || create {
            opts.write(true).create(create);
            if truncate {
                opts.truncate(true);
            }
        }
        let file = opts.open(&path).or_else(|_| File::open(&path));
        match file {
            Ok(file) => {
                let handle = self.alloc();
                if trace {
                    eprintln!("[file]   ok handle={handle:#x}");
                }
                self.files.push(OpenFile { handle, file });
                handle
            }
            Err(e) => {
                if trace {
                    eprintln!("[file]   erro: {e}");
                }
                0
            }
        }
    }

    /// Cria um arquivo novo (truncando), devolvendo handle.
    pub fn create_new(&mut self, win_path: &str) -> u32 {
        let path = match self.resolve_for_write(win_path) {
            Some(p) => p,
            None => return 0,
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match File::create(&path) {
            Ok(file) => {
                let handle = self.alloc();
                self.files.push(OpenFile { handle, file });
                handle
            }
            Err(_) => 0,
        }
    }

    /// Resolve um caminho para escrita (cria a árvore de diretórios faltantes).
    fn resolve_for_write(&self, win_path: &str) -> Option<PathBuf> {
        let root = self.game_root.as_ref()?;
        let mut p = win_path.replace('/', "\\");
        if p.len() >= 2 && p.as_bytes()[1] == b':' {
            p = p[2..].to_string();
        }
        let p = p.trim_start_matches('\\');
        let mut cur = root.clone();
        let comps: Vec<_> = p
            .split('\\')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect();
        for (i, comp) in comps.iter().enumerate() {
            let is_last = i + 1 == comps.len();
            cur = match resolve_case_insensitive(&cur, comp) {
                Some(c) => c,
                None => {
                    if is_last {
                        cur.join(comp)
                    } else {
                        let d = cur.join(comp);
                        let _ = std::fs::create_dir_all(&d);
                        d
                    }
                }
            };
        }
        Some(cur)
    }

    fn alloc(&mut self) -> u32 {
        let h = self.next_handle;
        self.next_handle += 4;
        h
    }

    /// Lê até `len` bytes de um handle.
    pub fn read(&mut self, handle: u32, len: usize) -> Option<Vec<u8>> {
        let f = self.files.iter_mut().find(|f| f.handle == handle)?;
        let mut buf = vec![0u8; len];
        match f.file.read(&mut buf) {
            Ok(n) => {
                buf.truncate(n);
                Some(buf)
            }
            Err(_) => None,
        }
    }

    /// Escreve bytes num handle.
    pub fn write(&mut self, handle: u32, data: &[u8]) -> Option<usize> {
        let f = self.files.iter_mut().find(|f| f.handle == handle)?;
        f.file.write(data).ok()
    }

    /// Move o ponteiro (`SetFilePointer`).
    pub fn seek(&mut self, handle: u32, dist: i64, method: u32) -> Option<u32> {
        let f = self.files.iter_mut().find(|f| f.handle == handle)?;
        let pos = match method {
            0 => SeekFrom::Start(dist.max(0) as u64),
            1 => SeekFrom::Current(dist),
            2 => SeekFrom::End(dist),
            _ => return None,
        };
        f.file.seek(pos).ok().map(|p| p as u32)
    }

    /// Posição atual do ponteiro.
    pub fn tell(&mut self, handle: u32) -> Option<u32> {
        let f = self.files.iter_mut().find(|f| f.handle == handle)?;
        f.file.stream_position().ok().map(|p| p as u32)
    }

    /// Tamanho do arquivo.
    pub fn size(&mut self, handle: u32) -> Option<u32> {
        let f = self.files.iter_mut().find(|f| f.handle == handle)?;
        f.file.metadata().ok().map(|m| m.len() as u32)
    }

    /// Lê o conteúdo **completo** do arquivo de um handle (sem alterar a
    /// posição lógica para o chamador): usado pelo `CreateFileMappingA`.
    pub fn read_all(&mut self, handle: u32) -> Option<Vec<u8>> {
        let f = self.files.iter_mut().find(|f| f.handle == handle)?;
        let mut buf = Vec::new();
        let saved = f.file.stream_position().ok()?;
        f.file.seek(SeekFrom::Start(0)).ok()?;
        f.file.read_to_end(&mut buf).ok()?;
        let _ = f.file.seek(SeekFrom::Start(saved));
        Some(buf)
    }

    /// Trunca o arquivo no tamanho dado (`SetEndOfFile`).
    pub fn set_end(&mut self, handle: u32) -> bool {
        let f = match self.files.iter_mut().find(|f| f.handle == handle) {
            Some(f) => f,
            None => return false,
        };
        match f.file.stream_position() {
            Ok(pos) => f.file.set_len(pos).is_ok(),
            Err(_) => false,
        }
    }

    /// Faz flush.
    pub fn flush(&mut self, handle: u32) -> bool {
        let f = match self.files.iter_mut().find(|f| f.handle == handle) {
            Some(f) => f,
            None => return false,
        };
        f.file.flush().is_ok()
    }

    /// Fecha um handle.
    pub fn close(&mut self, handle: u32) -> bool {
        if let Some(pos) = self.files.iter().position(|f| f.handle == handle) {
            self.files.remove(pos);
            true
        } else {
            false
        }
    }

    /// Atributos de um caminho (`GetFileAttributesA`).
    pub fn attributes(&self, win_path: &str) -> u32 {
        match self.resolve(win_path) {
            Some(p) => host_attributes(&p),
            None => u32::MAX,
        }
    }

    /// Metadados `(attributes, size_lo, size_hi)` de um caminho.
    pub fn metadata_of(&self, win_path: &str) -> Option<(u32, u32, u32)> {
        let p = self.resolve(win_path)?;
        let md = std::fs::metadata(&p).ok()?;
        let size = md.len();
        let attrs = if md.is_dir() { 0x10 } else { 0x80 };
        Some((attrs, size as u32, (size >> 32) as u32))
    }

    /// Cria um diretório.
    pub fn create_dir(&self, win_path: &str) -> bool {
        match self.resolve_for_write(win_path) {
            Some(p) => std::fs::create_dir_all(p).is_ok(),
            None => false,
        }
    }

    /// Remove um arquivo.
    pub fn remove(&self, win_path: &str) -> bool {
        match self.resolve(win_path) {
            Some(p) => std::fs::remove_file(p).is_ok(),
            None => false,
        }
    }

    /// Inicia uma enumeração (`FindFirstFileA`).
    pub fn find_first(&mut self, pattern: &str) -> Option<(u32, FindEntry)> {
        let (dir_part, file_mask) = split_pattern(pattern);
        let dir = self.resolve(if dir_part.is_empty() { "\\" } else { &dir_part })?;
        let mut entries = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if !wildcard_match(&file_mask, &name) {
                    continue;
                }
                let md = e.metadata().ok();
                let is_dir = md.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                let size = md.as_ref().map(|m| m.len()).unwrap_or(0);
                entries.push(FindEntry {
                    name,
                    attributes: if is_dir { 0x10 } else { 0x20 },
                    size: size as u32,
                    creation_lo: 0xD000_0000,
                    creation_hi: 0x01C0_0000,
                });
            }
        }
        if entries.is_empty() {
            return None;
        }
        let handle = self.alloc();
        let first = entries[0].clone();
        self.finds.push(FindState {
            handle,
            entries,
            index: 1,
        });
        Some((handle, first))
    }

    /// Próxima entrada (`FindNextFileA`).
    pub fn find_next(&mut self, handle: u32) -> Option<FindEntry> {
        let st = self.finds.iter_mut().find(|s| s.handle == handle)?;
        if st.index >= st.entries.len() {
            return None;
        }
        let e = st.entries[st.index].clone();
        st.index += 1;
        Some(e)
    }

    /// Fecha uma enumeração.
    pub fn find_close(&mut self, handle: u32) -> bool {
        if let Some(pos) = self.finds.iter().position(|s| s.handle == handle) {
            self.finds.remove(pos);
            true
        } else {
            false
        }
    }
}

fn split_pattern(pattern: &str) -> (String, String) {
    let p = pattern.replace('/', "\\");
    match p.rfind('\\') {
        Some(i) => (p[..i].to_string(), p[i + 1..].to_string()),
        None => (String::new(), p),
    }
}

/// Casamento de curinga simples (`*` e `?`), sem diferenciar caixa.
pub fn wildcard_match(pattern: &str, name: &str) -> bool {
    let pat: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let s: Vec<char> = name.to_ascii_lowercase().chars().collect();
    wildcard_rec(&pat, &s)
}

fn wildcard_rec(pat: &[char], s: &[char]) -> bool {
    if pat.is_empty() {
        return s.is_empty();
    }
    match pat[0] {
        '*' => {
            // `*` casa zero ou mais caracteres; `*.*` também casa nomes sem ponto.
            if pat.len() == 1 {
                return true;
            }
            for i in 0..=s.len() {
                if wildcard_rec(&pat[1..], &s[i..]) {
                    return true;
                }
            }
            // Caso especial `*.*`: aceita qualquer nome.
            pat.len() == 3 && pat[1] == '.' && pat[2] == '*'
        }
        '?' => !s.is_empty() && wildcard_rec(&pat[1..], &s[1..]),
        c => !s.is_empty() && s[0] == c && wildcard_rec(&pat[1..], &s[1..]),
    }
}

fn host_attributes(p: &Path) -> u32 {
    match std::fs::metadata(p) {
        Ok(m) => {
            if m.is_dir() {
                0x10
            } else {
                0x80
            }
        }
        Err(_) => u32::MAX,
    }
}

fn resolve_case_insensitive(dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.exists() {
        return Some(direct);
    }
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        if e.file_name().to_string_lossy().eq_ignore_ascii_case(name) {
            return Some(e.path());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curingas() {
        assert!(wildcard_match("*.*", "Game.exe"));
        assert!(wildcard_match("*", "Game.exe"));
        assert!(wildcard_match("*.exe", "Game.exe"));
        assert!(wildcard_match("g?me.exe", "game.exe"));
        assert!(!wildcard_match("*.dll", "Game.exe"));
    }
}
