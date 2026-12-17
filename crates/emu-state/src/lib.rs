//! Savestates (ACHADO-045): serializador + contêiner versionado.
//!
//! Formato do arquivo (`MGST`):
//!
//! ```text
//! header:  magic "MGST" | u32 format_version | u32 component_count
//! tabela:  por componente (24 bytes): u32 id | u32 snapshot_version |
//!          u64 offset | u32 len | u32 crc32(payload)
//! payloads: bytes de cada componente, na ordem da tabela
//! ```
//!
//! A ordem dos componentes é a do plano da Fase 5
//! (memória→CPU→relógio→threads→VFS→D3D8→áudio/input) e é definida
//! pelo chamador (`emu-core::savestate`); este crate só conhece ids.
//! Carga é tolerante a erro tipado: magic/versão errados, tabela
//! truncada, offset/len fora do arquivo, CRC divergente ou componente
//! obrigatório ausente devolvem `EmuError::Io` com mensagem clara —
//! nunca panic, mesmo com arquivo corrompido/adulterado.

pub use emu_api as api;

use emu_api::snapshot::{SnapshotReader, SnapshotWriter};
use emu_api::{EmuError, EmuResult};

/// Magic do arquivo de savestate.
pub const MAGIC: &[u8; 4] = b"MGST";
/// Versão do formato do contêiner (a dos componentes é separada).
pub const FORMAT_VERSION: u32 = 1;
/// Teto de componentes aceitos (arquivo adulterado não aloca sem fim).
const MAX_COMPONENTS: u32 = 64;
/// Teto de tamanho de um payload aceito na leitura de helpers:
/// memória guest mapeada pode passar de centenas de MB, mas um
/// comprimento absurdo num arquivo corrompido é erro tipado antes de
/// qualquer alocação.
pub const MAX_PAYLOAD: usize = 2 * 1024 * 1024 * 1024;

fn err(msg: impl Into<String>) -> EmuError {
    EmuError::Io(format!("savestate: {}", msg.into()))
}

/// CRC-32 (IEEE, polinômio 0xEDB88320) — tabela gerada em const.
const fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
}

static CRC_TABLE: [u32; 256] = crc_table();

/// CRC-32 dos bytes (detecção de corrupção por componente).
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc = CRC_TABLE[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

/// Writer sobre `Vec<u8>` (inteiros little-endian + bytes crus).
#[derive(Default)]
pub struct Serializer {
    buf: Vec<u8>,
}

impl Serializer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.buf
    }
}

impl SnapshotWriter for Serializer {
    fn write_u8(&mut self, v: u8) -> EmuResult<()> {
        self.buf.push(v);
        Ok(())
    }
    fn write_u16(&mut self, v: u16) -> EmuResult<()> {
        self.buf.extend_from_slice(&v.to_le_bytes());
        Ok(())
    }
    fn write_u32(&mut self, v: u32) -> EmuResult<()> {
        self.buf.extend_from_slice(&v.to_le_bytes());
        Ok(())
    }
    fn write_u64(&mut self, v: u64) -> EmuResult<()> {
        self.buf.extend_from_slice(&v.to_le_bytes());
        Ok(())
    }
    fn write_bytes(&mut self, v: &[u8]) -> EmuResult<()> {
        self.buf.extend_from_slice(v);
        Ok(())
    }
}

/// Reader sobre uma fatia, com checagem de limites em toda leitura.
pub struct Deserializer<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Deserializer<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    /// Bytes ainda não lidos.
    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    /// Exige consumo exato do payload (sobra = formato divergente).
    pub fn finish(&self, what: &str) -> EmuResult<()> {
        if self.remaining() != 0 {
            return Err(err(format!(
                "componente {what}: {} bytes sobrando no payload",
                self.remaining()
            )));
        }
        Ok(())
    }

    fn take(&mut self, n: usize) -> EmuResult<&'a [u8]> {
        if self.remaining() < n {
            return Err(err(format!(
                "payload truncado (pediu {n}, restam {})",
                self.remaining()
            )));
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
}

impl SnapshotReader for Deserializer<'_> {
    fn read_u8(&mut self) -> EmuResult<u8> {
        Ok(self.take(1)?[0])
    }
    fn read_u16(&mut self) -> EmuResult<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn read_u32(&mut self) -> EmuResult<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn read_u64(&mut self) -> EmuResult<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn read_bytes(&mut self, len: usize) -> EmuResult<Vec<u8>> {
        if len > MAX_PAYLOAD {
            return Err(err(format!("comprimento absurdo: {len}")));
        }
        Ok(self.take(len)?.to_vec())
    }
    fn skip_bytes(&mut self, len: usize) -> EmuResult<()> {
        if len > MAX_PAYLOAD {
            return Err(err(format!("comprimento absurdo: {len}")));
        }
        self.take(len).map(|_| ())
    }
}

// --- Helpers de escrita/leitura (sobre os traits) ---------------------------

pub fn write_bool(w: &mut dyn SnapshotWriter, v: bool) -> EmuResult<()> {
    w.write_u8(v as u8)
}

