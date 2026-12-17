//! Infraestrutura mínima de objetos COM do guest (D3D8 e outros).
//!
//! Cada objeto COM vive numa pequena região da memória do guest:
//!
//! ```text
//! [this+0]  -> ponteiro da vtable (array de endereços de thunk)
//! [this+4]  -> dados específicos do objeto (id, campos...)
//! ```
//!
//! As entradas da vtable apontam para *thunks* HLE registrados com o nome
//! `com:<type>:<index>`. Quando o guest chama `call [vtable+4*index]`, o
//! dispatcher do HLE identifica o método e o `this` (em `ecx`, thiscall).

use std::collections::HashMap;

use emu_api::Address;

/// Um objeto COM alocado no espaço do guest.
#[derive(Debug, Clone)]
pub struct ComObject {
    pub id: u32,
    /// Tipo (`"IDirect3D8"`, `"IDirect3DDevice8"`...).
    pub kind: &'static str,
    /// Endereço do `this` no guest.
    pub this: Address,
    /// Contagem de referências COM (IUnknown). Nasce em 1
    /// (`create_com_object`); `AddRef` incrementa, `Release` decrementa.
    /// O objeto NÃO é removido do registro ao chegar a 0 (o Antz quebra
    /// se remover — o jogo chama métodos em objetos já liberados);
    /// o refcount só decide se o recurso conta como vivo para o
    /// `Reset` (`has_default_pool_resource` ignora refcount == 0).
    /// Antes o `Release` era no-op e os objetos acumulavam — o `Reset`
    /// via os zumbis POOL_DEFAULT e falhava com D3DERR_INVALIDCALL, e
    /// o Madagascar crashava em 0x4ff0b0 num VB nulo.
    pub refcount: u32,
    /// Nome completo de cada método (na ordem da vtable).
    pub methods: Vec<&'static str>,
    /// Dados do objeto (alguns campos numéricos ou ponteiros).
    pub data: Vec<u32>,
}

/// Registro de objetos COM vivos.
#[derive(Default)]
pub struct ComRegistry {
    pub objects: Vec<ComObject>,
    /// Índices `this → posição` / `id → posição` no `Vec` (objetos nunca são
    /// removidos — ver o comentário do refcount — então as posições são
    /// estáveis). Sem isto, `by_this`/`data`/`set_data` varriam a lista
    /// inteira a cada chamada COM (milhares de objetos × milhões de draws).
    by_this_idx: HashMap<Address, usize>,
    by_id_idx: HashMap<u32, usize>,
    next_id: u32,
}

impl ComRegistry {
    pub fn new() -> Self {
        Self {
            objects: Vec::new(),
            by_this_idx: HashMap::new(),
            by_id_idx: HashMap::new(),
            next_id: 1,
        }
    }

    /// Aloca um novo id.
    pub fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Registra um objeto.
    pub fn register(&mut self, obj: ComObject) {
        let pos = self.objects.len();
        self.by_this_idx.insert(obj.this, pos);
        self.by_id_idx.insert(obj.id, pos);
        self.objects.push(obj);
    }

    /// Encontra um objeto pelo `this`.
    pub fn by_this(&self, this: Address) -> Option<&ComObject> {
        self.by_this_idx
            .get(&this)
            .and_then(|&i| self.objects.get(i))
            .filter(|o| o.this == this)
    }

    /// Encontra um objeto pelo id.
    pub fn by_id(&self, id: u32) -> Option<&ComObject> {
        self.by_id_idx
            .get(&id)
            .and_then(|&i| self.objects.get(i))
            .filter(|o| o.id == id)
    }

    /// Muda um campo de dados de um objeto.
    pub fn set_data(&mut self, this: Address, index: usize, value: u32) {
        if let Some(&i) = self.by_this_idx.get(&this) {
            if i < self.objects.len() && self.objects[i].this == this {
                let o = &mut self.objects[i];
                if index < o.data.len() {
                    o.data[index] = value;
                }
            }
        }
    }

    /// Lê um campo de dados de um objeto.
    pub fn data(&self, this: Address, index: usize) -> u32 {
        self.by_this(this)
            .and_then(|o| o.data.get(index).copied())
            .unwrap_or(0)
    }
}

/// Intern de strings do savestate: `kind`/`methods` são `&'static str`
/// (tabelas do código); no load eles vêm do arquivo como `String`.
/// Vazamos uma cópia por string DISTINTA já vista no processo (mapa
/// global) — o conjunto é fechado (nomes de tipos/métodos COM), então
/// loads repetidos não vazam de novo.
pub fn intern(s: &str) -> &'static str {
    static INTERNED: std::sync::LazyLock<
        std::sync::Mutex<HashMap<String, &'static str>>,
    > = std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));
    let mut map = INTERNED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(v) = map.get(s) {
        return v;
    }
    let leaked: &'static str = Box::leak(s.to_string().into_boxed_str());
    map.insert(s.to_string(), leaked);
    leaked
}

impl ComRegistry {
    /// Próximo id a alocar (savestate: ids não podem reusar).
    pub fn next_id(&self) -> u32 {
        self.next_id
    }

    /// Restaura o registro inteiro de uma vez (savestate), rebuildando
    /// os índices `this`/`id`.
    pub fn restore(&mut self, objects: Vec<ComObject>, next_id: u32) {
        self.by_this_idx.clear();
        self.by_id_idx.clear();
        for (pos, obj) in objects.iter().enumerate() {
            self.by_this_idx.insert(obj.this, pos);
            self.by_id_idx.insert(obj.id, pos);
        }
        self.objects = objects;
        self.next_id = next_id.max(1);
    }
}
