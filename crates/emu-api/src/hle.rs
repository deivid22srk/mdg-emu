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
/// Recebe o contexto HLE e o estado da CPU. O valor de retorno vai para `eax`
/// (ou `edx:eax` para 64 bits).
pub type HleHandler = fn(&mut dyn HleContext, &mut Registers) -> EmuResult<u32>;

/// Contexto que as funções HLE usam para ler/escrever a memória do guest e
/// acessar suas próprias tabelas de handles.
///
/// Mantido como trait para `emu-api` não depender de `Machine`.
pub trait HleContext {
    /// Lê um argumento de 32 bits da pilha do guest (convenção `stdcall`).
    fn arg32(&self, index: u32) -> EmuResult<u32>;

    /// Registradores atuais.
    fn regs(&self) -> &Registers;

    /// Acesso mutável aos registradores (retorno em `eax`).
    fn regs_mut(&mut self) -> &mut Registers;

    /// Leitura tipada auxiliar.
    fn memory_read_u32(&mut self, addr: Address) -> EmuResult<u32>;

    /// Escrita tipada auxiliar.
    fn memory_write_u32(&mut self, addr: Address, v: u32) -> EmuResult<()>;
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
