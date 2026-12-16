//! Leitor ISO9660 somente leitura (PVD + Joliet).
//!
//! Abre um `.iso` (setores lógicos de 2048 bytes) ou um par BIN/CUE
//! (`MODE1/2352`, `MODE2/2352`, `MODE1/2048`, `MODE2/2048`): lê o Primary
//! Volume Descriptor (setor 16) e, se houver, o Supplementary Volume
//! Descriptor Joliet (escape `%/@`, `%/C` ou `%/E` → nomes UCS-2). Lista
//! diretórios e lê arquivos por caminho, sem diferenciar caixa — o mesmo
//! contrato que o VFS já oferece para diretórios do host.
//!
//! Referência de formato: `android/app/.../install/Iso9660.kt`/`CdImage.kt`
//! (o leitor do instalador Android, validado contra o BIN do Antz). Um
//! setor cru de 2352 bytes guarda só 2048 bytes de dados de usuário
//! (offset 16 em MODE1, 24 em MODE2/Form1); o mapeamento lógico→cru é
//! `arquivo = (start_frame + lba) * raw_size + data_offset`.
//!
//! Limitações conhecidas (documentadas, não silenciosas):
//! - Só a primeira trilha de dados (MODE1/MODE2) é exposta; trilhas de
//!   áudio (CD-DA) não têm filesystem e são ignoradas.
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
    /// Comprimento lógico visível (setores de 2048): para `.iso` é o
    /// tamanho do arquivo; para BIN/CUE é `(end_frame-start_frame)*2048`.
    file_len: u64,
    /// Tamanho do setor cru no arquivo (2048 em `.iso`, 2352 em BIN/CUE).
    raw_sector_size: u64,
    /// Offset dos dados de usuário dentro do setor cru (0/16/24).
    data_offset: u64,
    /// Frame cru onde a trilha de dados começa (INDEX 01 do `.cue`).
    start_frame: u64,
    joliet: bool,
    volume_label: String,
    /// Todos os arquivos e diretórios, ordenados por caminho minúsculo.
    files: Vec<IsoFile>,
    /// Caminho minúsculo (`/` como separador) -> índice em `files`.
    index: HashMap<String, usize>,
}

/// Uma trilha de um `.cue` (ver `parse_cue`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CueTrack {
    /// Número da trilha (1, 2, ...).
    pub number: u32,
    /// Modo ("MODE1/2352", "MODE2/2352", "MODE1/2048", "AUDIO", ...).
    pub mode: String,
    /// Arquivo (`FILE`) da trilha, como escrito no `.cue`.
    pub file: String,
    /// Início dos dados em frames (INDEX 01; 1 frame = 1 setor cru).
    pub start_frames: u64,
    /// Início da pregap em frames (INDEX 00 ou INDEX 01 − PREGAP), se houver.
    pub pregap_start_frames: Option<u64>,
}

impl IsoImage {
    /// Abre um `.iso` e indexa seu conteúdo.
    pub fn open(path: &Path) -> Result<IsoImage, String> {
        let file =
            File::open(path).map_err(|e| format!("não consegui abrir {}: {e}", path.display()))?;
        let file_len = file
            .metadata()
            .map_err(|e| format!("não consegui ler metadados de {}: {e}", path.display()))?
            .len();
        let mut img = IsoImage {
            file,
            file_len,
            raw_sector_size: SECTOR_SIZE,
            data_offset: 0,
            start_frame: 0,
            joliet: false,
            volume_label: String::new(),
            files: Vec::new(),
            index: HashMap::new(),
        };
        img.parse()?;
        Ok(img)
    }

