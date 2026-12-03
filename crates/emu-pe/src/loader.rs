//! Loader PE: mapeia um PE no espaço do guest (M3).
//!
//! Nesta fase (M2) só expõe a interface; a implementação completa (relocações,
//! imports → thunks HLE, TLS) vem no M3.

use crate::parse::PeFile;
use emu_api::{Address, EmuError, EmuResult};

/// Resultado do mapeamento de um PE no guest.
#[derive(Debug, Clone)]
pub struct LoadedImage {
    pub base: Address,
    pub entry_point: Address,
    pub size_of_image: u32,
}

/// Carrega imagens PE nos endereços que o próprio PE pede.
pub struct PeLoader {
    /// Próximo endereço sugerido quando `image_base` está ocupada.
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

    /// Mapeia o PE no guest. Implementação completa em M3.
    pub fn load(&mut self, _pe: &PeFile) -> EmuResult<LoadedImage> {
        Err(EmuError::Internal(
            "PeLoader::load será implementado no M3".into(),
        ))
    }
}
