//! `emu-vfs` — caminhos Windows, sem diferenciar caixa, drives virtuais.
//!
//! O jogo espera `C:\...` com barras invertidas e sem diferenciar maiúsculas
//! de minúsculas. O VFS converte esses caminhos para o host, resolve nomes
//! sem caixa e faz o sandbox do `C:\`. A pasta do jogo aparece numa letra de
//! unidade virtual (padrão: `D:` para os dados do jogo).

#![forbid(unsafe_code)]

pub mod file_table;
pub mod iso9660;

pub use file_table::{FileTable, FindEntry};
pub use iso9660::{parse_cue, CueTrack, IsoFile, IsoImage};

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Uma unidade virtual mapeada para um diretório do host.
#[derive(Debug, Clone)]
pub struct Drive {
    /// Letra, sem dois-pontos (ex.: "C", "D").
    pub letter: char,
    /// Raiz no host.
    pub host_root: PathBuf,
    /// Somente leitura.
    pub read_only: bool,
}

/// Sistema de arquivos virtual.
pub struct Vfs {
    drives: HashMap<char, Drive>,
}

impl Vfs {
    /// Cria um VFS vazio.
    pub fn new() -> Self {
        Self {
            drives: HashMap::new(),
        }
    }

    /// Monta uma unidade virtual.
    pub fn mount(&mut self, letter: char, host_root: PathBuf, read_only: bool) {
        self.drives.insert(
            letter.to_ascii_uppercase(),
            Drive {
                letter: letter.to_ascii_uppercase(),
                host_root,
                read_only,
            },
        );
    }

    /// Resolve um caminho no estilo Windows (`C:\a\b`) para um caminho do host.
    ///
    /// Faz o caminho sem diferenciar caixa: procura o componente real em cada
    /// diretório pai.
    pub fn resolve(&self, win_path: &str) -> Option<PathBuf> {
        let mut chars = win_path.chars();
        let letter = chars.next()?.to_ascii_uppercase();
        let rest: String = chars.collect();
        if !rest.starts_with(':') {
            return None;
        }
        let drive = self.drives.get(&letter)?;
        let rel = rest[1..].trim_start_matches(['\\', '/']);
        let components = rel.split(['\\', '/']).filter(|s| !s.is_empty());
        let mut cur = drive.host_root.clone();
        for comp in components {
            cur = resolve_case_insensitive(&cur, comp)?;
        }
        Some(cur)
    }

    /// Informa se um caminho pertence a uma unidade somente leitura.
    pub fn is_read_only(&self, win_path: &str) -> bool {
        win_path
            .chars()
            .next()
            .and_then(|c| self.drives.get(&c.to_ascii_uppercase()))
            .map(|d| d.read_only)
            .unwrap_or(false)
    }
}

impl Default for Vfs {
    fn default() -> Self {
        Self::new()
    }
}

/// Procura `name` dentro de `dir` sem diferenciar caixa.
fn resolve_case_insensitive(dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.exists() {
        return Some(direct);
    }
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case(name)
        {
            return Some(entry.path());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monta_e_resolve() {
        let mut vfs = Vfs::new();
        let root = std::env::temp_dir();
        vfs.mount('D', root.clone(), true);
        assert!(vfs.is_read_only("D:\\x"));
        assert!(!vfs.is_read_only("C:\\x"));
    }
}
