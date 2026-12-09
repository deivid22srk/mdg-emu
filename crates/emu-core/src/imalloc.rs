//! Alocador de memória de tarefa COM (`IMalloc`, `ole32.dll!CoGetMalloc`).
//!
//! O `launch.exe` do Antz (VB6, via `MSVBVM60.DLL`) pede o alocador de
//! tarefa com `CoGetMalloc(MEMCTX_TASK, &pMalloc)` e usa os métodos do
//! `IMalloc` para alocar/liberar memória de tarefa. Sem ele o loader
//! falha com `import não implementado: ole32.dll!CoGetMalloc`.
//!
//! Desenho:
//! - O `IMalloc` é um objeto COM normal do registro (`create_com`, vtable
//!   de 9 slots: IUnknown + `Alloc`/`Realloc`/`Free`/`GetSize`/
//!   `DidAlloc`/`HeapMinimize`). Todos os métodos usam o heap do guest
//!   (`guest_alloc`/`guest_free`), o mesmo do `CoTaskMemAlloc` — no
//!   Windows real o alocador de tarefa do OLE e o `CoTaskMemAlloc` são o
//!   mesmo alocador, então compartilhar o heap é fiel.
//! - Cada `CoGetMalloc` cria um objeto novo; não há estado por-objeto
//!   (o heap é global), então os objetos são equivalentes ao alocador
//!   único do Windows. Não há singleton guardado (um static vazaria
//!   entre `Machine`s — os testes criam várias).
//! - `AddRef`/`Release` (índices 1/2) seguem o refcount v2: `Release` só
//!   decrementa, **nunca** remove o objeto do registro (o Antz quebra se
//!   remover — ver o comentário no `dispatch` de `d3d8.rs`). O código
//!   aqui é um espelho do handler central de lá — se o central mudar,
//!   mudar aqui também.
//! - Roteamento: o `call_com` em `lib.rs` desvia o kind `"IMalloc"` para
//!   cá; o `d3d8.rs` NÃO foi tocado (território do agente do Antz).
//!
//! `GetSize` devolve 0 para endereço inválido (é o `heap_size` do heap
//! do guest) e `DidAlloc` devolve 1 se o endereço é a base de um bloco
//! vivo do heap do guest, 0 se não — como só existe um alocador de
//! tarefa (o heap do guest), "vivo" equivale a "alocado por este
//! IMalloc". `HeapMinimize` é no-op (o heap do guest não devolve
//! páginas ao host).

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;
use emu_api::{Address, EmuResult};

use crate::Machine;

/// Nomes dos métodos da vtable do `IMalloc`, na ordem: IUnknown
/// (`QueryInterface`, `AddRef`, `Release`) + `Alloc`, `Realloc`,
/// `Free`, `GetSize`, `DidAlloc`, `HeapMinimize`.
pub const IMALLOC_METHODS: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "Alloc",
    "Realloc",
    "Free",
    "GetSize",
    "DidAlloc",
    "HeapMinimize",
];

