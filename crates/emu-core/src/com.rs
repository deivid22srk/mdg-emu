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
    next_id: u32,
}

impl ComRegistry {
    pub fn new() -> Self {
        Self {
            objects: Vec::new(),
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
        self.objects.push(obj);
    }

    /// Encontra um objeto pelo `this`.
    pub fn by_this(&self, this: Address) -> Option<&ComObject> {
        self.objects.iter().find(|o| o.this == this)
    }

    /// Encontra um objeto pelo id.
    pub fn by_id(&self, id: u32) -> Option<&ComObject> {
        self.objects.iter().find(|o| o.id == id)
    }

    /// Muda um campo de dados de um objeto.
    pub fn set_data(&mut self, this: Address, index: usize, value: u32) {
        if let Some(o) = self.objects.iter_mut().find(|o| o.this == this) {
            if index < o.data.len() {
                o.data[index] = value;
            }
        }
    }

    /// Lê um campo de dados de um objeto.
    pub fn data(&self, this: Address, index: usize) -> u32 {
        self.objects
            .iter()
            .find(|o| o.this == this)
            .and_then(|o| o.data.get(index).copied())
            .unwrap_or(0)
    }
}