    /// Abre um par BIN/CUE pela folha `.cue`: parseia as trilhas, escolhe a
    /// primeira trilha de dados (MODE1/MODE2), resolve o `.bin` ao lado do
    /// `.cue` (sem diferenciar caixa — os `.cue` antigos referenciam
    /// `RLD-X.BIN` e o arquivo real é `rld-x.bin`) e indexa o ISO9660
    /// como em `open`, lendo os 2048 bytes de dados de cada setor cru.
    pub fn open_cue(cue_path: &Path) -> Result<IsoImage, String> {
        let text = std::fs::read_to_string(cue_path)
            .map_err(|e| format!("não consegui ler o .cue {}: {e}", cue_path.display()))?;
        let tracks = parse_cue(&text)?;
        let track = tracks
            .iter()
            .find(|t| t.mode.to_ascii_uppercase().starts_with("MODE"))
            .ok_or_else(|| {
                format!(
                    "o .cue {} não tem trilha de dados (MODE1/MODE2)",
                    cue_path.display()
                )
            })?;
        let (raw_size, data_offset) = mode_geometry(&track.mode)?;
        let cue_dir = cue_path.parent().unwrap_or_else(|| Path::new("."));
        let bin_path = resolve_cue_file(cue_dir, &track.file).ok_or_else(|| {
            format!(
                "não consegui achar o .bin \"{}\" referenciado pelo .cue {}",
                track.file,
                cue_path.display()
            )
        })?;
        let file = File::open(&bin_path)
            .map_err(|e| format!("não consegui abrir {}: {e}", bin_path.display()))?;
        let raw_len = file
            .metadata()
            .map_err(|e| format!("não consegui ler metadados de {}: {e}", bin_path.display()))?
            .len();
        let file_frames = raw_len / raw_size;
        // A trilha de dados termina na próxima trilha do mesmo arquivo
        // (início da pregap dela, se houver) ou no fim do arquivo.
        let mut end_frame = file_frames;
        for t in &tracks {
            if t.number == track.number {
                continue;
            }
            if !t.file.eq_ignore_ascii_case(&track.file) {
                continue;
            }
            let s = t.pregap_start_frames.unwrap_or(t.start_frames);
            if s > track.start_frames && s < end_frame {
                end_frame = s;
            }
        }
        if track.start_frames >= end_frame {
            return Err(format!(
                "trilha de dados inválida no .cue {} (início {} >= fim {})",
                cue_path.display(),
                track.start_frames,
                end_frame
            ));
        }
        let mut img = IsoImage {
            file,
            file_len: (end_frame - track.start_frames) * SECTOR_SIZE,
            raw_sector_size: raw_size,
            data_offset,
            start_frame: track.start_frames,
            joliet: false,
            volume_label: String::new(),
            files: Vec::new(),
            index: HashMap::new(),
        };
        img.parse()?;
        Ok(img)
    }