/// IID_IMalloc = {00000002-0000-0000-C000-000000000046} (bytes
/// little-endian, como o guest os lê).
pub const IID_IMALLOC: [u8; 16] = [
    0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

/// IID_IUnknown = {00000000-0000-0000-C000-000000000046}.
const IID_IUNKNOWN: [u8; 16] = [
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

/// E_NOINTERFACE.
const E_NOINTERFACE: u32 = 0x8000_0402;

/// Cria um objeto `IMalloc` (o alocador de tarefa) no registro COM.
/// Ver o comentário no topo do módulo: um objeto novo por chamada, sem
/// estado por-objeto.
pub fn create_task_allocator(ctx: &mut dyn HleContext) -> Address {
    ctx.create_com("IMalloc", IMALLOC_METHODS, &[0; 4])
}

/// Realoca um bloco do heap do guest, compartilhado pelo
/// `IMalloc::Realloc` e pelo `CoTaskMemRealloc` (no Windows real os
/// dois usam o mesmo alocador de tarefa).
///
/// - `pv == 0`: comporta-se como `Alloc(cb)`.
/// - `pv` inválido (não é base de um bloco vivo): devolve NULL — o
///   `Realloc` real sobre ponteiro inválido é indefinido; NULL é seguro.
/// - Sem memória para o bloco novo: devolve NULL e o bloco original
///   continua vivo (não é liberado).
/// - Senão: aloca o bloco novo, copia `min(tamanho_antigo, cb)` bytes e
///   libera o antigo.
pub fn realloc_task(ctx: &mut dyn HleContext, pv: u32, cb: u32) -> u32 {
    if pv == 0 {
        return ctx.guest_alloc(cb, 8);
    }
    if !ctx.is_live_alloc(pv) {
        return 0;
    }
    let old = ctx.heap_size(pv);
    let new = ctx.guest_alloc(cb, 8);
    if new == 0 {
        return 0;
    }
    // Copia em pedaços (o bloco pode ser grande; não aloca um `Vec` do
    // tamanho inteiro). Se a cópia falhar no meio, o bloco novo já está
    // alocado e o antigo é liberado do mesmo jeito — o conteúdo parcial
    // é melhor que vazar o bloco.
    let n = old.min(cb);
    let mut copied: u32 = 0;
    let mut chunk = [0u8; 4096];
    while copied < n {
        let step = (n - copied).min(4096) as usize;
        if ctx
            .memory_read_buf(pv.wrapping_add(copied), &mut chunk[..step])
            .is_err()
        {
            break;
        }
        if ctx
            .memory_write_buf(new.wrapping_add(copied), &chunk[..step])
            .is_err()
        {
            break;
        }
        copied += step as u32;
    }
    ctx.guest_free(pv);
    new
}

/// Despacha um método do `IMalloc` (`index` = slot da vtable).
/// Devolve `(resultado, nº de argumentos a limpar)` — o mesmo contrato
/// do `dispatch` de `d3d8.rs`.
pub fn dispatch(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => {
            // QueryInterface(riid, ppv) — 2 args. Aceita IUnknown e
            // IMalloc (e `riid == 0`, a leniência do `query_interface`
            // em d3d8.rs). Devolve uma NOVA referência ao mesmo objeto:
            // AddRef (o chamador vai dar Release nela).
            let riid = args[0];
            let out = args[1];
            let mut guid = [0u8; 16];
            if riid != 0 {
                let _ = m.mem.read(riid, &mut guid);
            }
            let accept = riid == 0 || guid == IID_IUNKNOWN || guid == IID_IMALLOC;
            if accept {
                if let Some(o) = m.com.objects.iter_mut().find(|o| o.this == this) {
                    o.refcount = o.refcount.saturating_add(1);
                }
                if out != 0 {
                    m.memory_write_u32(out, this)?;
                }
                Ok((0, 2)) // S_OK
            } else {
                if out != 0 {
                    m.memory_write_u32(out, 0)?;
                }
                Ok((E_NOINTERFACE, 2))
            }
        }
        // AddRef/Release — espelho do handler central em `d3d8::dispatch`
        // (refcount v2: `Release` só decrementa, nunca remove o objeto do
        // registro). No caminho real o `call_com` roteia o `IMalloc`
        // inteiro para cá, então estes braços SÃO o caminho real.
        1 => {
            if let Some(o) = m.com.objects.iter_mut().find(|o| o.this == this) {
                o.refcount = o.refcount.saturating_add(1);
                Ok((o.refcount, 0))
            } else {
                Ok((0, 0))
            }
        }
        2 => {
            if let Some(o) = m.com.objects.iter_mut().find(|o| o.this == this) {
                o.refcount = o.refcount.saturating_sub(1);
                Ok((o.refcount, 0))
            } else {
                Ok((0, 0))
            }
        }
        3 => Ok((m.guest_alloc(args[0], 8), 1)), // Alloc(cb)
        4 => Ok((realloc_task(m, args[0], args[1]), 2)), // Realloc(pv, cb)
        5 => {
            // Free(pv) — NULL é no-op.
            let pv = args[0];
            if pv != 0 {
                m.guest_free(pv);
            }
            Ok((0, 1))
        }
        6 => Ok((m.heap_size(args[0]), 1)), // GetSize(pv) — 0 se inválido
        7 => Ok((u32::from(m.is_live_alloc(args[0])), 1)), // DidAlloc(pv)
        8 => Ok((0, 0)),                    // HeapMinimize() — no-op
        _ => Ok((0, 0)),
    }
}