pub fn read_bool(r: &mut dyn SnapshotReader) -> EmuResult<bool> {
    match r.read_u8()? {
        0 => Ok(false),
        1 => Ok(true),
        v => Err(err(format!("bool inválido: {v}"))),
    }
}

pub fn write_i32(w: &mut dyn SnapshotWriter, v: i32) -> EmuResult<()> {
    w.write_u32(v as u32)
}

pub fn read_i32(r: &mut dyn SnapshotReader) -> EmuResult<i32> {
    Ok(r.read_u32()? as i32)
}

pub fn write_f32(w: &mut dyn SnapshotWriter, v: f32) -> EmuResult<()> {
    w.write_u32(v.to_bits())
}

pub fn read_f32(r: &mut dyn SnapshotReader) -> EmuResult<f32> {
    Ok(f32::from_bits(r.read_u32()?))
}

/// Contagem de coleção com teto (arquivo corrompido não pede alocação
/// gigante antes da primeira leitura falhar).
pub fn write_count(w: &mut dyn SnapshotWriter, n: usize) -> EmuResult<()> {
    let n = u32::try_from(n).map_err(|_| err("coleção grande demais"))?;
    w.write_u32(n)
}

pub fn read_count(r: &mut dyn SnapshotReader, max: u32, what: &str) -> EmuResult<usize> {
    let n = r.read_u32()?;
    if n > max {
        return Err(err(format!("contagem absurda de {what}: {n} (teto {max})")));
    }
    Ok(n as usize)
}

pub fn write_str(w: &mut dyn SnapshotWriter, s: &str) -> EmuResult<()> {
    write_count(w, s.len())?;
    w.write_bytes(s.as_bytes())
}

pub fn read_str(r: &mut dyn SnapshotReader) -> EmuResult<String> {
    let n = read_count(r, 1 << 20, "string")?;
    let bytes = r.read_bytes(n)?;
    String::from_utf8(bytes).map_err(|_| err("string não-UTF8 no savestate"))
}

pub fn write_vec(w: &mut dyn SnapshotWriter, v: &[u8]) -> EmuResult<()> {
    write_count(w, v.len())?;
    w.write_bytes(v)
}

pub fn read_vec(r: &mut dyn SnapshotReader) -> EmuResult<Vec<u8>> {
    let n = r.read_u32()? as usize;
    if n > MAX_PAYLOAD {
        return Err(err(format!("vetor absurdo: {n} bytes")));
    }
    r.read_bytes(n)
}

pub fn write_opt_u32(w: &mut dyn SnapshotWriter, v: Option<u32>) -> EmuResult<()> {
    write_bool(w, v.is_some())?;
    w.write_u32(v.unwrap_or(0))
}

pub fn read_opt_u32(r: &mut dyn SnapshotReader) -> EmuResult<Option<u32>> {
    let some = read_bool(r)?;
    let v = r.read_u32()?;
    Ok(some.then_some(v))
}

// --- Contêiner ---------------------------------------------------------------

/// Um componente a gravar: `(id, snapshot_version, payload)`.
pub struct Component<'a> {
    pub id: u32,
    pub version: u32,
    pub payload: &'a [u8],
}

/// Monta o arquivo `MGST` completo a partir dos componentes (na ordem
/// dada — a ordem de serialização do plano).
pub fn pack(components: &[Component<'_>]) -> EmuResult<Vec<u8>> {
    if components.len() > MAX_COMPONENTS as usize {
        return Err(err("componentes demais"));
    }
    let header_len = 12 + components.len() * 24;
    let total: usize = header_len + components.iter().map(|c| c.payload.len()).sum::<usize>();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&(components.len() as u32).to_le_bytes());
    let mut offset = header_len as u64;
    for c in components {
        let len = u32::try_from(c.payload.len())
            .map_err(|_| err("payload grande demais para o contêiner"))?;
        out.extend_from_slice(&c.id.to_le_bytes());
        out.extend_from_slice(&c.version.to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&crc32(c.payload).to_le_bytes());
        offset += c.payload.len() as u64;
    }
    for c in components {
        out.extend_from_slice(c.payload);
    }
    debug_assert_eq!(out.len(), total);
    Ok(out)
}

/// Um componente lido do arquivo (payload emprestado).
#[derive(Debug, Clone, Copy)]
pub struct LoadedComponent<'a> {
    pub id: u32,
    pub version: u32,
    pub payload: &'a [u8],
}