    /// Abre um disco por caminho, despachando pela extensão: `.iso` →
    /// `open`, `.cue` → `open_cue`, `.bin` → o `.cue` de mesmo nome ao
    /// lado (sem caixa) ou, sem `.cue`, sondagem MODE1/2352.
    pub fn open_disc(path: &Path) -> Result<IsoImage, String> {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "iso" => Self::open(path),
            "cue" => Self::open_cue(path),
            "bin" => {
                if let Some(cue) = sibling_cue(path) {
                    return Self::open_cue(&cue);
                }
                Self::open_bin_bare(path)
            }
            _ => Err(format!(
                "extensão não suportada para imagem de disco: {} (use .iso, .cue ou .bin)",
                path.display()
            )),
        }
    }

    /// `.bin` sem `.cue`: assume MODE1/2352 começando no frame 0 (o caso
    /// comum dos rips antigos); confirma sondando o PVD no setor 16.
    fn open_bin_bare(path: &Path) -> Result<IsoImage, String> {
        let file =
            File::open(path).map_err(|e| format!("não consegui abrir {}: {e}", path.display()))?;
        let raw_len = file
            .metadata()
            .map_err(|e| format!("não consegui ler metadados de {}: {e}", path.display()))?
            .len();
        let mut img = IsoImage {
            file,
            file_len: (raw_len / 2352) * SECTOR_SIZE,
            raw_sector_size: 2352,
            data_offset: 16,
            start_frame: 0,
            joliet: false,
            volume_label: String::new(),
            files: Vec::new(),
            index: HashMap::new(),
        };
        img.parse().map_err(|e| {
            format!(
                "não consegui abrir {} como MODE1/2352 sem .cue: {e}",
                path.display()
            )
        })?;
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
        self.files
            .iter()
            .filter(|f| !f.is_dir)
            .map(|f| f.size)
            .sum()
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
            da.cmp(&db).then_with(|| b.size.cmp(&a.size)).then_with(|| {
                a.path
                    .to_ascii_lowercase()
                    .cmp(&b.path.to_ascii_lowercase())
            })
        });
        sorted.into_iter().next()
    }

    /// Encontra o instalador do disco (para instalar de verdade, em vez
    /// de rodar o jogo direto): o `setup.exe` mais raso vence — raiz do
    /// disco primeiro (Shrek 2: `setup.exe` InstallShield → MSI), depois
    /// `Setup/setup.exe` (ATV), depois variantes (`setupe.exe`,
    /// `install.exe`), depois qualquer `*setup*.exe` que não seja
    /// redist de sistema (DirectX/`dxsetup`). Desempate: mais raso,
    /// maior, alfabético. `None` se o disco não tiver instalador.
    pub fn setup_exe(&self) -> Option<&IsoFile> {
        let mut cands: Vec<&IsoFile> = self
            .files
            .iter()
            .filter(|f| !f.is_dir && f.path.to_ascii_lowercase().ends_with(".exe"))
            .filter(|f| {
                let base = f
                    .path
                    .rsplit('/')
                    .next()
                    .unwrap_or(&f.path)
                    .to_ascii_lowercase();
                // Fora redist de sistema e desinstaladores.
                !base.contains("unins")
                    && !base.contains("dxsetup")
                    && !base.contains("dsetup")
                    && !base.contains("vcredist")
                    && !base.contains("dotnet")
                    && !base.contains("directx")
                    && (base.contains("setup") || base.contains("install"))
            })
            .collect();
        if cands.is_empty() {
            return None;
        }
        fn rank(path: &str) -> u32 {
            let base = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
            match base.as_str() {
                "setup.exe" => 0,
                "setupe.exe" => 1,
                "install.exe" => 2,
                "inst.exe" => 3,
                _ if base.starts_with("setup") => 4,
                _ => 5,
            }
        }
        cands.sort_by(|a, b| {
            rank(&a.path)
                .cmp(&rank(&b.path))
                .then_with(|| {
                    a.path
                        .matches('/')
                        .count()
                        .cmp(&b.path.matches('/').count())
                })
                .then_with(|| b.size.cmp(&a.size))
                .then_with(|| {
                    a.path
                        .to_ascii_lowercase()
                        .cmp(&b.path.to_ascii_lowercase())
                })
        });
        cands.into_iter().next()
    }

    /// Lê `len` bytes a partir de `offset` dentro dos dados que começam
    /// no setor `lba` (atravessa setores). `None` se sair do arquivo.
    /// Em BIN/CUE cada setor lógico vem do seu setor cru (2352), então a
    /// leitura é fatiada setor a setor — nunca atravessa o padding cru.
    fn read_range(&self, lba: u32, offset: u64, len: usize) -> Option<Vec<u8>> {
        let start = lba as u64 * SECTOR_SIZE + offset;
        let end = start.checked_add(len as u64)?;
        if end > self.file_len {
            return None;
        }
        let mut buf = vec![0u8; len];
        let mut done = 0usize;
        while done < len {
            let pos = start + done as u64;
            let sector = pos / SECTOR_SIZE;
            let within = pos % SECTOR_SIZE;
            let want = ((SECTOR_SIZE - within) as usize).min(len - done);
            let raw_off =
                (self.start_frame + sector) * self.raw_sector_size + self.data_offset + within;
            match self.file.read_at(&mut buf[done..done + want], raw_off) {
                Ok(0) => return None,
                Ok(n) => done += n,
                Err(_) => return None,
            }
        }
        Some(buf)
    }

    /// Lê um setor lógico completo (2048 bytes de dados do setor cru).
    fn read_sector(&self, lba: u64) -> io::Result<Vec<u8>> {
        let mut buf = vec![0u8; SECTOR_SIZE as usize];
        let raw_off = (self.start_frame + lba) * self.raw_sector_size + self.data_offset;
        let mut read = 0usize;
        while read < buf.len() {
            match self.file.read_at(&mut buf[read..], raw_off + read as u64) {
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
        while let Ok(desc) = self.read_sector(sector) {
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
            self.index.insert(f.path.to_ascii_lowercase(), i);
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

/// Geometria de um modo de trilha do `.cue`: `(tamanho do setor cru,
/// offset dos dados de usuário)`. Espelha `CdImage.fromCue` (Kotlin):
/// MODE1/2352 → (2352, 16); MODE2/2352 → (2352, 24) (Form 1);
/// MODE1/2048 e MODE2/2048 → (2048, 0).
fn mode_geometry(mode: &str) -> Result<(u64, u64), String> {
    match mode.trim().to_ascii_uppercase().as_str() {
        "MODE1/2352" => Ok((2352, 16)),
        "MODE2/2352" => Ok((2352, 24)),
        "MODE1/2048" | "MODE2/2048" => Ok((2048, 0)),
        other => Err(format!("modo de trilha não suportado: {other}")),
    }
}

/// Parse do texto de um `.cue`: `FILE`/`TRACK`/`INDEX 00|01`/`PREGAP`.
/// Linhas que não são essas (REM, CATALOG, FLAGS, ...) são ignoradas —
/// igual ao `CueFile.kt` do app. Os tempos MSF (`mm:ss:ff`) são relativos
/// ao `FILE` corrente.
/// Erro se não houver nenhuma trilha.
pub fn parse_cue(text: &str) -> Result<Vec<CueTrack>, String> {
    let mut tracks: Vec<CueTrack> = Vec::new();
    let mut cur_file = String::new();
    let mut cur: Option<CueTrack> = None;
    let mut pregap_len: u64 = 0;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let upper = line.to_ascii_uppercase();
        if let Some(rest) = upper.strip_prefix("FILE ") {
            if let Some(t) = cur.take() {
                tracks.push(t);
            }
            pregap_len = 0;
            // FILE "nome com espaços" BINARY — o nome está entre aspas.
            let _ = rest;
            if let (Some(a), Some(b)) = (line.find('"'), line.rfind('"')) {
                if b > a {
                    cur_file = line[a + 1..b].to_string();
                }
            }
            if cur_file.is_empty() {
                cur_file = line[5..]
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_matches('"')
                    .to_string();
            }
        } else if upper.starts_with("TRACK ") {
            if let Some(t) = cur.take() {
                tracks.push(t);
            }
            pregap_len = 0;
            let mut it = line.split_whitespace();
            let _ = it.next(); // TRACK
            let number: u32 = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
            let mode = it.next().unwrap_or("").to_ascii_uppercase();
            cur = Some(CueTrack {
                number,
                mode,
                file: cur_file.clone(),
                start_frames: 0,
                pregap_start_frames: None,
            });
        } else if upper.starts_with("INDEX ") {
            if let Some(t) = cur.as_mut() {
                let mut it = line.split_whitespace();
                let _ = it.next(); // INDEX
                let idx = it.next().unwrap_or("");
                let frames = it.next().map(parse_msf).unwrap_or(0);
                if idx == "01" {
                    t.start_frames = frames;
                    if pregap_len > 0 {
                        t.pregap_start_frames = Some(frames.saturating_sub(pregap_len));
                    }
                } else if idx == "00" {
                    t.pregap_start_frames = Some(frames);
                }
            }
        } else if upper.starts_with("PREGAP ") {
            pregap_len = line.split_whitespace().nth(1).map(parse_msf).unwrap_or(0);
            if let Some(t) = cur.as_mut() {
                if pregap_len > 0 {
                    t.pregap_start_frames = Some(t.start_frames.saturating_sub(pregap_len));
                }
            }
        }
        // REM/CATALOG/ISRC/FLAGS/...: ignorados.
    }
    if let Some(t) = cur.take() {
        tracks.push(t);
    }
    if tracks.is_empty() {
        return Err("o .cue não tem nenhuma trilha".to_string());
    }
    Ok(tracks)
}

/// `"mm:ss:ff"` → frames (75 frames por segundo).
fn parse_msf(msf: &str) -> u64 {
    let mut it = msf.split(':');
    let m: u64 = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let s: u64 = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let f: u64 = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    ((m * 60) + s) * 75 + f
}

/// Resolve o arquivo referenciado por um `FILE` do `.cue` dentro de
/// `dir`: exato primeiro, depois sem diferenciar caixa (o `.cue` diz
/// `RLD-ATV.BIN`, o disco real é `rld-atv.bin`).
fn resolve_cue_file(dir: &Path, file: &str) -> Option<std::path::PathBuf> {
    let direct = dir.join(file);
    if direct.is_file() {
        return Some(direct);
    }
    let base = std::path::Path::new(file)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| file.to_string());
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        if e.file_name().to_string_lossy().eq_ignore_ascii_case(&base) {
            return Some(e.path());
        }
    }
    None
}

/// O `.cue` de mesmo nome ao lado de um `.bin` (sem diferenciar caixa).
fn sibling_cue(bin_path: &Path) -> Option<std::path::PathBuf> {
    let stem = bin_path.file_stem()?.to_string_lossy().to_ascii_lowercase();
    let dir = bin_path.parent()?;
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        let is_cue = p
            .extension()
            .map(|x| x.eq_ignore_ascii_case("cue"))
            .unwrap_or(false);
        let same_stem = p
            .file_stem()
            .map(|s| s.to_string_lossy().eq_ignore_ascii_case(&stem))
            .unwrap_or(false);
        if is_cue && same_stem {
            return Some(p);
        }
    }
    None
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
            .as_chunks::<2>()
            .0
            .iter()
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
    "setup",
    "install",
    "unins",
    "uninstall",
    "vcredist",
    "dxsetup",
    "dxweb",
    "directx",
    "redist",
    "autorun",
    "launcher",
    "launch",
    "config",
    "graphicsetup",
    "update",
    "dx80",
    "dx81",
    "dx90",
    "dx8",
    "dx9",
    "dxnt",
    "dxdiag",
    "dsetup",
    "cabpack",
    "oalinst",
    "physx",
    "dotnet",
    "gfwlivesetup",
    "xna",
];

