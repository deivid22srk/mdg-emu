//! Utilitários de alocação de páginas dentro do espaço do guest.

/// Alinhamento de página do guest (4 KiB).
pub const PAGE_SIZE: u32 = 4096;

/// Alinha `value` para baixo à página.
pub const fn align_down(value: u32) -> u32 {
    value & !(PAGE_SIZE - 1)
}

/// Alinha `value` para cima à página.
pub const fn align_up(value: u32) -> u32 {
    (value + PAGE_SIZE - 1) & !(PAGE_SIZE - 1)
}

/// Alocador *bump* simples sobre um intervalo `[start, end)` do guest.
///
/// Usado pelo heap do guest e pelo carregador PE para reservar regiões.
#[derive(Debug, Clone)]
pub struct BumpAllocator {
    pub start: u32,
    pub end: u32,
    pub cursor: u32,
}

impl BumpAllocator {
    /// Cria um alocador para `[start, end)`.
    pub fn new(start: u32, end: u32) -> Self {
        let start = align_up(start);
        Self {
            start,
            end: align_down(end),
            cursor: start,
        }
    }

    /// Reserva `size` bytes alinhados a `align` (potência de 2).
    pub fn alloc(&mut self, size: u32, align: u32) -> Option<u32> {
        let align = align.max(1);
        let base = (self.cursor + align - 1) & !(align - 1);
        let next = base.checked_add(size)?;
        if next > self.end {
            return None;
        }
        self.cursor = next;
        Some(base)
    }

    /// Bytes ainda disponíveis.
    pub fn remaining(&self) -> u32 {
        self.end.saturating_sub(self.cursor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bump_alloc_basico() {
        let mut a = BumpAllocator::new(0x1000, 0x2000);
        assert_eq!(a.alloc(16, 4), Some(0x1000));
        assert_eq!(a.alloc(16, 16), Some(0x1010));
        assert_eq!(a.alloc(0x2000, 4), None);
    }

    #[test]
    fn alinhamento() {
        assert_eq!(align_up(0x1001), 0x2000);
        assert_eq!(align_down(0x1fff), 0x1000);
    }
}
