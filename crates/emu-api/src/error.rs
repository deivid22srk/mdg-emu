//! Tipos de erro compartilhados.

use core::fmt;

/// Resultado do emulador.
pub type EmuResult<T> = Result<T, EmuError>;

/// Erro genérico do emulador. Os crates podem definir erros próprios, mas
/// convertem para este nas fronteiras públicas.
#[derive(Debug)]
pub enum EmuError {
    /// Falha ao carregar/interpretar um binário PE.
    Pe(String),
    /// Import de DLL do sistema não implementado no HLE.
    UnimplementedImport { dll: String, function: String },
    /// Acesso de memória inválido.
    MemoryFault { address: u32, kind: MemAccess },
    /// Erro de I/O (VFS, arquivos).
    Io(String),
    /// Erro na camada de plataforma (X11, áudio, ...).
    Platform(String),
    /// Erro na camada de GPU/Vulkan.
    Gpu(String),
    /// Instrução x86 não implementada.
    UnimplementedInstruction { eip: u32, bytes: [u8; 15], len: u8 },
    /// O guest pediu para encerrar (ExitProcess/ExitThread).
    GuestExit { code: u32 },
    /// Estado inconsistente / invariante violada.
    Internal(String),
}

/// Direção do acesso de memória.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemAccess {
    Read,
    Write,
    Execute,
}

impl fmt::Display for EmuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EmuError::Pe(m) => write!(f, "erro de PE: {m}"),
            EmuError::UnimplementedImport { dll, function } => {
                write!(f, "import não implementado: {dll}!{function}")
            }
            EmuError::MemoryFault { address, kind } => {
                write!(f, "falha de memória em {address:#010x} ({kind:?})")
            }
            EmuError::Io(m) => write!(f, "erro de I/O: {m}"),
            EmuError::Platform(m) => write!(f, "erro de plataforma: {m}"),
            EmuError::Gpu(m) => write!(f, "erro de GPU: {m}"),
            EmuError::UnimplementedInstruction { eip, len, .. } => {
                write!(f, "instrução não implementada em {eip:#010x} ({len} bytes)")
            }
            EmuError::GuestExit { code } => write!(f, "guest encerrou com código {code}"),
            EmuError::Internal(m) => write!(f, "erro interno: {m}"),
        }
    }
}

impl std::error::Error for EmuError {}

impl From<std::io::Error> for EmuError {
    fn from(e: std::io::Error) -> Self {
        EmuError::Io(e.to_string())
    }
}
