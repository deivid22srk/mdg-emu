//! Tabela de arquivos do guest: mapeia caminhos Windows para o host, mantém
//! handles de arquivo e enumeração de diretórios (`FindFirstFileA`/`FindNextFileA`).
//!
//! Fica em `emu-vfs` (o crate dono de caminhos). O VFS é montado com a pasta do
//! jogo como `C:\`.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::iso9660::IsoImage;

/// Um arquivo/diretório resolvido: no host ou dentro do ISO montado.
#[derive(Debug, Clone)]
enum Resolved {
    Host(PathBuf),
    /// Caminho relativo dentro do ISO, com `/` (ex.: `"Data/Batman.exe"`).
    Iso(String),
}

impl Resolved {
    /// Componentes do caminho relativo (minúsculos), para o casamento por
    /// sufixo do fallback.
    fn rel_comps(&self, host_root: Option<&Path>) -> Vec<String> {
        match self {
            Resolved::Host(p) => match host_root {
                Some(root) => match p.strip_prefix(root) {
                    Ok(rel) => rel
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
                        .collect(),
                    Err(_) => Vec::new(),
                },
                None => Vec::new(),
            },
            Resolved::Iso(p) => p
                .split('/')
                .filter(|s| !s.is_empty())
                .map(|s| s.to_ascii_lowercase())
                .collect(),
        }
    }
}

/// Dados de um arquivo aberto: no host ou lido do ISO (em memória).
enum OpenFileData {
    Host(File),
    /// Arquivo do ISO, carregado inteiro na abertura (o ISO é somente
    /// leitura; o cursor dá `read`/`seek`/`tell` sem tocar no disco).
    Iso(Cursor<Vec<u8>>),
}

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
    file: OpenFileData,
    /// Como reabrir no load de savestate (ACHADO-045): caminho do host
    /// + gravável, ou caminho dentro do ISO. Sem isto o handle aberto
    /// não sobrevivia a um save/load (a tabela não guardava o caminho).
    reopen: Reopen,
    /// Referências vivas: 1 do handle do guest + 1 por file mapping
    /// e por view aberta sobre ele. `CloseHandle(file)` com mapping
    /// vivo NÃO fecha o arquivo (semântica do Windows: o mapping
    /// mantém o arquivo aberto até a última view sair).
    refs: u32,
}

/// Receita de reabertura de um arquivo aberto (savestate).
#[derive(Debug, Clone)]
enum Reopen {
    Host { path: PathBuf, writable: bool },
    Iso { path: String },
}

struct FindState {
    handle: u32,
    entries: Vec<FindEntry>,
    index: usize,
}

