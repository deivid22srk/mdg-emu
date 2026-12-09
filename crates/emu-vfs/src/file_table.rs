//! Tabela de arquivos do guest: mapeia caminhos Windows para o host, mantém
//! handles de arquivo e enumeração de diretórios (`FindFirstFileA`/`FindNextFileA`).
//!
//! Fica em `emu-vfs` (o crate dono de caminhos). O VFS é montado com a pasta do
//! jogo como `C:\`.

#![forbid(unsafe_code)]

use std::collections::HashMap;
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
    /// Índice preguiçoso `basename (minúsculo) -> caminhos` de TODOS os
    /// arquivos sob a raiz do jogo. Usado só pelo fallback de abertura por
    /// nome simples (ver `open`): o jogo pede um arquivo pelo nome puro
    /// (ex.: "/effectstextures.txd", porque a base `-T` do lançador está
    /// vazia) e o arquivo existe num subdiretório. Construído na primeira
    /// falha de resolução; invalidado quando a raiz muda.
    basename_index: Option<HashMap<String, Vec<PathBuf>>>,
    /// Overrides de atributos (`SetFileAttributesA`): caminho do host
    /// resolvido -> atributos. Lido de volta por `attributes` e
    /// `metadata_of`. A chave é o caminho do host (a resolução é
    /// case-insensitive, então duas grafias do mesmo arquivo caem no
    /// mesmo override).
    attr_overrides: HashMap<PathBuf, u32>,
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
            basename_index: None,
            attr_overrides: HashMap::new(),
        }
    }

    /// Define a raiz do jogo (diretório que contém o exe).
    pub fn set_root(&mut self, root: PathBuf) {
        self.cwd = "C:\\".to_string();
        self.game_root = Some(root);
        self.basename_index = None;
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
                // Fallback por nome simples (só leitura): o jogo pede o
                // arquivo pelo nome puro (ex.: "/effectstextures.txd",
                // porque a base `-T` do lançador está vazia) e ele existe
                // num subdiretório da raiz. Só usa quando há EXATAMENTE UM
                // arquivo com esse nome na árvore (ausente ou ambíguo
                // mantém o comportamento antigo: falha). O mesmo vale para
                // o fallback por sufixo: o jogo pede um caminho com
                // diretórios cuja base falta (ex.:
                // "/antz_art/tracks/skatebrd/skatebd0.trk", que existe
                // como "Graphics/antz_art/tracks/skatebrd/skatebd0.trk")
                // e ele casa como sufixo de EXATAMENTE UM caminho
                // relativo sob a raiz.
                if !write {
                    if let Some(p) = self
                        .fallback_bare_name(win_path)
                        .or_else(|| self.fallback_suffix(win_path))
                    {
                        if trace {
                            eprintln!("[file] open fallback {win_path:?} -> {}", p.display());
                        }
                        p
                    } else {
                        return 0;
                    }
                } else {
                    return 0;
                }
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

    /// Fallback para abertura por nome simples: devolve o caminho do host
    /// quando `win_path` é um nome puro (um único componente, ex.
    /// "/effectstextures.txd") e existe EXATAMENTE UM arquivo com esse nome
    /// (sem diferenciar caixa) em toda a árvore sob a raiz do jogo.
    /// Devolve `None` para caminhos com diretório, nomes ausentes ou
    /// ambíguos (dois ou mais arquivos com o mesmo nome).
    fn fallback_bare_name(&mut self, win_path: &str) -> Option<PathBuf> {
        let name = bare_name(win_path)?;
        let key = name.to_ascii_lowercase();
        let hits = self.ensure_basename_index().get(&key)?;
        if hits.len() == 1 {
            Some(hits[0].clone())
        } else {
            None
        }
    }

    /// Fallback para abertura por sufixo de caminho: devolve o caminho do
    /// host quando `win_path` tem diretórios (dois ou mais componentes,
    /// ex.: "/antz_art/tracks/skatebrd/skatebd0.trk") e existe
    /// EXATAMENTE UM arquivo sob a raiz cujo caminho relativo termina
    /// com o caminho pedido (sem diferenciar caixa). É o caso do Antz:
    /// a base de arte do jogo está vazia, então ele pede os arquivos de
    /// pista sem o prefixo `Graphics/` — o caminho pedido é um sufixo
    /// do caminho real. Devolve `None` para nomes simples (o
    /// `fallback_bare_name` já cobre), sufixos ausentes ou ambíguos
    /// (dois ou mais arquivos casam o mesmo sufixo). Exige o caminho
    /// completo pedido, não só o nome: um diretório diferente no meio
    /// ("outro/x.txt" vs "sub/x.txt") NÃO casa.
    fn fallback_suffix(&mut self, win_path: &str) -> Option<PathBuf> {
        let mut p = win_path.replace('/', "\\");
        if p.len() >= 2 && p.as_bytes()[1] == b':' {
            p = p[2..].to_string();
        }
        let p = p.trim_start_matches('\\');
        let comps: Vec<String> = p
            .split('\\')
            .filter(|s| !s.is_empty() && *s != ".")
            .map(|s| s.to_ascii_lowercase())
            .collect();
        if comps.len() < 2 {
            return None; // nome simples: fallback_bare_name cobre
        }
        let root = self.game_root.clone()?;
        let hits = self.ensure_basename_index().get(&comps[comps.len() - 1])?;
        // Tenta o sufixo completo e, se não casar, sufixos cada vez mais
        // curtos (descartando componentes à esquerda). É o caso do Antz:
        // o jogo pede `\ANTZ_AUDIO\SFX\PC\GLOBAL\WAVS\button1.wav`, mas
        // o diretório instalado chama-se `Audio`, não `ANTZ_AUDIO` — o
        // sufixo completo não casa, mas `sfx\pc\global\wavs\button1.wav`
        // casa exatamente um arquivo. Um sufixo mais curto só é tentado
        // quando o mais longo casa zero arquivos; se casar dois ou mais,
        // é ambíguo e encurtar só piora, então desiste. O sufixo de
        // comprimento 1 (só o basename) fecha o caso do Batman: o jogo
        // pede `C:\game\osr.ini` (diretório de instalação) mas o arquivo
        // está na raiz do jogo como `osr.ini` — `fallback_bare_name` não
        // cobre (só aceita caminho de um componente) e o sufixo `game\osr.ini`
        // não casa; o basename único resolve.
        for len in (1..=comps.len()).rev() {
            let suffix = &comps[comps.len() - len..];
            let mut matches = Vec::new();
            for cand in hits {
                let rel = cand.strip_prefix(&root).ok()?;
                let rel_comps: Vec<String> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
                    .collect();
                // Sufixo de comprimento 1 (só o basename) só vale quando o
                // arquivo está na RAIZ do jogo: é o caso do Batman
                // (`C:\game\osr.ini` -> `osr.ini` na raiz). Sem isso, um
                // pedido com diretório errado (`outro/x.txt`) casaria
                // `sub/x.txt` pelo basename — os testes
                // `fallback_nao_aplica_com_diretorio` e
                // `fallback_sufixo_parcial_nao_casa` proíbem isso.
                if len == 1 && rel_comps.len() != 1 {
                    continue;
                }
                if rel_comps.len() >= len && rel_comps[rel_comps.len() - len..] == suffix[..] {
                    matches.push(cand.clone());
                }
            }
            if matches.len() == 1 {
                return Some(matches[0].clone());
            }
            if matches.len() > 1 {
                return None;
            }
        }
        None
    }

    /// Índice `basename minúsculo -> caminhos`, construído uma vez
    /// (preguiçoso) na primeira falha de resolução por nome simples.
    fn ensure_basename_index(&mut self) -> &HashMap<String, Vec<PathBuf>> {
        if self.basename_index.is_none() {
            let mut index: HashMap<String, Vec<PathBuf>> = HashMap::new();
            if let Some(root) = self.game_root.clone() {
                collect_files(&root, &mut index);
            }
            self.basename_index = Some(index);
        }
        self.basename_index.as_ref().unwrap()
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

    /// Atributos de um caminho (`GetFileAttributesA`). Um override de
    /// `set_attributes` vence os atributos do host.
    pub fn attributes(&self, win_path: &str) -> u32 {
        match self.resolve(win_path) {
            Some(p) => {
                if let Some(&a) = self.attr_overrides.get(&p) {
                    return a;
                }
                host_attributes(&p)
            }
            None => u32::MAX,
        }
    }

    /// Define os atributos de um caminho (`SetFileAttributesA`): guarda
    /// um override lido de volta por `attributes`/`metadata_of`. Só
    /// funciona se o caminho existir (o Windows falha para caminho
    /// inexistente, com ERROR_FILE_NOT_FOUND).
    pub fn set_attributes(&mut self, win_path: &str, attrs: u32) -> bool {
        match self.resolve(win_path) {
            Some(p) => {
                self.attr_overrides.insert(p, attrs);
                true
            }
            None => false,
        }
    }

    /// Metadados `(attributes, size_lo, size_hi)` de um caminho.
    pub fn metadata_of(&self, win_path: &str) -> Option<(u32, u32, u32)> {
        let p = self.resolve(win_path)?;
        let md = std::fs::metadata(&p).ok()?;
        let size = md.len();
        let attrs = self
            .attr_overrides
            .get(&p)
            .copied()
            .unwrap_or_else(|| if md.is_dir() { 0x10 } else { 0x80 });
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

/// Devolve o nome puro quando `win_path` normalizado (mesma normalização
/// de `resolve`: troca `/` por `\`, tira o drive, tira as barras iniciais)
/// tem um único componente (ex.: "/effectstextures.txd" ->
/// "effectstextures.txd"). `None` quando tem diretório, é vazio ou é só a
/// raiz.
fn bare_name(win_path: &str) -> Option<String> {
    let mut p = win_path.replace('/', "\\");
    if p.len() >= 2 && p.as_bytes()[1] == b':' {
        p = p[2..].to_string();
    }
    let p = p.trim_start_matches('\\');
    let comps: Vec<&str> = p
        .split('\\')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    if comps.len() == 1 {
        Some(comps[0].to_string())
    } else {
        None
    }
}

/// Coleta recursivamente todos os arquivos sob `dir` no índice por basename
/// (minúsculo). Não segue links simbólicos; ignora erros de leitura.
fn collect_files(dir: &Path, index: &mut HashMap<String, Vec<PathBuf>>) {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(_) => return,
    };
    for entry in rd.flatten() {
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        if ft.is_dir() {
            collect_files(&entry.path(), index);
        } else if ft.is_file() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            index.entry(name).or_default().push(entry.path());
        }
    }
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

    /// Raiz temporária de teste (removida no início e no fim).
    fn tmp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir()
            .join(format!("emu-vfs-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn write_file(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, content).unwrap();
    }

    /// Nome simples único num subdiretório: o fallback acha e abre.
    /// (Caso do Antz: "/effectstextures.txd" só existe em
    /// Graphics/antztexdic/.)
    #[test]
    fn fallback_nome_simples_unico() {
        let root = tmp_root("unico");
        write_file(
            &root.join("Graphics/antztexdic/effectstextures.txd"),
            "TXD!",
        );
        let mut table = FileTable::new();
        table.set_root(root.clone());
        let h = table.open("/effectstextures.txd", false, false, false);
        assert_ne!(h, 0, "fallback deveria abrir o .txd do subdiretório");
        let data = table.read(h, 16).unwrap();
        assert_eq!(data, b"TXD!");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Nome simples sem diferenciar caixa: o índice é minúsculo.
    #[test]
    fn fallback_nome_simples_case_insensitive() {
        let root = tmp_root("case");
        write_file(&root.join("sub/EffectSTextures.TXD"), "TXD!");
        let mut table = FileTable::new();
        table.set_root(root.clone());
        let h = table.open("/effectstextures.txd", false, false, false);
        assert_ne!(h, 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Nome simples em DOIS subdiretórios: ambíguo, não abre (não adivinha).
    #[test]
    fn fallback_nome_simples_ambiguo() {
        let root = tmp_root("ambiguo");
        write_file(&root.join("a/same.txt"), "A");
        write_file(&root.join("b/same.txt"), "B");
        let mut table = FileTable::new();
        table.set_root(root.clone());
        assert_eq!(table.open("/same.txt", false, false, false), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Nome simples ausente em toda a árvore: falha como antes.
    #[test]
    fn fallback_nome_simples_ausente() {
        let root = tmp_root("ausente");
        write_file(&root.join("sub/outro.txt"), "x");
        let mut table = FileTable::new();
        table.set_root(root.clone());
        assert_eq!(table.open("/naoexiste.txt", false, false, false), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Caminho com diretório que não resolve: NÃO cai no fallback, mesmo
    /// que o nome exista noutro diretório.
    #[test]
    fn fallback_nao_aplica_com_diretorio() {
        let root = tmp_root("dir");
        write_file(&root.join("sub/x.txt"), "x");
        let mut table = FileTable::new();
        table.set_root(root.clone());
        assert_eq!(table.open("outro/x.txt", false, false, false), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Abertura para escrita não usa o fallback (não escreve num arquivo
    /// achado noutro diretório).
    #[test]
    fn fallback_nao_aplica_escrita() {
        let root = tmp_root("escrita");
        write_file(&root.join("sub/x.txt"), "x");
        let mut table = FileTable::new();
        table.set_root(root.clone());
        assert_eq!(table.open("/x.txt", true, false, false), 0);
        // e nada foi criado na raiz:
        assert!(!root.join("x.txt").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Sufixo único: o jogo pede o caminho sem o prefixo `Graphics/`
    /// (base de arte vazia) e ele casa como sufixo de EXATAMENTE UM
    /// arquivo. (Caso do Antz: "/antz_art/tracks/skatebrd/skatebd0.trk"
    /// existe como "Graphics/antz_art/tracks/skatebrd/skatebd0.trk".)
    #[test]
    fn fallback_sufixo_unico() {
        let root = tmp_root("sufixo");
        write_file(
            &root.join("Graphics/antz_art/tracks/skatebrd/skatebd0.trk"),
            "TRK!",
        );
        let mut table = FileTable::new();
        table.set_root(root.clone());
        let h = table.open(
            "/antz_art/tracks/skatebrd/skatebd0.trk",
            false,
            false,
            false,
        );
        assert_ne!(h, 0, "fallback por sufixo deveria abrir o .trk");
        let data = table.read(h, 16).unwrap();
        assert_eq!(data, b"TRK!");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Sufixo em DOIS arquivos: ambíguo, não abre (não adivinha).
    #[test]
    fn fallback_sufixo_ambiguo() {
        let root = tmp_root("sufixo-amb");
        write_file(&root.join("a/tracks/x.trk"), "A");
        write_file(&root.join("b/tracks/x.trk"), "B");
        let mut table = FileTable::new();
        table.set_root(root.clone());
        assert_eq!(table.open("/tracks/x.trk", false, false, false), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Sufixo parcial: o diretório do meio difere, NÃO casa (exige o
    /// caminho completo pedido, não só o nome). É o que mantém válido o
    /// `fallback_nao_aplica_com_diretorio`.
    #[test]
    fn fallback_sufixo_parcial_nao_casa() {
        let root = tmp_root("sufixo-parc");
        write_file(&root.join("Graphics/other/skatebd0.trk"), "x");
        let mut table = FileTable::new();
        table.set_root(root.clone());
        assert_eq!(
            table.open("/antz_art/tracks/skatebrd/skatebd0.trk", false, false, false),
            0
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
