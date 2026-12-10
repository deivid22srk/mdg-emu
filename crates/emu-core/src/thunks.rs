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
#[derive(Default)]
pub struct ThunkTable {
    // `Rc<str>`: `lookup` é chamado a cada iteração do loop principal —
    // clonar duas `String` por hit custava alocações no caminho quente.
    map: HashMap<Address, (Rc<str>, Rc<str>)>,
    next: Address,
}

impl ThunkTable {
    pub fn new() -> Self {
        Self {
            map: HashMap::new(),
            next: THUNK_BASE,
        }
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
            self.next = THUNK_BASE;
        }
        self.map.insert(addr, (Rc::from(dll), Rc::from(func)));
        addr
    }

    /// Se `eip` for um thunk, devolve `(dll, func)`.
    pub fn lookup(&self, eip: Address) -> Option<(Rc<str>, Rc<str>)> {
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