/// Valida o contêiner inteiro (magic, versão, tabela, limites, CRC de
/// cada payload) e devolve os componentes. Nada é aplicado aqui — o
/// chamador decodifica tudo antes de tocar no estado vivo, então um
/// arquivo corrompido nunca deixa a máquina pela metade.
pub fn unpack(data: &[u8]) -> EmuResult<Vec<LoadedComponent<'_>>> {
    if data.len() < 12 {
        return Err(err("arquivo truncado (sem header)"));
    }
    if &data[0..4] != MAGIC {
        return Err(err("magic inválido (não é um savestate MGST)"));
    }
    let rd32 = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
    let rd64 = |at: usize| u64::from_le_bytes(data[at..at + 8].try_into().unwrap());
    let version = rd32(4);
    if version != FORMAT_VERSION {
        return Err(err(format!(
            "versão de formato {version} não suportada (esperada {FORMAT_VERSION}); \
             o savestate foi gravado por outra versão do emulador"
        )));
    }
    let count = rd32(8);
    if count > MAX_COMPONENTS {
        return Err(err(format!("componentes demais: {count}")));
    }
    let table_end = 12usize
        .checked_add(count as usize * 24)
        .ok_or_else(|| err("tabela grande demais"))?;
    if data.len() < table_end {
        return Err(err("arquivo truncado (tabela de componentes)"));
    }
    let mut out = Vec::with_capacity(count as usize);
    let mut seen = std::collections::HashSet::new();
    for i in 0..count as usize {
        let at = 12 + i * 24;
        let id = rd32(at);
        let cversion = rd32(at + 4);
        let offset = rd64(at + 8);
        let len = rd32(at + 16) as usize;
        let crc = rd32(at + 20);
        if !seen.insert(id) {
            return Err(err(format!("componente {id} duplicado")));
        }
        let start = usize::try_from(offset).map_err(|_| err("offset absurdo"))?;
        if start < table_end || start.checked_add(len).is_none_or(|e| e > data.len()) {
            return Err(err(format!(
                "componente {id} fora do arquivo (offset {start}, len {len}, arquivo {})",
                data.len()
            )));
        }
        let payload = &data[start..start + len];
        if crc32(payload) != crc {
            return Err(err(format!("componente {id} corrompido (CRC divergente)")));
        }
        out.push(LoadedComponent {
            id,
            version: cversion,
            payload,
        });
    }
    Ok(out)
}

/// Busca um componente obrigatório por id+versão.
pub fn require<'a>(
    components: &[LoadedComponent<'a>],
    id: u32,
    version: u32,
    name: &str,
) -> EmuResult<&'a [u8]> {
    let c = components
        .iter()
        .find(|c| c.id == id)
        .ok_or_else(|| err(format!("componente obrigatório ausente: {name} (id {id})")))?;
    if c.version != version {
        return Err(err(format!(
            "componente {name} na versão {} (esperada {version}); \
             savestate de outra versão do emulador",
            c.version
        )));
    }
    Ok(c.payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_conhecido() {
        // Vetor clássico: CRC32("123456789") = 0xCBF43926.
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn pack_unpack_roundtrip() {
        let a = vec![1u8, 2, 3];
        let b = vec![9u8; 100];
        let data = pack(&[
            Component { id: 1, version: 1, payload: &a },
            Component { id: 7, version: 3, payload: &b },
        ])
        .unwrap();
        let comps = unpack(&data).unwrap();
        assert_eq!(comps.len(), 2);
        assert_eq!(require(&comps, 1, 1, "a").unwrap(), &[1, 2, 3]);
        assert_eq!(require(&comps, 7, 3, "b").unwrap(), &b[..]);
        assert!(require(&comps, 7, 2, "b").is_err(), "versão divergente");
        assert!(require(&comps, 9, 1, "x").is_err(), "ausente");
    }

    #[test]
    fn corrupcao_vira_erro_tipado_sem_panic() {
        let payload = vec![42u8; 64];
        let data = pack(&[Component { id: 1, version: 1, payload: &payload }]).unwrap();
        // Truncado em todo ponto.
        for cut in 0..data.len() {
            assert!(unpack(&data[..cut]).is_err(), "corte {cut}");
        }
        // Flip de byte em todo ponto: nunca panic; payload flipado = CRC.
        for i in 0..data.len() {
            let mut bad = data.clone();
            bad[i] ^= 0xFF;
            let _ = unpack(&bad);
            if i >= data.len() - payload.len() {
                assert!(unpack(&bad).is_err(), "flip no payload {i}");
            }
        }
        let mut bad = data.clone();
        bad[0] = b'X';
        assert!(unpack(&bad).is_err());
        let mut bad = data.clone();
        bad[4] = 99;
        assert!(unpack(&bad).is_err());
    }

    #[test]
    fn serializer_deserializer() {
        let mut w = Serializer::new();
        w.write_u8(7).unwrap();
        w.write_u16(0x1234).unwrap();
        w.write_u32(0xDEAD_BEEF).unwrap();
        w.write_u64(0x1122_3344_5566_7788).unwrap();
        write_str(&mut w, "olá").unwrap();
        write_vec(&mut w, &[1, 2, 3]).unwrap();
        let bytes = w.into_bytes();
        let mut r = Deserializer::new(&bytes);
        assert_eq!(r.read_u8().unwrap(), 7);
        assert_eq!(r.read_u16().unwrap(), 0x1234);
        assert_eq!(r.read_u32().unwrap(), 0xDEAD_BEEF);
        assert_eq!(r.read_u64().unwrap(), 0x1122_3344_5566_7788);
        assert_eq!(read_str(&mut r).unwrap(), "olá");
        assert_eq!(read_vec(&mut r).unwrap(), vec![1, 2, 3]);
        r.finish("teste").unwrap();
        assert!(r.read_u8().is_err());
    }
}
