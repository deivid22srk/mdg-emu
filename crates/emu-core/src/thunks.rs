//! Tabela de thunks HLE.
//!
//! Cada import de DLL do sistema vira um endereço especial ("thunk") no espaço
//! do guest. Quando a CPU chega a esse endereço, o `Machine` intercepta,
//! resolve a função HLE e executa o handler.

use emu_api::Address;
use std::collections::HashMap;
use std::rc::Rc;

/// Base dos endereços de thunk (fora do PE principal e dos módulos comuns).
pub const THUNK_BASE: Address = 0x7000_0000;
/// Fim da faixa de thunks.
pub const THUNK_END: Address = 0x7FFF_0000;

/// Mapa thunk → função HLE.
pub struct ThunkTable {
    // `Rc<str>`: `lookup` é chamado a cada iteração do loop principal —
    // clonar duas `String` por hit custava alocações no caminho quente.
    map: HashMap<Address, (Rc<str>, Rc<str>)>,
    next: Address,
    /// Índice denso dos thunks: `slots[i]` é o thunk em
    /// `THUNK_BASE + 16*i`. Os endereços são alocados em sequência
    /// (`next += 16`, sem buracos), então o `lookup` do caminho quente
    /// vira um acesso indexado em vez de um hash — o `HashMap` com
    /// SipHash custava ~1,7–2,1 s por corrida de 2,6 bi no celular
    /// (prethunk), chamado a cada iteração do loop principal.
    /// Só vale enquanto a alocação nunca deu a volta (`dense`); se
    /// `next` algum dia alcançar `THUNK_END`, o índice é abandonado
    /// e o `lookup` volta ao mapa (comportamento idêntico).
    slots: Vec<(Rc<str>, Rc<str>)>,
    dense: bool,
}

impl Default for ThunkTable {
    fn default() -> Self {
        Self {
            map: HashMap::new(),
            next: THUNK_BASE,
            slots: Vec::new(),
            dense: true,
        }
    }
}

impl ThunkTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registra (ou reutiliza) um thunk para `(dll, func)`.
    pub fn register(&mut self, dll: &str, func: &str) -> Address {
        // Reutiliza se já existe.
        for (addr, (d, f)) in &self.map {
            if d.eq_ignore_ascii_case(dll) && f.eq_ignore_ascii_case(func) {
                return *addr;
            }
        }
        let addr = self.next;
        self.next += 16;
        if self.next >= THUNK_END {
            // Volta teórica (exigiria ~1M de thunks): o índice denso
            // deixa de valer — os endereços passariam a colidir com os
            // já alocados. O mapa continua sendo a fonte da verdade.
            self.next = THUNK_BASE;
            self.dense = false;
        }
        let pair = (Rc::from(dll), Rc::from(func));
        if self.dense {
            // `addr` é o próximo da sequência: o índice do slot é
            // `(addr - THUNK_BASE) / 16` e tem que ser o fim do vetor.
            debug_assert_eq!(
                (addr.wrapping_sub(THUNK_BASE) >> 4) as usize,
                self.slots.len()
            );
            self.slots.push(pair.clone());
        }
        self.map.insert(addr, pair);
        addr
    }

    /// Se `eip` for um thunk, devolve `(dll, func)`.
    ///
    /// Caminho rápido (tabela densa): thunks são 16-alinhados e alocados
    /// em sequência a partir de `THUNK_BASE`, sem buracos — um endereço
    /// alinhado dentro da faixa alocada é sempre um thunk registrado, e
    /// qualquer outro endereço nunca está no mapa. Idêntico ao `get` do
    /// mapa; o mapa é consultado quando a tabela densa não vale mais.
    pub fn lookup(&self, eip: Address) -> Option<(Rc<str>, Rc<str>)> {
        if self.dense {
            let off = eip.wrapping_sub(THUNK_BASE);
            if off & 15 == 0 {
                if let Some(slot) = self.slots.get((off >> 4) as usize) {
                    return Some(slot.clone());
                }
            }
            return None;
        }
        self.map.get(&eip).cloned()
    }

    /// Procura o endereço de um thunk já registrado por nome.
    pub fn lookup_by_name(&self, dll: &str, func: &str) -> Option<Address> {
        self.map.iter().find_map(|(addr, (d, f))| {
            (d.eq_ignore_ascii_case(dll) && f.eq_ignore_ascii_case(func)).then_some(*addr)
        })
    }

    /// Quantos thunks registrados.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Está vazia?
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_denso_igual_ao_mapa() {
        let mut t = ThunkTable::new();
        let mut addrs = Vec::new();
        for i in 0..300 {
            let dll = format!("MOD{i}.dll");
            let func = format!("Func{i}");
            addrs.push(t.register(&dll, &func));
        }
        // Todos os registrados resolvem, com os nomes exatos.
        for (i, &a) in addrs.iter().enumerate() {
            let (d, f) = t.lookup(a).expect("thunk registrado");
            assert_eq!(d.as_ref(), format!("MOD{i}.dll"));
            assert_eq!(f.as_ref(), format!("Func{i}"));
        }
        // Endereços não registrados: alinhado além do fim, desalinhado
        // dentro da faixa, abaixo da base e acima do fim — todos None,
        // como o mapa devolveria.
        assert!(t.lookup(THUNK_BASE + 16 * 300).is_none());
        assert!(t.lookup(THUNK_BASE + 4).is_none());
        assert!(t.lookup(THUNK_BASE + 16 * 299 + 8).is_none());
        assert!(t.lookup(THUNK_BASE - 16).is_none());
        assert!(t.lookup(THUNK_END).is_none());
        assert!(t.lookup(0x0040_0000).is_none());
        // Reutilização (case-insensitive) devolve o mesmo endereço e não
        // aloca slot novo.
        let again = t.register("mod0.DLL", "func0");
        assert_eq!(again, addrs[0]);
        assert_eq!(t.len(), 300);
        assert!(t.lookup(addrs[0]).is_some());
    }

    #[test]
    fn lookup_by_name_inalterado() {
        let mut t = ThunkTable::new();
        let a = t.register("KERNEL32.dll", "HeapAlloc");
        assert_eq!(t.lookup_by_name("kernel32.DLL", "heapalloc"), Some(a));
        assert_eq!(t.lookup_by_name("kernel32.dll", "HeapFree"), None);
    }
}