/// Tabela de arquivos e caminhos virtuais.
pub struct FileTable {
    /// Raiz do jogo no host (vira `C:\`). `None` quando a raiz é um ISO.
    pub game_root: Option<PathBuf>,
    /// ISO montado como raiz do jogo (em vez de um diretório do host).
    /// Quando presente, as leituras vêm do ISO e as escritas vão para
    /// `write_root`.
    iso: Option<Rc<IsoImage>>,
    /// Diretório do exe dentro do ISO (ex.: `"Data"`), `""` = raiz do ISO.
    /// É o equivalente, no ISO, ao `game_root` do diretório extraído
    /// (a pasta que contém o exe).
    iso_exe_dir: String,
    /// Diretório de trabalho para escritas quando a raiz é um ISO (o ISO
    /// é somente leitura). Criado pelo chamador (CLI/JNI) sob o temp do
    /// sistema; `None` = sem escrita (toda escrita falha).
    write_root: Option<PathBuf>,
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
    /// Para raiz ISO, o índice cobre o ISO INTEIRO (não só o exe dir):
    /// é um superconjunto do comportamento extraído e só ajuda.
    basename_index: Option<HashMap<String, Vec<Resolved>>>,
    /// Cache `caminho (minúsculo) -> resolução final` (direta ou via
    /// fallback) p/ aberturas repetidas: resolve = stat/read_dir por
    /// componente + varredura do fallback, e o jogo reabre os mesmos
    /// arquivos (sons/texturas) por frame. Invalidado junto com o
    /// índice por basename (raiz muda, arquivo criado/removido).
    resolve_cache: std::cell::RefCell<HashMap<String, Option<Resolved>>>,
    /// Overrides de atributos (`SetFileAttributesA`): caminho do host
    /// resolvido -> atributos. Lido de volta por `attributes` e
    /// `metadata_of`. A chave é o caminho do host (a resolução é
    /// case-insensitive, então duas grafias do mesmo arquivo caem no
    /// mesmo override).
    attr_overrides: HashMap<PathBuf, u32>,
    /// Overrides de atributos para arquivos do ISO (chave: caminho ISO
    /// minúsculo, com `/`).
    iso_attr_overrides: HashMap<String, u32>,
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
            iso: None,
            iso_exe_dir: String::new(),
            write_root: None,
            cwd: "C:\\".to_string(),
            files: Vec::new(),
            finds: Vec::new(),
            next_handle: 0x2000,
            basename_index: None,
            resolve_cache: std::cell::RefCell::new(HashMap::new()),
            attr_overrides: HashMap::new(),
            iso_attr_overrides: HashMap::new(),
        }
    }

    /// Cópia rasa p/ savestate: mesma raiz/ISO/write_root/cwd, sem
    /// arquivos abertos — o load restaura nela e só troca a tabela
    /// viva se tudo reabrir (transacional).
    pub fn clone_shallow(&self) -> Self {
        Self {
            game_root: self.game_root.clone(),
            iso: self.iso.clone(),
            iso_exe_dir: self.iso_exe_dir.clone(),
            write_root: self.write_root.clone(),
            cwd: self.cwd.clone(),
            files: Vec::new(),
            finds: Vec::new(),
            next_handle: self.next_handle,
            basename_index: None,
            resolve_cache: std::cell::RefCell::new(HashMap::new()),
            attr_overrides: self.attr_overrides.clone(),
            iso_attr_overrides: self.iso_attr_overrides.clone(),
        }
    }

    /// Define a raiz do jogo (diretório que contém o exe).
    pub fn set_root(&mut self, root: PathBuf) {
        self.cwd = "C:\\".to_string();
        self.game_root = Some(root);
        self.iso = None;
        self.iso_exe_dir = String::new();
        self.write_root = None;
        self.basename_index = None;
        self.resolve_cache.borrow_mut().clear();
        self.iso_attr_overrides.clear();
    }

    /// Monta um ISO como raiz do jogo (em vez de um diretório do host).
    ///
    /// `exe_dir` é o diretório do exe dentro do ISO (ex.: `"Data"`, `""`
    /// = raiz do ISO): a resolução de caminhos é relativa a ele, igual ao
    /// `game_root` do diretório extraído (a pasta que contém o exe).
    /// `write_root` é o diretório de trabalho para escritas (o ISO é
    /// somente leitura): arquivos criados pelo jogo vão para lá.
    pub fn set_iso_root(&mut self, iso: IsoImage, exe_dir: &str, write_root: PathBuf) {
        self.cwd = "C:\\".to_string();
        self.game_root = None;
        self.iso = Some(Rc::new(iso));
        self.iso_exe_dir = exe_dir.replace('\\', "/").trim_matches('/').to_string();
        self.write_root = Some(write_root);
        self.basename_index = None;
        self.resolve_cache.borrow_mut().clear();
        self.attr_overrides.clear();
        self.iso_attr_overrides.clear();
    }

    /// `true` se a raiz do jogo é um ISO montado.
    pub fn is_iso(&self) -> bool {
        self.iso.is_some()
    }

    /// Rótulo do volume do ISO montado, ou `None` sem ISO.
    pub fn iso_volume_label(&self) -> Option<String> {
        self.iso.as_ref().map(|i| i.volume_label().to_string())
    }

    /// Resolve um caminho Windows para um caminho do host (sem caixa).
    /// Para raiz ISO devolve `None` (não há caminho no host); use
    /// `resolve_any` / `read_file_bytes` para arquivos do ISO.
    pub fn resolve(&self, win_path: &str) -> Option<PathBuf> {
        match self.resolve_any(win_path)? {
            Resolved::Host(p) => Some(p),
            Resolved::Iso(_) => None,
        }
    }

    /// Resolve um caminho Windows (sem caixa) para o host ou para o ISO.
    /// Relativo ao diretório do exe (`game_root` ou `iso_exe_dir`); para
    /// o ISO, tenta o exe dir primeiro e a raiz do ISO depois.
    /// Resolve componentes sob o `write_root` (overlay de escrita do
    /// disco montado), sem diferenciar caixa. É o copy-on-write do ISO:
    /// o que o instalador/jogo escreveu (diretórios criados, arquivos
    /// copiados, `.ini` gerados) sombreia o conteúdo do disco para
    /// LEITURA também — sem isto, um instalador que cria um arquivo e
    /// depois o relê (ou enumera a pasta que acabou de criar) enxergava
    /// só o disco intocado e falhava. `None` fora do modo ISO ou se o
    /// caminho não existir no overlay.
    fn overlay_resolve(&self, comps: &[String]) -> Option<PathBuf> {
        if self.iso.is_none() {
            return None;
        }
        let root = self.write_root.as_ref()?;
        let mut cur = root.clone();
        for comp in comps {
            cur = resolve_case_insensitive(&cur, comp)?;
        }
        Some(cur)
    }

    /// Resolução final cacheada (direta `resolve_any` ou fallback por
    /// nome simples/sufixo), como a abertura de leitura histórica.
    /// `None` também é cacheado (arquivo ausente sondado toda hora não
    /// repete a varredura do fallback); quem cria/remove arquivo limpa
    /// o cache junto com o índice por basename.
    fn resolve_final(&mut self, win_path: &str) -> Option<Resolved> {
        let key = win_path.to_ascii_lowercase();
        if let Some(v) = self.resolve_cache.borrow().get(&key) {
            return v.clone();
        }
        let r = self
            .resolve_any(win_path)
            .or_else(|| self.fallback_bare_name(win_path))
            .or_else(|| self.fallback_suffix(win_path));
        self.resolve_cache.borrow_mut().insert(key, r.clone());
        r
    }

    fn resolve_any(&self, win_path: &str) -> Option<Resolved> {
        let comps = normalize_comps(win_path);
        if let Some(iso) = &self.iso {
            if comps.is_empty() {
                // A raiz do exe dir (ou a raiz do ISO).
                let dir = if self.iso_exe_dir.is_empty() {
                    String::new()
                } else {
                    self.iso_exe_dir.clone()
                };
                return Some(Resolved::Iso(dir));
            }
            // Overlay de escrita primeiro (copy-on-write): arquivo que
            // o instalador/jogo escreveu sombreia o do disco.
            if let Some(p) = self.overlay_resolve(&comps) {
                return Some(Resolved::Host(p));
            }
            // Relativo ao exe dir.
            let mut rel = self.iso_exe_dir.clone();
            for c in &comps {
                if !rel.is_empty() {
                    rel.push('/');
                }
                rel.push_str(c);
            }
            if let Some(f) = iso.find(&rel) {
                return Some(Resolved::Iso(f.path.clone()));
            }
            // Relativo à raiz do ISO.
            let rel2 = comps.join("/");
            if let Some(f) = iso.find(&rel2) {
                return Some(Resolved::Iso(f.path.clone()));
            }
            return None;
        }
        let root = self.game_root.as_ref()?;
        let mut cur = root.clone();
        for comp in &comps {
            cur = resolve_case_insensitive(&cur, comp)?;
        }
        Some(Resolved::Host(cur))
    }

    /// Resolve um caminho Windows (sem caixa) relativo APENAS ao
    /// diretório do exe (sem cair para a raiz do ISO). Para o carregador
    /// de DLLs: o jogo carrega DLLs do seu diretório de instalação; a raiz
    /// do disco traz redist de sistema (`msvcrt.dll`, `dsetup.dll`) que
    /// NÃO pode ser carregada — o emulador já fornece o HLE dessas DLLs
    /// (ver `in_game_scope`). No host é igual a `resolve_any` (a raiz do
    /// host já é o jogo).
    fn resolve_exe_dir(&self, win_path: &str) -> Option<Resolved> {
        let comps = normalize_comps(win_path);
        if let Some(iso) = &self.iso {
            if comps.is_empty() {
                return Some(Resolved::Iso(self.iso_exe_dir.clone()));
            }
            // Overlay (arquivos instalados no workdir) vale como
            // "diretório do exe": é a instalação em cima do disco.
            if let Some(p) = self.overlay_resolve(&comps) {
                return Some(Resolved::Host(p));
            }
            let mut rel = self.iso_exe_dir.clone();
            for c in &comps {
                if !rel.is_empty() {
                    rel.push('/');
                }
                rel.push_str(c);
            }
            if let Some(f) = iso.find(&rel) {
                return Some(Resolved::Iso(f.path.clone()));
            }
            return None;
        }
        // Host: resolve_any já é restrito à raiz do jogo.
        self.resolve_any(win_path)
    }

    /// Lê os bytes de um arquivo por caminho Windows (relativo à raiz).
    /// Funciona para raiz de diretório e para ISO (com fallback por nome
    /// simples/sufixo). Usado pelo carregador de DLLs do guest.
    pub fn read_file_bytes(&mut self, win_path: &str) -> Option<Vec<u8>> {
        match self.resolve_final(win_path)? {
            Resolved::Host(p) => std::fs::read(p).ok(),
            Resolved::Iso(p) => self.iso.as_ref()?.read_file(&p),
        }
    }

    /// Lê os bytes de um arquivo por caminho Windows, restrito ao
    /// diretório do exe (para o carregador de DLLs do guest). No host é
    /// igual a `read_file_bytes`; no ISO não cai para a raiz do disco nem
    /// para o fallback fora do exe dir — a raiz do disco traz redist de
    /// sistema que o HLE já fornece e que não pode ser carregada.
    pub fn read_file_bytes_exe_dir(&mut self, win_path: &str) -> Option<Vec<u8>> {
        match self.resolve_exe_dir(win_path) {
            Some(Resolved::Host(p)) => std::fs::read(p).ok(),
            Some(Resolved::Iso(p)) => self.iso.as_ref()?.read_file(&p),
            None => {
                let r = self
                    .fallback_bare_name(win_path)
                    .or_else(|| self.fallback_suffix(win_path))?;
                match r {
                    Resolved::Host(p) => std::fs::read(p).ok(),
                    Resolved::Iso(p) => self.iso.as_ref()?.read_file(&p),
                }
            }
        }
    }

    /// Caminho do host para a raiz.
    pub fn root(&self) -> Option<&Path> {
        self.game_root.as_deref()
    }

    /// Abre um arquivo, devolvendo um handle (0 em falha).
    ///
    /// Leitura vem da raiz do jogo (diretório do host ou ISO montado).
    /// Escrita/criação num ISO vai para o `write_root` (o ISO é somente
    /// leitura) e nunca toca no `.iso`.
    pub fn open(&mut self, win_path: &str, write: bool, create: bool, truncate: bool) -> u32 {
        let trace = std::env::var("EMU_FILE_TRACE").is_ok();
        // Escrita/criação: no ISO vai para o write_root; no host, o
        // comportamento antigo.
        if write || create {
            if self.iso.is_some() {
                return self.open_for_write_iso(win_path, create, truncate, trace);
            }
            // (host: cai no fluxo abaixo, que já trata write/create)
        }
        // Leitura: resolução final cacheada (direta ou fallback).
        // Escrita mantém a resolução direta histórica (sem fallback,
        // senão escreveria no arquivo achado pelo fallback).
        let resolved = if write {
            self.resolve_any(win_path)
        } else {
            self.resolve_final(win_path)
        };
        let resolved = match resolved {
            Some(r) => r,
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
        self.open_resolved(resolved, write, create, truncate, trace)
    }

    /// Abre um caminho já resolvido (host ou ISO), devolvendo um handle.
    /// No host, respeita `write`/`create`/`truncate`; no ISO, só leitura
    /// (escrita num ISO vai por `open_for_write_iso`).
    fn open_resolved(
        &mut self,
        resolved: Resolved,
        write: bool,
        create: bool,
        truncate: bool,
        trace: bool,
    ) -> u32 {
        match resolved {
            Resolved::Host(path) => {
                if trace {
                    eprintln!("[file] open -> {}", path.display());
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
                        self.files.push(OpenFile {
                            handle,
                            file: OpenFileData::Host(file),
                            reopen: Reopen::Host {
                                path: path.clone(),
                                writable: write || create,
                            },
                            refs: 1,
                        });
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
            Resolved::Iso(iso_path) => {
                if trace {
                    eprintln!("[file] open (iso) -> {iso_path}");
                }
                match self.iso.as_ref().and_then(|i| i.read_file(&iso_path)) {
                    Some(bytes) => {
                        let handle = self.alloc();
                        self.files.push(OpenFile {
                            handle,
                            file: OpenFileData::Iso(Cursor::new(bytes)),
                            reopen: Reopen::Iso {
                                path: iso_path.clone(),
                            },
                            refs: 1,
                        });
                        handle
                    }
                    None => 0,
                }
            }
        }
    }

    /// Abertura para escrita/criação quando a raiz é um ISO: resolve o
    /// caminho sob o `write_root` (cria os diretórios pais) e abre o
    /// arquivo do host. `None` (sem write_root) = falha.
    /// Copy-on-write: se o arquivo existe no ISO mas não no workdir,
    /// copia o conteúdo do ISO para o workdir antes de abrir (o jogo
    /// pode modificar os próprios arquivos; as mudanças ficam no
    /// workdir, o `.iso` nunca é tocado).
    fn open_for_write_iso(
        &mut self,
        win_path: &str,
        create: bool,
        truncate: bool,
        trace: bool,
    ) -> u32 {
        let path = match self.resolve_for_write(win_path) {
            Some(p) => p,
            None => return 0,
        };
        if trace {
            eprintln!("[file] open (escrita -> workdir) {win_path:?} -> {}", path.display());
        }
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if !path.exists() {
            if let Some(Resolved::Iso(iso_path)) = self.resolve_any(win_path) {
                if let Some(bytes) = self.iso.as_ref().and_then(|i| i.read_file(&iso_path)) {
                    let _ = std::fs::write(&path, &bytes);
                }
            }
        }
        // O workdir mudou: o índice por basename pode estar velho.
        self.basename_index = None;
        self.resolve_cache.borrow_mut().clear();
        let mut opts = std::fs::OpenOptions::new();
        opts.read(true).write(true).create(create);
        if truncate {
            opts.truncate(true);
        }
        match opts.open(&path) {
            Ok(file) => {
                let handle = self.alloc();
                self.files.push(OpenFile {
                    handle,
                    file: OpenFileData::Host(file),
                    reopen: Reopen::Host {
                        path: path.clone(),
                        writable: true,
                    },
                    refs: 1,
                });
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
    /// Num ISO, cria sob o `write_root`.
    pub fn create_new(&mut self, win_path: &str) -> u32 {
        self.basename_index = None;
        self.resolve_cache.borrow_mut().clear();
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
                self.files.push(OpenFile {
                    handle,
                    file: OpenFileData::Host(file),
                    reopen: Reopen::Host {
                        path: path.clone(),
                        writable: true,
                    },
                    refs: 1,
                });
                handle
            }
            Err(_) => 0,
        }
    }

    /// Resolve um caminho para escrita (cria a árvore de diretórios faltantes).
    /// Num ISO, resolve sob o `write_root` (o ISO é somente leitura).
    fn resolve_for_write(&self, win_path: &str) -> Option<PathBuf> {
        let comps = normalize_comps(win_path);
        if self.iso.is_some() {
            let root = self.write_root.as_ref()?;
            let mut cur = root.clone();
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
            return Some(cur);
        }
        let root = self.game_root.as_ref()?;
        let mut cur = root.clone();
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

    /// Um caminho resolvido está no escopo do jogo (vale para o fallback
    /// por basename/sufixo). No host, toda a árvore é o jogo. No ISO, só
    /// a subárvore do diretório do exe é o jogo: a raiz do disco traz
    /// redist/instalador (`msvcrt.dll`, `dsetup.dll`, `dsetup32.dll`) que
    /// NÃO pode ser carregada — o emulador já fornece o HLE dessas DLLs
    /// de sistema, e carregar a cópia real do disco quebra o jogo (a
    /// `msvcrt.dll` do disco importa `GetCommandLineW`, que o HLE não
    /// implementa). Arquivos do workdir (host) sempre valem.
    fn in_game_scope(&self, r: &Resolved) -> bool {
        if self.iso.is_none() {
            return true;
        }
        match r {
            Resolved::Host(_) => true,
            Resolved::Iso(p) => {
                if self.iso_exe_dir.is_empty() {
                    return true; // exe na raiz: o disco inteiro é o jogo
                }
                let prefix = format!("{}/", self.iso_exe_dir.to_ascii_lowercase());
                p.to_ascii_lowercase().starts_with(&prefix)
            }
        }
    }

    /// Componentes do caminho relativo à RAIZ DO JOGO (para o casamento
    /// por sufixo do fallback). No host, relativo à `game_root`; no ISO,
    /// relativo ao diretório do exe — a "raiz" do jogo é o exe dir, não a
    /// raiz do disco. Sem isso, um arquivo no exe dir (`Data/osr.ini`)
    /// teria 2 componentes e a regra do sufixo de comprimento 1 ("só vale
    /// na raiz do jogo") nunca casaria no ISO — o Batman pede
    /// `C:\game\osr.ini` e o arquivo está no exe dir como `osr.ini`.
    fn rel_comps_game(&self, r: &Resolved) -> Vec<String> {
        match r {
            Resolved::Host(_) => r.rel_comps(self.game_root.as_deref()),
            Resolved::Iso(p) => {
                let lower = p.to_ascii_lowercase();
                let stripped = if self.iso_exe_dir.is_empty() {
                    lower.as_str()
                } else {
                    let prefix = format!("{}/", self.iso_exe_dir.to_ascii_lowercase());
                    lower.strip_prefix(&prefix).unwrap_or(&lower)
                };
                stripped
                    .split('/')
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .collect()
            }
        }
    }

    /// Fallback para abertura por nome simples: devolve o caminho do host
    /// quando `win_path` é um nome puro (um único componente, ex.
    /// "/effectstextures.txd") e existe EXATAMENTE UM arquivo com esse nome
    /// (sem diferenciar caixa) em toda a árvore sob a raiz do jogo.
    /// Devolve `None` para caminhos com diretório, nomes ausentes ou
    /// ambíguos (dois ou mais arquivos com o mesmo nome).
    fn fallback_bare_name(&mut self, win_path: &str) -> Option<Resolved> {
        let name = bare_name(win_path)?;
        let key = name.to_ascii_lowercase();
        // Clona o vetor (encerra o empréstimo do índice) antes de filtrar
        // por escopo, que pede `&self`.
        let hits: Vec<Resolved> = self
            .ensure_basename_index()
            .get(&key)
            .cloned()
            .unwrap_or_default();
        // No ISO, só vale o que está sob o diretório do exe (ver
        // `in_game_scope`): a raiz do disco traz redist de sistema.
        let hits: Vec<Resolved> = hits
            .into_iter()
            .filter(|r| self.in_game_scope(r))
            .collect();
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
    fn fallback_suffix(&mut self, win_path: &str) -> Option<Resolved> {
        let comps = normalize_comps(win_path);
        let comps: Vec<String> = comps.iter().map(|c| c.to_ascii_lowercase()).collect();
        if comps.len() < 2 {
            return None; // nome simples: fallback_bare_name cobre
        }
        let hits = self
            .ensure_basename_index()
            .get(&comps[comps.len() - 1])?
            .clone();
        // No ISO, só vale o que está sob o diretório do exe (ver
        // `in_game_scope`): a raiz do disco traz redist de sistema.
        let hits: Vec<Resolved> = hits
            .iter()
            .filter(|r| self.in_game_scope(r))
            .cloned()
            .collect();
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
            for cand in &hits {
                // Relativo à raiz do jogo (no ISO, relativo ao exe dir).
                let rel_comps = self.rel_comps_game(cand);
                // Sufixo de comprimento 1 (só o basename) só vale quando o
                // arquivo está na RAIZ do jogo: é o caso do Batman
                // (`C:\game\osr.ini` -> `osr.ini` na raiz). Sem isso, um
                // pedido com diretório errado (`outro/x.txt`) casaria
                // `sub/x.txt` pelo basename — os testes
                // `fallback_nao_aplica_com_diretorio` e
                // `fallback_sufixo_parcial_nao_casa` proíbem isso.
                // Para raiz ISO, a "raiz" é o exe dir: o basename único
                // resolve quando o arquivo está no exe dir.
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
    fn ensure_basename_index(&mut self) -> &HashMap<String, Vec<Resolved>> {
        if self.basename_index.is_none() {
            let mut index: HashMap<String, Vec<Resolved>> = HashMap::new();
            if let Some(iso) = self.iso.clone() {
                // Overlay primeiro: arquivos do workdir (instalados)
                // entram no índice e sombreiam o arquivo do disco de
                // mesmo caminho relativo (sem isto o fallback por nome
                // contaria os dois e desistiria por ambiguidade).
                let mut overlay_rel: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                if let Some(wr) = self.write_root.clone() {
                    let mut host_index: HashMap<String, Vec<Resolved>> = HashMap::new();
                    collect_files(&wr, &mut host_index);
                    for (name, hits) in host_index {
                        for h in hits {
                            if let Resolved::Host(p) = &h {
                                if let Ok(rel) = p.strip_prefix(&wr) {
                                    overlay_rel.insert(
                                        rel.to_string_lossy()
                                            .replace('\\', "/")
                                            .to_ascii_lowercase(),
                                    );
                                }
                            }
                            index.entry(name.clone()).or_default().push(h);
                        }
                    }
                }
                // Raiz ISO: indexa o ISO inteiro (menos o sombreado).
                let exe_prefix = if self.iso_exe_dir.is_empty() {
                    String::new()
                } else {
                    format!("{}/", self.iso_exe_dir.to_ascii_lowercase())
                };
                for f in iso.list_files() {
                    if f.is_dir {
                        continue;
                    }
                    let lower_path = f.path.to_ascii_lowercase();
                    let guest_rel = lower_path
                        .strip_prefix(&exe_prefix)
                        .unwrap_or(&lower_path);
                    if overlay_rel.contains(guest_rel) || overlay_rel.contains(&lower_path) {
                        continue;
                    }
                    let name = f
                        .path
                        .rsplit('/')
                        .next()
                        .unwrap_or(&f.path)
                        .to_ascii_lowercase();
                    index
                        .entry(name)
                        .or_default()
                        .push(Resolved::Iso(f.path.clone()));
                }
            } else if let Some(root) = self.game_root.clone() {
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
        match &mut f.file {
            OpenFileData::Host(file) => match file.read(&mut buf) {
                Ok(n) => {
                    buf.truncate(n);
                    Some(buf)
                }
                Err(_) => None,
            },
            OpenFileData::Iso(cursor) => match cursor.read(&mut buf) {
                Ok(n) => {
                    buf.truncate(n);
                    Some(buf)
                }
                Err(_) => None,
            },
        }
    }

    /// Escreve bytes num handle. Arquivos do ISO são somente leitura
    /// (devolve `None`).
    pub fn write(&mut self, handle: u32, data: &[u8]) -> Option<usize> {
        let f = self.files.iter_mut().find(|f| f.handle == handle)?;
        match &mut f.file {
            OpenFileData::Host(file) => file.write(data).ok(),
            OpenFileData::Iso(_) => None,
        }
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
        match &mut f.file {
            OpenFileData::Host(file) => file.seek(pos).ok().map(|p| p as u32),
            OpenFileData::Iso(cursor) => cursor.seek(pos).ok().map(|p| p as u32),
        }
    }

    /// Posição atual do ponteiro.
    pub fn tell(&mut self, handle: u32) -> Option<u32> {
        let f = self.files.iter_mut().find(|f| f.handle == handle)?;
        match &mut f.file {
            OpenFileData::Host(file) => file.stream_position().ok().map(|p| p as u32),
            OpenFileData::Iso(cursor) => Some(cursor.position() as u32),
        }
    }

    /// Tamanho do arquivo.
    pub fn size(&mut self, handle: u32) -> Option<u32> {
        let f = self.files.iter_mut().find(|f| f.handle == handle)?;
        match &f.file {
            OpenFileData::Host(file) => file.metadata().ok().map(|m| m.len() as u32),
            OpenFileData::Iso(cursor) => Some(cursor.get_ref().len() as u32),
        }
    }

    /// Lê o conteúdo **completo** do arquivo de um handle (sem alterar a
    /// posição lógica para o chamador): usado pelo `CreateFileMappingA`.
    pub fn read_all(&mut self, handle: u32) -> Option<Vec<u8>> {
        let f = self.files.iter_mut().find(|f| f.handle == handle)?;
        match &mut f.file {
            OpenFileData::Host(file) => {
                let mut buf = Vec::new();
                let saved = file.stream_position().ok()?;
                file.seek(SeekFrom::Start(0)).ok()?;
                file.read_to_end(&mut buf).ok()?;
                let _ = file.seek(SeekFrom::Start(saved));
                Some(buf)
            }
            OpenFileData::Iso(cursor) => Some(cursor.get_ref().clone()),
        }
    }

    /// Move o ponteiro, posição 64 bits (`SetFilePointer` com high).
    pub fn seek64(&mut self, handle: u32, dist: i64, method: u32) -> Option<u64> {
        let f = self.files.iter_mut().find(|f| f.handle == handle)?;
        let pos = match method {
            0 => SeekFrom::Start(dist.max(0) as u64),
            1 => SeekFrom::Current(dist),
            2 => SeekFrom::End(dist),
            _ => return None,
        };
        match &mut f.file {
            OpenFileData::Host(file) => file.seek(pos).ok(),
            OpenFileData::Iso(cursor) => cursor.seek(pos).ok(),
        }
    }

    /// Tamanho 64 bits (`GetFileSize` com high dword).
    pub fn size64(&mut self, handle: u32) -> Option<u64> {
        let f = self.files.iter_mut().find(|f| f.handle == handle)?;
        match &f.file {
            OpenFileData::Host(file) => file.metadata().ok().map(|m| m.len()),
            OpenFileData::Iso(cursor) => Some(cursor.get_ref().len() as u64),
        }
    }

    /// Escreve em `offset` sem mover a posição lógica (coerência de
    /// view de file mapping, ACHADO-036). ISO = somente leitura.
    pub fn write_at(&mut self, handle: u32, offset: u64, data: &[u8]) -> Option<usize> {
        let f = self.files.iter_mut().find(|f| f.handle == handle)?;
        match &mut f.file {
            OpenFileData::Host(file) => {
                let saved = file.stream_position().ok()?;
                file.seek(SeekFrom::Start(offset)).ok()?;
                let n = file.write(data).ok()?;
                let _ = file.seek(SeekFrom::Start(saved));
                Some(n)
            }
            OpenFileData::Iso(_) => None,
        }
    }

    /// O caminho existe (host ou ISO)? Para disposições do CreateFile.
    pub fn exists(&mut self, win_path: &str) -> bool {
        // Mesmo alcance do `open` de leitura: resolução direta ou
        // fallback por nome simples/sufixo (ex.: "/effectstextures.txd"
        // do Antz vive num subdiretório). Sem isto, OPEN_EXISTING
        // recusava arquivo que o open antigo achava pelo fallback.
        self.resolve_final(win_path).is_some()
    }

    /// Trunca o arquivo no tamanho dado (`SetEndOfFile`). Arquivos do ISO
    /// são somente leitura (devolve `false`).
    pub fn set_end(&mut self, handle: u32) -> bool {
        let f = match self.files.iter_mut().find(|f| f.handle == handle) {
            Some(f) => f,
            None => return false,
        };
        match &mut f.file {
            OpenFileData::Host(file) => match file.stream_position() {
                Ok(pos) => file.set_len(pos).is_ok(),
                Err(_) => false,
            },
            OpenFileData::Iso(_) => false,
        }
    }

    /// Faz flush. Arquivos do ISO não têm nada para descarregar.
    pub fn flush(&mut self, handle: u32) -> bool {
        let f = match self.files.iter_mut().find(|f| f.handle == handle) {
            Some(f) => f,
            None => return false,
        };
        match &mut f.file {
            OpenFileData::Host(file) => file.flush().is_ok(),
            OpenFileData::Iso(_) => true,
        }
    }

    /// Fecha um handle (solta uma referência; o arquivo só fecha de
    /// verdade quando a última referência — mapping/view — sai).
    pub fn close(&mut self, handle: u32) -> bool {
        self.release(handle)
    }

    /// Retém o arquivo aberto (file mapping/view): `CloseHandle` do
    /// guest depois disto não o fecha. `false` se o handle não existe.
    pub fn retain(&mut self, handle: u32) -> bool {
        match self.files.iter_mut().find(|f| f.handle == handle) {
            Some(f) => {
                f.refs += 1;
                true
            }
            None => false,
        }
    }

    /// Solta uma referência retida; remove a entrada na última.
    pub fn release(&mut self, handle: u32) -> bool {
        let Some(pos) = self.files.iter().position(|f| f.handle == handle) else {
            return false;
        };
        self.files[pos].refs = self.files[pos].refs.saturating_sub(1);
        if self.files[pos].refs == 0 {
            self.files.remove(pos);
        }
        true
    }

    /// Atributos de um caminho (`GetFileAttributesA`). Um override de
    /// `set_attributes` vence os atributos do host.
    pub fn attributes(&self, win_path: &str) -> u32 {
        match self.resolve_any(win_path) {
            Some(Resolved::Host(p)) => {
                if let Some(&a) = self.attr_overrides.get(&p) {
                    return a;
                }
                host_attributes(&p)
            }
            Some(Resolved::Iso(p)) => {
                let key = p.to_ascii_lowercase();
                if let Some(&a) = self.iso_attr_overrides.get(&key) {
                    return a;
                }
                match self.iso.as_ref().and_then(|i| i.find(&p)) {
                    Some(f) => {
                        if f.is_dir {
                            0x10
                        } else {
                            0x80
                        }
                    }
                    None => u32::MAX,
                }
            }
            None => u32::MAX,
        }
    }

    /// Define os atributos de um caminho (`SetFileAttributesA`): guarda
    /// um override lido de volta por `attributes`/`metadata_of`. Só
    /// funciona se o caminho existir (o Windows falha para caminho
    /// inexistente, com ERROR_FILE_NOT_FOUND).
    pub fn set_attributes(&mut self, win_path: &str, attrs: u32) -> bool {
        match self.resolve_any(win_path) {
            Some(Resolved::Host(p)) => {
                self.attr_overrides.insert(p, attrs);
                true
            }
            Some(Resolved::Iso(p)) => {
                self.iso_attr_overrides
                    .insert(p.to_ascii_lowercase(), attrs);
                true
            }
            None => false,
        }
    }

    /// Metadados `(attributes, size_lo, size_hi)` de um caminho.
    pub fn metadata_of(&self, win_path: &str) -> Option<(u32, u32, u32)> {
        match self.resolve_any(win_path)? {
            Resolved::Host(p) => {
                let md = std::fs::metadata(&p).ok()?;
                let size = md.len();
                let attrs = self.attr_overrides.get(&p).copied().unwrap_or_else(|| {
                    if md.is_dir() {
                        0x10
                    } else {
                        0x80
                    }
                });
                Some((attrs, size as u32, (size >> 32) as u32))
            }
            Resolved::Iso(p) => {
                let f = self.iso.as_ref()?.find(&p)?;
                let attrs = self
                    .iso_attr_overrides
                    .get(&p.to_ascii_lowercase())
                    .copied()
                    .unwrap_or_else(|| if f.is_dir { 0x10 } else { 0x80 });
                Some((attrs, f.size as u32, (f.size >> 32) as u32))
            }
        }
    }

    /// Cria um diretório. Num ISO, cria sob o `write_root`.
    pub fn create_dir(&self, win_path: &str) -> bool {
        self.resolve_cache.borrow_mut().clear();
        match self.resolve_for_write(win_path) {
            Some(p) => std::fs::create_dir_all(p).is_ok(),
            None => false,
        }
    }

    /// Remove um arquivo. Num ISO, só remove arquivos criados no
    /// `write_root` (o ISO é somente leitura).
    pub fn remove(&self, win_path: &str) -> bool {
        self.resolve_cache.borrow_mut().clear();
        if self.iso.is_some() {
            let comps = normalize_comps(win_path);
            let root = match self.write_root.as_ref() {
                Some(r) => r,
                None => return false,
            };
            let mut cur = root.clone();
            for comp in &comps {
                match resolve_case_insensitive(&cur, comp) {
                    Some(c) => cur = c,
                    None => return false,
                }
            }
            return std::fs::remove_file(cur).is_ok();
        }
        match self.resolve(win_path) {
            Some(p) => std::fs::remove_file(p).is_ok(),
            None => false,
        }
    }

    /// Remove um diretório vazio (`RemoveDirectoryA`). Num ISO, só
    /// remove diretórios do overlay (`write_root`); no host, o
    /// diretório resolvido (falha se não estiver vazio, como no
    /// Windows, via `remove_dir` do `std`).
    pub fn remove_dir(&self, win_path: &str) -> bool {
        self.resolve_cache.borrow_mut().clear();
        if self.iso.is_some() {
            let comps = normalize_comps(win_path);
            let Some(root) = self.write_root.as_ref() else {
                return false;
            };
            let mut cur = root.clone();
            for comp in &comps {
                match resolve_case_insensitive(&cur, comp) {
                    Some(c) => cur = c,
                    None => return false,
                }
            }
            return std::fs::remove_dir(cur).is_ok();
        }
        match self.resolve(win_path) {
            Some(p) => std::fs::remove_dir(p).is_ok(),
            None => false,
        }
    }

    /// Inicia uma enumeração (`FindFirstFileA`).
    pub fn find_first(&mut self, pattern: &str) -> Option<(u32, FindEntry)> {
        let (dir_part, file_mask) = split_pattern(pattern);
        let dir = if dir_part.is_empty() {
            "\\".to_string()
        } else {
            dir_part
        };
        // Raiz ISO: enumera do disco MESCLADO com o overlay de escrita
        // (o instalador enumera as pastas que acabou de criar/extrair).
        if self.iso.is_some() {
            let comps = normalize_comps(&dir);
            // Diretório no disco: o resolvido (exe dir/raiz), ou a
            // reconstrução exe-dir+comps / comps se o dir só existir no
            // overlay (aí list_dir devolve vazio e só o overlay conta).
            let iso_dir: Option<String> = match self.resolve_any(&dir) {
                Some(Resolved::Iso(p)) => Some(p),
                Some(Resolved::Host(_)) => {
                    let mut rel = self.iso_exe_dir.clone();
                    for c in &comps {
                        if !rel.is_empty() {
                            rel.push('/');
                        }
                        rel.push_str(c);
                    }
                    if rel.is_empty() || self.iso.as_ref().is_some_and(|i| i.is_dir(&rel)) {
                        Some(rel)
                    } else if self.iso.as_ref().is_some_and(|i| i.is_dir(&comps.join("/"))) {
                        Some(comps.join("/"))
                    } else {
                        None
                    }
                }
                None => None,
            };
            let mut entries = Vec::new();
            let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
            // Overlay primeiro (sombreia o disco de mesmo nome).
            if let Some(host_dir) = self.overlay_resolve(&comps) {
                if let Ok(rd) = std::fs::read_dir(&host_dir) {
                    for e in rd.flatten() {
                        let name = e.file_name().to_string_lossy().into_owned();
                        if !wildcard_match(&file_mask, &name) {
                            continue;
                        }
                        if !seen.insert(name.to_ascii_lowercase()) {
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
            }
            if let (Some(iso), Some(iso_dir)) = (self.iso.as_ref(), &iso_dir) {
                for f in iso.list_dir(iso_dir) {
                    let name = f
                        .path
                        .rsplit('/')
                        .next()
                        .unwrap_or(&f.path)
                        .to_string();
                    if !wildcard_match(&file_mask, &name) {
                        continue;
                    }
                    if !seen.insert(name.to_ascii_lowercase()) {
                        continue;
                    }
                    entries.push(FindEntry {
                        name,
                        attributes: if f.is_dir { 0x10 } else { 0x20 },
                        size: f.size as u32,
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
            return Some((handle, first));
        }
        let dir = self.resolve(&dir)?;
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

/// Normaliza um caminho Windows para componentes (tira o drive, troca
/// `/` por `\`, tira as barras iniciais e os `.`).
fn normalize_comps(win_path: &str) -> Vec<String> {
    let mut p = win_path.replace('/', "\\");
    if p.len() >= 2 && p.as_bytes()[1] == b':' {
        p = p[2..].to_string();
    }
    let p = p.trim_start_matches('\\');
    p.split('\\')
        .filter(|s| !s.is_empty() && *s != ".")
        .map(|s| s.to_string())
        .collect()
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
fn collect_files(dir: &Path, index: &mut HashMap<String, Vec<Resolved>>) {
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
            index
                .entry(name)
                .or_default()
                .push(Resolved::Host(entry.path()));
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

    /// Monta um ISO mínimo com `Data/Game.exe` (4 bytes "MZ.."), `Data/osr.ini`
    /// ("OSR!") e `Readme.txt` na raiz ("Hello"). Devolve (caminho do ISO,
    /// diretório de trabalho para escritas).
    fn iso_for_table(tag: &str) -> (PathBuf, PathBuf) {
        use std::io::Write;
        let sector = 2048usize;
        let mut img = vec![0u8; 26 * sector];
        // PVD (setor 16): raiz LBA 20.
        let pvd = 16 * sector;
        img[pvd] = 1;
        img[pvd + 1..pvd + 6].copy_from_slice(b"CD001");
        img[pvd + 6] = 1;
        img[pvd + 40..pvd + 44].copy_from_slice(b"TEST");
        write_rec(&mut img, pvd + 156, 20, 2048, 0x02, &[0]);
        // Terminador (setor 17).
        let term = 17 * sector;
        img[term] = 255;
        img[term + 1..term + 6].copy_from_slice(b"CD001");
        img[term + 6] = 1;
        // Raiz (setor 20): ".", "..", "DATA" (dir LBA 21), "README.TXT;1" (LBA 23).
        let root = 20 * sector;
        let mut pos = root;
        pos += write_rec(&mut img, pos, 20, 2048, 0x02, &[0]);
        pos += write_rec(&mut img, pos, 20, 2048, 0x02, &[1]);
        pos += write_rec(&mut img, pos, 21, 2048, 0x02, b"DATA");
        pos += write_rec(&mut img, pos, 23, 5, 0x00, b"README.TXT;1");
        let _ = pos;
        // Data/ (setor 21): ".", "..", "GAME.EXE;1" (LBA 22, 4 bytes),
        // "OSR.INI;1" (LBA 24, 4 bytes).
        let data_dir = 21 * sector;
        let mut pos = data_dir;
        pos += write_rec(&mut img, pos, 21, 2048, 0x02, &[0]);
        pos += write_rec(&mut img, pos, 20, 2048, 0x02, &[1]);
        pos += write_rec(&mut img, pos, 22, 4, 0x00, b"GAME.EXE;1");
        pos += write_rec(&mut img, pos, 24, 4, 0x00, b"OSR.INI;1");
        let _ = pos;
        img[22 * sector..22 * sector + 4].copy_from_slice(b"MZ\x90\x00");
        img[23 * sector..23 * sector + 5].copy_from_slice(b"Hello");
        img[24 * sector..24 * sector + 4].copy_from_slice(b"OSR!");
        let iso_path = std::env::temp_dir().join(format!("emu-table-iso-{tag}-{}.iso", std::process::id()));
        let mut f = File::create(&iso_path).unwrap();
        f.write_all(&img).unwrap();
        let work = std::env::temp_dir().join(format!("emu-table-work-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work).unwrap();
        (iso_path, work)
    }

    fn write_rec(buf: &mut [u8], at: usize, lba: u32, size: u32, flags: u8, name: &[u8]) -> usize {
        let rec_len = 33 + name.len();
        buf[at] = rec_len as u8;
        buf[at + 2..at + 6].copy_from_slice(&lba.to_le_bytes());
        buf[at + 10..at + 14].copy_from_slice(&size.to_le_bytes());
        buf[at + 25] = flags;
        buf[at + 32] = name.len() as u8;
        buf[at + 33..at + 33 + name.len()].copy_from_slice(name);
        rec_len
    }

    /// ISO montado: leitura vem do ISO (relativa ao exe dir `Data`),
    /// case-insensitive, com fallback por basename para a raiz do ISO.
    #[test]
    fn iso_montado_leitura() {
        let (iso_path, work) = iso_for_table("leitura");
        let iso = IsoImage::open(&iso_path).unwrap();
        let mut table = FileTable::new();
        table.set_iso_root(iso, "Data", work.clone());
        assert!(table.is_iso());
        assert_eq!(table.iso_volume_label().as_deref(), Some("TEST"));
        // Relativo ao exe dir (Data/): Game.exe e osr.ini.
        let h = table.open("Game.exe", false, false, false);
        assert_ne!(h, 0);
        assert_eq!(table.read(h, 16).unwrap(), b"MZ\x90\x00");
        assert_eq!(table.size(h), Some(4));
        let h2 = table.open("C:\\OSR.INI", false, false, false);
        assert_ne!(h2, 0);
        assert_eq!(table.read(h2, 16).unwrap(), b"OSR!");
        // Fallback por basename: Readme.txt está na RAIZ do ISO, fora do
        // exe dir — o índice do ISO cobre o disco inteiro.
        let h3 = table.open("/readme.txt", false, false, false);
        assert_ne!(h3, 0);
        assert_eq!(table.read(h3, 16).unwrap(), b"Hello");
        // read_file_bytes (usado pelo carregador de DLLs).
        assert_eq!(table.read_file_bytes("game.exe").unwrap(), b"MZ\x90\x00");
        // Metadados e atributos.
        assert_eq!(table.metadata_of("Game.exe").unwrap().1, 4);
        assert_eq!(table.attributes("Game.exe"), 0x80);
        assert_eq!(table.attributes("Data"), 0x10);
        // find_first no ISO.
        let (fh, first) = table.find_first("C:\\*.exe").unwrap();
        assert_eq!(first.name, "GAME.EXE");
        assert!(table.find_next(fh).is_none());
        let _ = std::fs::remove_file(&iso_path);
        let _ = std::fs::remove_dir_all(&work);
    }

    /// O Batman pede `C:\game\osr.ini` (diretório de instalação) mas o
    /// arquivo está no exe dir como `osr.ini`: o fallback por sufixo de
    /// comprimento 1 tem que casar no ISO (a "raiz" do jogo é o exe dir).
    /// Sem isso o jogo não lê o `osr.ini`, não sabe o renderer e cai no
    /// OpenGL (`opengl32.dll!glGetString` não implementado).
    #[test]
    fn iso_fallback_sufixo_osr_ini() {
        let (iso_path, work) = iso_for_table("osr-ini");
        let iso = IsoImage::open(&iso_path).unwrap();
        let mut table = FileTable::new();
        table.set_iso_root(iso, "Data", work.clone());
        let h = table.open("C:\\game\\osr.ini", false, false, false);
        assert_ne!(h, 0);
        assert_eq!(table.read(h, 16).unwrap(), b"OSR!");
        let _ = std::fs::remove_file(&iso_path);
        let _ = std::fs::remove_dir_all(&work);
    }

    /// DLLs não carregam redist da raiz do disco: `read_file_bytes_exe_dir`
    /// (usado pelo carregador de DLLs) só resolve sob o diretório do exe.
    /// Um arquivo na raiz do ISO (fora do exe dir) NÃO é achado por ele —
    /// é o caso da `msvcrt.dll`/`dsetup.dll` do Batman, que ficam na raiz
    /// do disco e que o HLE já fornece. Já `read_file_bytes` (dados) ainda
    /// acha a raiz pela resolução primária.
    #[test]
    fn iso_dll_nao_carrega_redist_da_raiz() {
        let (iso_path, work) = iso_for_table("dll-raiz");
        let iso = IsoImage::open(&iso_path).unwrap();
        let mut table = FileTable::new();
        table.set_iso_root(iso, "Data", work.clone());
        // Sob o exe dir: acha.
        assert_eq!(
            table.read_file_bytes_exe_dir("game.exe").unwrap(),
            b"MZ\x90\x00"
        );
        // Na raiz do ISO (fora do exe dir): NÃO acha (redist de sistema).
        assert!(table.read_file_bytes_exe_dir("readme.txt").is_none());
        // Mas a leitura de dados pela resolução primária ainda acha a raiz.
        assert_eq!(table.read_file_bytes("readme.txt").unwrap(), b"Hello");
        let _ = std::fs::remove_file(&iso_path);
        let _ = std::fs::remove_dir_all(&work);
    }

    /// ISO montado: escrita vai para o workdir, nunca para o `.iso`.
    #[test]
    fn iso_montado_escrita_vai_para_workdir() {
        let (iso_path, work) = iso_for_table("escrita");
        let iso = IsoImage::open(&iso_path).unwrap();
        let mut table = FileTable::new();
        table.set_iso_root(iso, "Data", work.clone());
        let h = table.open("savegame.dat", true, true, false);
        assert_ne!(h, 0);
        assert_eq!(table.write(h, b"SAVE").unwrap(), 4);
        assert!(table.close(h));
        // O arquivo existe no workdir, não no ISO.
        assert!(work.join("savegame.dat").exists());
        assert_eq!(std::fs::read(work.join("savegame.dat")).unwrap(), b"SAVE");
        // E o ISO continua intacto (só leitura: não dá para escrever nele).
        // (Antes de qualquer escrita: o handle vem do ISO e é imutável.
        // Depois do copy-on-write o arquivo vive no workdir como host e
        // se comporta como host — ver o teste de overlay abaixo.)
        let h3 = table.open("Game.exe", false, false, false);
        assert_ne!(h3, 0);
        assert_eq!(table.write(h3, b"X"), None);
        assert!(!table.set_end(h3));
        let h2 = table.open("Game.exe", true, false, false);
        assert_ne!(h2, 0, "abrir para escrita um arquivo do ISO cai no workdir");
        let _ = std::fs::remove_file(&iso_path);
        let _ = std::fs::remove_dir_all(&work);
    }

    /// Overlay: o que o instalador escreve no workdir pode ser RELIDO
    /// (só leitura), tem metadados/atributos e aparece na enumeração
    /// mesclada com o disco. Antes, `resolve_any` só olhava o ISO e um
    /// arquivo recém-criado sumia para a leitura seguinte.
    #[test]
    fn iso_overlay_leitura_e_enumeracao() {
        let (iso_path, work) = iso_for_table("overlay");
        let iso = IsoImage::open(&iso_path).unwrap();
        let mut table = FileTable::new();
        table.set_iso_root(iso, "Data", work.clone());
        // Instalador: cria pasta + arquivo e fecha.
        assert!(table.create_dir("C:\\Installed"));
        let h = table.open("C:\\Installed\\game.dat", true, true, true);
        assert_ne!(h, 0);
        assert_eq!(table.write(h, b"DATA").unwrap(), 4);
        assert!(table.close(h));
        // Relê só-leitura pelo caminho do guest.
        let h = table.open("C:\\installed\\GAME.DAT", false, false, false);
        assert_ne!(h, 0, "overlay relê o arquivo recém-criado");
        assert_eq!(table.read(h, 16).unwrap(), b"DATA");
        assert_eq!(table.metadata_of("C:\\Installed\\game.dat").unwrap().1, 4);
        assert_ne!(table.attributes("C:\\Installed\\game.dat"), u32::MAX);
        // Enumeração da raiz mescla overlay (Installed/) com o disco
        // (exe dir Data: GAME.EXE, OSR.INI).
        let (fh, _first) = table.find_first("C:\\*.*").expect("enumera mesclado");
        let mut names = vec![_first.name.to_ascii_lowercase()];
        while let Some(e) = table.find_next(fh) {
            names.push(e.name.to_ascii_lowercase());
        }
        assert!(names.contains(&"installed".to_string()), "overlay na enumeração: {names:?}");
        assert!(names.contains(&"game.exe".to_string()), "disco na enumeração: {names:?}");
        // E enumeração da subpasta só do overlay.
        let (fh2, first2) = table.find_first("C:\\Installed\\*.*").expect("enumera overlay");
        assert_eq!(first2.name.to_ascii_lowercase(), "game.dat");
        assert!(table.find_next(fh2).is_none());
        let _ = std::fs::remove_file(&iso_path);
        let _ = std::fs::remove_dir_all(&work);
    }
    /// Writer/reader mínimos p/ montar payload de savestate à mão.
    struct VecWriter(Vec<u8>);
    impl emu_api::snapshot::SnapshotWriter for VecWriter {
        fn write_u8(&mut self, v: u8) -> emu_api::EmuResult<()> {
            self.0.push(v);
            Ok(())
        }
        fn write_u16(&mut self, v: u16) -> emu_api::EmuResult<()> {
            self.0.extend_from_slice(&v.to_le_bytes());
            Ok(())
        }
        fn write_u32(&mut self, v: u32) -> emu_api::EmuResult<()> {
            self.0.extend_from_slice(&v.to_le_bytes());
            Ok(())
        }
        fn write_u64(&mut self, v: u64) -> emu_api::EmuResult<()> {
            self.0.extend_from_slice(&v.to_le_bytes());
            Ok(())
        }
        fn write_bytes(&mut self, v: &[u8]) -> emu_api::EmuResult<()> {
            self.0.extend_from_slice(v);
            Ok(())
        }
    }
    struct SliceReader<'a> {
        data: &'a [u8],
        pos: usize,
    }
    impl emu_api::snapshot::SnapshotReader for SliceReader<'_> {
        fn read_u8(&mut self) -> emu_api::EmuResult<u8> {
            let v = *self
                .data
                .get(self.pos)
                .ok_or_else(|| emu_api::EmuError::Io("truncado".into()))?;
            self.pos += 1;
            Ok(v)
        }
        fn read_u16(&mut self) -> emu_api::EmuResult<u16> {
            Ok(u16::from_le_bytes(self.read_bytes(2)?.try_into().unwrap()))
        }
        fn read_u32(&mut self) -> emu_api::EmuResult<u32> {
            Ok(u32::from_le_bytes(self.read_bytes(4)?.try_into().unwrap()))
        }
        fn read_u64(&mut self) -> emu_api::EmuResult<u64> {
            Ok(u64::from_le_bytes(self.read_bytes(8)?.try_into().unwrap()))
        }
        fn read_bytes(&mut self, len: usize) -> emu_api::EmuResult<Vec<u8>> {
            let end = self.pos + len;
            let v = self
                .data
                .get(self.pos..end)
                .ok_or_else(|| emu_api::EmuError::Io("truncado".into()))?
                .to_vec();
            self.pos = end;
            Ok(v)
        }
    }

    fn put_str(w: &mut VecWriter, s: &str) {
        use emu_api::snapshot::SnapshotWriter;
        w.write_u32(s.len() as u32).unwrap();
        w.write_bytes(s.as_bytes()).unwrap();
    }

    /// Payload com 1 arquivo aberto (handle 0x2000) do tipo/caminho
    /// dados, sem finds/overrides.
    fn payload_one_file(kind: u8, path: &str, writable: bool) -> Vec<u8> {
        use emu_api::snapshot::SnapshotWriter;
        let mut w = VecWriter(Vec::new());
        put_str(&mut w, "C:\\");
        w.write_u32(0x2001).unwrap(); // next_handle
        w.write_u32(1).unwrap(); // n_files
        w.write_u32(0x2000).unwrap(); // handle
        w.write_u32(1).unwrap(); // refs
        w.write_u64(0).unwrap(); // pos
        w.write_u8(kind).unwrap();
        w.write_u8(writable as u8).unwrap();
        put_str(&mut w, path);
        w.write_u32(0).unwrap(); // finds
        w.write_u32(0).unwrap(); // attr overrides
        w.write_u32(0).unwrap(); // iso attr overrides
        w.0
    }

    #[test]
    fn savestate_caminho_fora_da_raiz_recusado() {
        let root = tmp_root("fora");
        write_file(&root.join("dados.bin"), "0123456789");
        let mut table = FileTable::new();
        table.set_root(root.clone());
        // v1: absoluto fora da raiz (leitura E escrita) — recusado.
        for writable in [false, true] {
            let payload = payload_one_file(0, "/etc/passwd", writable);
            let mut r = SliceReader {
                data: &payload,
                pos: 0,
            };
            assert!(
                table.load_snapshot(&mut r, 1).is_err(),
                "absoluto fora da raiz recusado (writable={writable})"
            );
        }
        // v2: relativo escapando com `..` — recusado.
        let payload = payload_one_file(2, "../fora.bin", true);
        let mut r = SliceReader {
            data: &payload,
            pos: 0,
        };
        assert!(table.load_snapshot(&mut r, 2).is_err());
        // Absoluto sob a raiz via `..` que volta p/ dentro: ok.
        let inside = root.join("sub/../dados.bin");
        let payload = payload_one_file(0, &inside.to_string_lossy(), false);
        let mut r = SliceReader {
            data: &payload,
            pos: 0,
        };
        table.load_snapshot(&mut r, 1).unwrap();
        assert_eq!(table.read(0x2000, 4).unwrap(), b"0123");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn savestate_relativo_resolve_na_raiz_nova() {
        use emu_api::snapshot::Snapshot;
        let root_a = tmp_root("rel-a");
        let root_b = tmp_root("rel-b");
        write_file(&root_a.join("dados.bin"), "AAAA");
        write_file(&root_b.join("dados.bin"), "BBBB");
        let mut table = FileTable::new();
        table.set_root(root_a.clone());
        let h = table.open("dados.bin", false, false, false);
        assert_ne!(h, 0);
        let mut w = VecWriter(Vec::new());
        table.save(&mut w).unwrap();
        // O payload não contém o caminho absoluto da raiz A.
        let text = String::from_utf8_lossy(&w.0);
        assert!(
            !text.contains(&root_a.to_string_lossy().into_owned()),
            "caminho gravado relativo: {text:?}"
        );
        // Load com a raiz B (jogo movido): abre o arquivo de B.
        let mut table_b = FileTable::new();
        table_b.set_root(root_b.clone());
        let mut r = SliceReader { data: &w.0, pos: 0 };
        table_b.load_snapshot(&mut r, 2).unwrap();
        assert_eq!(table_b.read(h, 4).unwrap(), b"BBBB");
        let _ = std::fs::remove_dir_all(&root_a);
        let _ = std::fs::remove_dir_all(&root_b);
    }
}

/// Normaliza um caminho do host lexicalmente (resolve `.`/`..` sem
/// tocar no disco). `None` se um `..` escapa da raiz de um caminho
/// relativo. Não resolve symlinks: um symlink dentro da raiz do jogo
/// é do usuário que montou a pasta.
fn normalize_lexical(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::RootDir | Component::Prefix(_) => out.push(c.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    if out.has_root() {
                        // `/..` == `/` lexicalmente.
                    } else {
                        return None;
                    }
                }
            }
            Component::Normal(part) => out.push(part),
        }
    }
    Some(out)
}

/// `path` relativo a `root` (ambos normalizados), se estiver sob ela.
fn rel_under(path: &Path, root: &Path) -> Option<PathBuf> {
    let path = normalize_lexical(path)?;
    let root = normalize_lexical(root)?;
    path.strip_prefix(&root).ok().map(|r| r.to_path_buf())
}

/// Codifica um caminho do host p/ o savestate: relativo à raiz do
/// jogo (tipo 2) ou ao write_root (tipo 3) quando possível — o
/// arquivo sobrevive a trocar de aparelho/pasta — e absoluto (tipo
/// 0) só quando está fora das duas raízes (o load valida).
fn encode_host_path(
    path: &Path,
    game_root: Option<&Path>,
    write_root: Option<&Path>,
) -> (u8, String) {
    if let Some(rel) = game_root.and_then(|r| rel_under(path, r)) {
        return (2, rel.to_string_lossy().into_owned());
    }
    if let Some(rel) = write_root.and_then(|r| rel_under(path, r)) {
        return (3, rel.to_string_lossy().into_owned());
    }
    (0, path.to_string_lossy().into_owned())
}

/// Decodifica/valida um caminho do host do savestate contra as
/// raízes da sessão atual. Um arquivo adulterado NÃO reabre caminho
/// arbitrário do host (leitura/escrita fora do jogo): absoluto só
/// sob game_root/write_root; relativo é juntado à raiz e não pode
/// escapar dela com `..`.
fn decode_host_path(
    kind: u8,
    s: &str,
    game_root: Option<&Path>,
    write_root: Option<&Path>,
) -> emu_api::EmuResult<PathBuf> {
    let err = |msg: String| emu_api::EmuError::Io(format!("savestate: {msg}"));
    match kind {
        0 => {
            let path = PathBuf::from(s);
            if !path.is_absolute() {
                return Err(err(format!("caminho do host não-absoluto: {s}")));
            }
            let norm = normalize_lexical(&path)
                .ok_or_else(|| err(format!("caminho do host inválido: {s}")))?;
            let under = [game_root, write_root]
                .into_iter()
                .flatten()
                .any(|root| rel_under(&norm, root).is_some());
            if !under {
                return Err(err(format!("caminho fora da raiz do jogo recusado: {s}")));
            }
            Ok(norm)
        }
        2 | 3 => {
            let root = if kind == 2 { game_root } else { write_root }
                .ok_or_else(|| err("savestate com caminho relativo sem raiz montada".into()))?;
            let rel = Path::new(s);
            if rel.is_absolute() {
                return Err(err(format!("caminho relativo absoluto recusado: {s}")));
            }
            let joined = normalize_lexical(&root.join(rel))
                .ok_or_else(|| err(format!("caminho inválido: {s}")))?;
            if rel_under(&joined, root).is_none() {
                return Err(err(format!("caminho fora da raiz do jogo recusado: {s}")));
            }
            Ok(joined)
        }
        k => Err(err(format!("tipo de caminho inválido: {k}"))),
    }
}

/// Valida um caminho dentro do ISO do savestate: relativo, sem `..`
/// (a leitura é por lookup no ISO, mas o caminho gravado no handle
/// reaberto não pode fingir sair do disco).
fn validate_iso_path(s: &str) -> emu_api::EmuResult<()> {
    if s.is_empty()
        || s.starts_with('/')
        || s.starts_with('\\')
        || s.split(['/', '\\']).any(|c| c == "..")
    {
        return Err(emu_api::EmuError::Io(format!(
            "savestate: caminho do ISO inválido: {s}"
        )));
    }
    Ok(())
}

/// Savestate (ACHADO-045): cwd, próximo handle, arquivos abertos
/// (handle, receita de reabertura, posição, refs), enumerações
/// `FindFirst/Next` em curso e overrides de atributos. A raiz do jogo
/// / ISO / write_root NÃO entram: são do host da sessão atual.
/// Caminhos do host são gravados relativos à raiz do jogo/write_root
/// (tipos 2/3) e validados contra as raízes da sessão no load —
/// absoluto fora das raízes é recusado (arquivo adulterado não
/// reabre leitura/escrita arbitrária no host). Versão 2 do payload;
/// a v1 (absoluto sem validação) ainda carrega, com a mesma
/// validação aplicada.
impl emu_api::snapshot::Snapshot for FileTable {
    fn snapshot_version(&self) -> u32 {
        2
    }

    fn save(
        &self,
        w: &mut dyn emu_api::snapshot::SnapshotWriter,
    ) -> emu_api::EmuResult<()> {
        fn put_str(
            w: &mut dyn emu_api::snapshot::SnapshotWriter,
            s: &str,
        ) -> emu_api::EmuResult<()> {
            w.write_u32(s.len() as u32)?;
            w.write_bytes(s.as_bytes())
        }
        put_str(w, &self.cwd)?;
        w.write_u32(self.next_handle)?;
        w.write_u32(self.files.len() as u32)?;
        for f in &self.files {
            w.write_u32(f.handle)?;
            w.write_u32(f.refs)?;
            let pos = match &f.file {
                OpenFileData::Host(file) => {
                    let mut rf = file;
                    rf.stream_position().unwrap_or(0)
                }
                OpenFileData::Iso(cursor) => cursor.position(),
            };
            w.write_u64(pos)?;
            match &f.reopen {
                Reopen::Host { path, writable } => {
                    let (kind, encoded) = encode_host_path(
                        path,
                        self.game_root.as_deref(),
                        self.write_root.as_deref(),
                    );
                    w.write_u8(kind)?;
                    w.write_u8(*writable as u8)?;
                    put_str(w, &encoded)?;
                }
                Reopen::Iso { path } => {
                    w.write_u8(1)?;
                    w.write_u8(0)?;
                    put_str(w, path)?;
                }
            }
        }
        w.write_u32(self.finds.len() as u32)?;
        for find in &self.finds {
            w.write_u32(find.handle)?;
            w.write_u32(find.index as u32)?;
            w.write_u32(find.entries.len() as u32)?;
            for e in &find.entries {
                put_str(w, &e.name)?;
                w.write_u32(e.attributes)?;
                w.write_u32(e.size)?;
                w.write_u32(e.creation_lo)?;
                w.write_u32(e.creation_hi)?;
            }
        }
        w.write_u32(self.attr_overrides.len() as u32)?;
        // Ordenado p/ arquivo determinístico (round-trip idempotente).
        let mut attrs: Vec<(&PathBuf, &u32)> = self.attr_overrides.iter().collect();
        attrs.sort();
        for (path, v) in attrs {
            let (kind, encoded) =
                encode_host_path(path, self.game_root.as_deref(), self.write_root.as_deref());
            w.write_u8(kind)?;
            put_str(w, &encoded)?;
            w.write_u32(*v)?;
        }
        w.write_u32(self.iso_attr_overrides.len() as u32)?;
        let mut iso_attrs: Vec<(&String, &u32)> =
            self.iso_attr_overrides.iter().collect();
        iso_attrs.sort();
        for (path, v) in iso_attrs {
            put_str(w, path)?;
            w.write_u32(*v)?;
        }
        Ok(())
    }

    fn load(&mut self, r: &mut dyn emu_api::snapshot::SnapshotReader) -> emu_api::EmuResult<()> {
        self.load_snapshot(r, 2)
    }
}

impl FileTable {
    /// Load do savestate com versão do payload: v1 gravava caminho
    /// absoluto do host sem validação; v2 grava relativo à raiz.
    /// Nas duas, caminho fora de game_root/write_root é recusado.
    pub fn load_snapshot(
        &mut self,
        r: &mut dyn emu_api::snapshot::SnapshotReader,
        version: u32,
    ) -> emu_api::EmuResult<()> {
        fn get_str(
            r: &mut dyn emu_api::snapshot::SnapshotReader,
        ) -> emu_api::EmuResult<String> {
            let n = r.read_u32()?;
            if n > 1 << 20 {
                return Err(emu_api::EmuError::Io(
                    "savestate: string do VFS absurda".into(),
                ));
            }
            let bytes = r.read_bytes(n as usize)?;
            String::from_utf8(bytes)
                .map_err(|_| emu_api::EmuError::Io("savestate: string do VFS não-UTF8".into()))
        }
        fn count(
            r: &mut dyn emu_api::snapshot::SnapshotReader,
            max: u32,
            what: &str,
        ) -> emu_api::EmuResult<usize> {
            let n = r.read_u32()?;
            if n > max {
                return Err(emu_api::EmuError::Io(format!(
                    "savestate: contagem absurda de {what}: {n}"
                )));
            }
            Ok(n as usize)
        }
        let cwd = get_str(r)?;
        let next_handle = r.read_u32()?;
        let n_files = count(r, 65536, "arquivos abertos")?;
        struct Spec {
            handle: u32,
            refs: u32,
            pos: u64,
            reopen: Reopen,
        }
        let mut specs = Vec::with_capacity(n_files);
        for _ in 0..n_files {
            let handle = r.read_u32()?;
            let refs = r.read_u32()?;
            let pos = r.read_u64()?;
            let kind = r.read_u8()?;
            let writable = r.read_u8()? != 0;
            let path = get_str(r)?;
            let reopen = match kind {
                1 => {
                    validate_iso_path(&path)?;
                    Reopen::Iso { path }
                }
                // Host: 0 absoluto (validado sob as raízes), 2/3
                // relativo a game_root/write_root (v2). Na v1 só o
                // 0 existia — e agora também é validado.
                0 | 2 | 3 => {
                    if version < 2 && kind != 0 {
                        return Err(emu_api::EmuError::Io(format!(
                            "savestate: tipo de arquivo {kind} na versão {version}"
                        )));
                    }
                    Reopen::Host {
                        path: decode_host_path(
                            kind,
                            &path,
                            self.game_root.as_deref(),
                            self.write_root.as_deref(),
                        )?,
                        writable,
                    }
                }
                k => {
                    return Err(emu_api::EmuError::Io(format!(
                        "savestate: tipo de arquivo inválido: {k}"
                    )))
                }
            };
            specs.push(Spec {
                handle,
                refs,
                pos,
                reopen,
            });
        }
        let n_finds = count(r, 65536, "finds")?;
        let mut finds = Vec::with_capacity(n_finds);
        for _ in 0..n_finds {
            let handle = r.read_u32()?;
            let index = r.read_u32()? as usize;
            let n_entries = count(r, 1 << 20, "entradas de find")?;
            let mut entries = Vec::with_capacity(n_entries);
            for _ in 0..n_entries {
                entries.push(FindEntry {
                    name: get_str(r)?,
                    attributes: r.read_u32()?,
                    size: r.read_u32()?,
                    creation_lo: r.read_u32()?,
                    creation_hi: r.read_u32()?,
                });
            }
            finds.push(FindState {
                handle,
                entries,
                index,
            });
        }
        let n_attrs = count(r, 65536, "attr overrides")?;
        let mut attr_overrides = HashMap::new();
        for _ in 0..n_attrs {
            // v2: tipo + caminho codificado; v1: absoluto cru.
            // Override fora das raízes é inerte (nunca casa com um
            // caminho resolvido) — descarta em vez de recusar o load
            // inteiro (jogo movido de pasta na v1).
            let (kind, path) = if version >= 2 {
                (r.read_u8()?, get_str(r)?)
            } else {
                (0, get_str(r)?)
            };
            let v = r.read_u32()?;
            if let Ok(decoded) = decode_host_path(
                kind,
                &path,
                self.game_root.as_deref(),
                self.write_root.as_deref(),
            ) {
                attr_overrides.insert(decoded, v);
            }
        }
        let n_iso_attrs = count(r, 65536, "iso attr overrides")?;
        let mut iso_attr_overrides = HashMap::new();
        for _ in 0..n_iso_attrs {
            let path = get_str(r)?;
            let v = r.read_u32()?;
            if validate_iso_path(&path).is_ok() {
                iso_attr_overrides.insert(path, v);
            }
        }

        // Reabre tudo numa tabela temporária: se um arquivo sumiu do
        // disco/ISO, o load falha inteiro sem tocar na tabela viva.
        let mut files = Vec::with_capacity(specs.len());
        for spec in specs {
            let mut data = match &spec.reopen {
                Reopen::Host { path, writable } => {
                    let mut opts = std::fs::OpenOptions::new();
                    opts.read(true);
                    if *writable {
                        opts.write(true);
                    }
                    let file = opts.open(path).map_err(|e| {
                        emu_api::EmuError::Io(format!(
                            "savestate: não reabri {}: {e}",
                            path.display()
                        ))
                    })?;
                    OpenFileData::Host(file)
                }
                Reopen::Iso { path } => {
                    let bytes = self
                        .iso
                        .as_ref()
                        .and_then(|iso| iso.read_file(path))
                        .ok_or_else(|| {
                            emu_api::EmuError::Io(format!(
                                "savestate: arquivo do ISO sumiu: {path}"
                            ))
                        })?;
                    OpenFileData::Iso(Cursor::new(bytes))
                }
            };
            match &mut data {
                OpenFileData::Host(file) => {
                    file.seek(SeekFrom::Start(spec.pos)).map_err(|e| {
                        emu_api::EmuError::Io(format!(
                            "savestate: seek do VFS falhou: {e}"
                        ))
                    })?;
                }
                OpenFileData::Iso(cursor) => {
                    cursor.set_position(spec.pos);
                }
            }
            files.push(OpenFile {
                handle: spec.handle,
                file: data,
                reopen: spec.reopen,
                refs: spec.refs.max(1),
            });
        }

        self.cwd = cwd;
        self.next_handle = next_handle;
        self.files = files;
        self.finds = finds;
        self.attr_overrides = attr_overrides;
        self.iso_attr_overrides = iso_attr_overrides;
        self.basename_index = None;
        self.resolve_cache.borrow_mut().clear();
        Ok(())
    }
}
