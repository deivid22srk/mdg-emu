//! ABI de chamadas HLE (Host-Level Emulation).
//!
//! Em vez de rodar um Windows inteiro, o código do jogo é executado e as
//! chamadas às DLLs do sistema são **interceptadas** e implementadas
//! nativamente. Cada import vira um *thunk*: um endereço especial no espaço do
//! guest que, ao ser executado, devolve o controle ao host.

use crate::cpu::Registers;
use crate::error::{EmuError, EmuResult};
use crate::Address;

/// Convenção de chamada de uma função HLE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallingConvention {
    /// `WINAPI` em Win32: o chamado limpa a pilha.
    Stdcall,
    /// O chamador limpa a pilha.
    Cdecl,
    /// `this` em `ecx` (objetos COM do MSVC).
    Thiscall,
    /// `fastcall` do MSVC (`ecx`, `edx`).
    Fastcall,
}

/// Categoria de um handle do guest (para os serviços de SO do `HleContext`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandleTag {
    StdIn,
    StdOut,
    StdErr,
    File,
    Event,
    Mutex,
    Semaphore,
    Other,
}

/// Descritor de uma função HLE.
pub struct HleFunction {
    pub dll: &'static str,
    pub name: &'static str,
    pub convention: CallingConvention,
    /// Número de argumentos na pilha (para `stdcall`/`cdecl`).
    pub stack_args: u32,
    pub handler: HleHandler,
}

/// Assinatura de uma função HLE.
///
/// Recebe o contexto HLE (que já dá acesso aos registradores). O valor de
/// retorno vai para `eax`.
pub type HleHandler = fn(&mut dyn HleContext) -> EmuResult<u32>;

/// Serviços que o HLE expõe a todas as DLLs do sistema.
///
/// É implementado pelo `Machine` (em `emu-core`); este crate não depende dele.
pub trait HleContext {
    /// Lê um argumento de 32 bits da pilha do guest (`stdcall`).
    fn arg32(&self, index: u32) -> EmuResult<u32>;

    /// Registradores atuais.
    fn regs(&self) -> &Registers;

    /// Acesso mutável aos registradores (retorno em `eax`).
    fn regs_mut(&mut self) -> &mut Registers;

    /// Leitura tipada auxiliar.
    fn memory_read_u32(&mut self, addr: Address) -> EmuResult<u32>;

    /// Escrita tipada auxiliar.
    fn memory_write_u32(&mut self, addr: Address, v: u32) -> EmuResult<()>;

    /// Lê bytes do guest.
    fn memory_read_buf(&mut self, addr: Address, dst: &mut [u8]) -> EmuResult<()>;

    /// Escreve bytes no guest.
    fn memory_write_buf(&mut self, addr: Address, src: &[u8]) -> EmuResult<()>;

    /// Lê um `u8` do guest.
    fn memory_read_u8(&mut self, addr: Address) -> EmuResult<u8>;

    /// Lê uma string C do guest.
    fn memory_read_cstr(&mut self, addr: Address, max: usize) -> EmuResult<Vec<u8>> {
        let mut out = Vec::new();
        let mut cur = addr;
        while out.len() < max {
            let b = self.memory_read_u8(cur)?;
            if b == 0 {
                break;
            }
            out.push(b);
            cur = cur.wrapping_add(1);
        }
        Ok(out)
    }

    /// Informa se a região está mapeada.
    fn is_mapped(&mut self, addr: Address, len: usize) -> bool;

    // ---- Serviços de SO usados pelos handlers de kernel32 ----

    /// Aloca um handle para um recurso.
    fn alloc_handle(&mut self, tag: HandleTag) -> u32;

    /// Devolve a categoria de um handle.
    fn handle_tag(&self, handle: u32) -> Option<HandleTag>;

    /// Fecha um handle.
    fn close_handle(&mut self, handle: u32) -> bool;

    /// Último erro (`GetLastError`).
    fn last_error(&self) -> u32;

    /// Define o último erro (`SetLastError`).
    fn set_last_error(&mut self, value: u32);

    /// Escreve bytes na saída padrão de diagnóstico.
    fn write_stdout(&mut self, bytes: &[u8]);

    /// Registra o código de saída do guest.
    fn request_exit(&mut self, code: u32);

    /// Endereço-base do módulo principal.
    fn main_module_base(&self) -> Address;
}

/// Registro central de funções HLE, resolvidas na hora do import.
#[derive(Default)]
pub struct HleRegistry {
    pub modules: Vec<HleModule>,
}

/// Um módulo HLE (uma DLL do sistema).
pub struct HleModule {
    pub dll: &'static str,
    pub functions: Vec<HleFunction>,
}

impl HleRegistry {
    /// Cria um registro vazio.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adiciona um módulo.
    pub fn add_module(&mut self, module: HleModule) {
        self.modules.push(module);
    }

    /// Resolve um import `(dll, nome)`. Casa sem diferenciar maiúsculas.
    pub fn resolve(&self, dll: &str, name: &str) -> Option<&HleFunction> {
        self.modules
            .iter()
            .find(|m| m.dll.eq_ignore_ascii_case(dll))
            .and_then(|m| {
                m.functions
                    .iter()
                    .find(|f| f.name.eq_ignore_ascii_case(name))
            })
    }

    /// Lista as funções de um módulo (para diagnóstico).
    pub fn functions_of(&self, dll: &str) -> Option<&[HleFunction]> {
        self.modules
            .iter()
            .find(|m| m.dll.eq_ignore_ascii_case(dll))
            .map(|m| m.functions.as_slice())
    }
}

/// Erro amigável para import ausente (falha rápida e clara, seção 6.3).
pub fn missing_import(dll: &str, function: &str) -> EmuError {
    EmuError::UnimplementedImport {
        dll: dll.to_string(),
        function: function.to_string(),
    }
}