/// Pastas que só contêm instaladores/utilitários (espelha
/// `GameGrouping.INSTALLER_FOLDERS`).
const INSTALLER_FOLDERS: &[&str] = &[
    "setup",
    "install",
    "installer",
    "redist",
    "vcredist",
    "dxsetup",
];

/// Pastas que guardam dados/ativos, não o jogo (espelha
/// `GameGrouping.DATA_FOLDERS`).
const DATA_FOLDERS: &[&str] = &[
    "data",
    "assets",
    "resources",
    "content",
    "bin",
    "binaries",
    "files",
    "common",
    "install",
    "installer",
    "setup",
    "build",
    "release",
    "debug",
    "temp",
    "tmp",
    "docs",
    "doc",
    "movies",
    "music",
    "sound",
    "audio",
    "textures",
    "models",
    "levels",
    "save",
    "saves",
    "config",
    "support",
    "extras",
    "bonus",
    "tools",
    "utils",
    "util",
    "editor",
    "sdk",
    "directx",
    "directx8",
    "directx9",
    "redist",
    "vcredist",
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
        img[22 * SECTOR_SIZE as usize..22 * SECTOR_SIZE as usize + 4]
            .copy_from_slice(b"MZ\x90\x00");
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
    fn write_dir_record(
        buf: &mut [u8],
        at: usize,
        lba: u32,
        size: u32,
        flags: u8,
        name: &[u8],
    ) -> usize {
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
        assert_eq!(
            img.game_exe().map(|f| f.path.as_str()),
            Some("Data/Game.exe")
        );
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
        assert_eq!(
            img.game_exe().map(|f| f.path.as_str()),
            Some("Data/Game.exe")
        );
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

    /// Envolve os setores lógicos de 2048 do ISO sintético em setores
    /// crus de 2352 (MODE1: 16 bytes antes; MODE2: 24) e escreve
    /// `.bin` + `.cue` temporários. O `.cue` referencia o `.bin` em
    /// maiúsculas de propósito (o arquivo real é minúsculo, como nos
    /// discos rld-*). Devolve `(bin, cue)`.
    fn build_test_bin_cue(mode: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let iso_path = build_test_iso(true);
        let logical = std::fs::read(&iso_path).unwrap();
        let _ = std::fs::remove_file(&iso_path);
        let (raw_size, data_off) = if mode == "MODE2/2352" {
            (2352usize, 24usize)
        } else {
            (2352usize, 16usize)
        };
        let mut raw = Vec::new();
        for sector in logical.as_chunks::<2048>().0 {
            let mut s = vec![0xEEu8; raw_size];
            s[data_off..data_off + 2048].copy_from_slice(sector);
            raw.extend_from_slice(&s);
        }
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let bin = std::env::temp_dir().join(format!(
            "emu-bincue-{}-{}-{}.bin",
            mode.replace('/', "_"),
            std::process::id(),
            n
        ));
        let cue = bin.with_extension("cue");
        std::fs::write(&bin, &raw).unwrap();
        // Nome em maiúsculas no .cue, minúsculo no disco: deve resolver
        // sem diferenciar caixa.
        let bin_upper = bin
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_ascii_uppercase();
        std::fs::write(
            &cue,
            format!("FILE \"{bin_upper}\" BINARY\n  TRACK 01 {mode}\n    INDEX 01 00:00:00\n"),
        )
        .unwrap();
        (bin, cue)
    }

    #[test]
    fn bin_cue_mode1_2352_le_igual_iso() {
        let (bin, cue) = build_test_bin_cue("MODE1/2352");
        for path in [&cue, &bin] {
            let img = IsoImage::open_disc(path).unwrap();
            assert!(img.is_joliet());
            assert_eq!(img.volume_label(), "TEST");
            assert_eq!(img.read_file("DATA/GAME.EXE").unwrap(), b"MZ\x90\x00");
            assert_eq!(img.read_file("Readme.txt").unwrap(), b"Hello");
            assert_eq!(img.list_dir("").len(), 2);
            assert_eq!(
                img.game_exe().map(|f| f.path.as_str()),
                Some("Data/Game.exe")
            );
        }
        let _ = std::fs::remove_file(&bin);
        let _ = std::fs::remove_file(&cue);
    }

    #[test]
    fn bin_cue_mode2_2352_le_igual_iso() {
        let (bin, cue) = build_test_bin_cue("MODE2/2352");
        let img = IsoImage::open_cue(&cue).unwrap();
        assert_eq!(img.read_file("Data/Game.exe").unwrap(), b"MZ\x90\x00");
        assert_eq!(img.read_file("Readme.txt").unwrap(), b"Hello");
        let _ = std::fs::remove_file(&bin);
        let _ = std::fs::remove_file(&cue);
    }

    #[test]
    fn cue_parse_trilhas_pregap_e_msf() {
        let text = "REM disco\nFILE \"GAME.BIN\" BINARY\n  TRACK 01 MODE1/2352\n    PREGAP 00:02:00\n    INDEX 01 00:02:00\n  TRACK 02 AUDIO\n    INDEX 01 10:00:00\n";
        let tracks = parse_cue(text).unwrap();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].mode, "MODE1/2352");
        assert_eq!(tracks[0].file, "GAME.BIN");
        assert_eq!(tracks[0].start_frames, 150);
        assert_eq!(tracks[0].pregap_start_frames, Some(0));
        assert_eq!(tracks[1].start_frames, 45000);
        assert!(parse_cue("REM nada\n").is_err());
    }

    #[test]
    fn setup_exe_prefere_raiz_e_setup() {
        let path = build_test_iso(true);
        let mut img = IsoImage::open(&path).unwrap();
        img.files.push(IsoFile {
            path: "Setup/setup.exe".into(),
            size: 74_000_000,
            lba: 0,
            is_dir: false,
        });
        img.files.push(IsoFile {
            path: "DirectX/dxsetup.exe".into(),
            size: 33_000_000,
            lba: 0,
            is_dir: false,
        });
        assert_eq!(
            img.setup_exe().map(|f| f.path.as_str()),
            Some("Setup/setup.exe")
        );
        img.files.push(IsoFile {
            path: "setup.exe".into(),
            size: 229_376,
            lba: 0,
            is_dir: false,
        });
        assert_eq!(img.setup_exe().map(|f| f.path.as_str()), Some("setup.exe"));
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
