//! `emu-core` — estado central (`Machine`) e integração.
//!
//! O `Machine` é o único dono do estado do jogo: memória do guest, registradores,
//! tabelas de handles do HLE e o registro de funções HLE. Sem `Rc<RefCell<..>>`.
//!
//! ## Como o HLE funciona aqui
//!
//! 1. Ao carregar um PE, cada import de DLL do sistema tem a entrada da IAT
//!    reescrita para um **thunk** (endereço em `THUNK_BASE`).
//! 2. O loop de execução, antes de decodificar, checa se `eip` é um thunk.
//!    Se for, lê os argumentos da pilha, chama o handler e devolve o controle
//!    para o endereço de retorno (convenção `stdcall`).

#![deny(unsafe_op_in_unsafe_fn)]

use emu_api::cpu::{CpuBackend, Registers, StepResult};
use emu_api::hle::{CallingConvention, HandleTag, HleContext, HleRegistry};
use emu_api::memory::GuestMemory;
use emu_api::{Address, EmuError, EmuResult};
use emu_cpu::Interpreter;
use emu_input::MouseEdge;
use emu_mem::GuestArena;
use emu_vfs::FileTable;

/// Janela de duplo clique do poll de mouse, em ms virtual do
/// `tick_count` (o padrão do Windows para `GetDoubleClickTime`).
const MOUSE_DBLCLICK_TIME_MS: u32 = 500;
/// Lado do retângulo de duplo clique (`SM_CXDOUBLECLK` padrão = 4 px;
/// o teste usa a metade, retângulo centrado na primeira batida).
const MOUSE_DBLCLICK_PX: i32 = 4;

/// `true` com `EMU_MOUSE_TRACE` definido: loga cada mensagem de mouse
/// postada ao guest pelo poll (diagnóstico sem telefone).
fn mouse_trace_enabled() -> bool {
    use std::sync::OnceLock;
    static TRACE: OnceLock<bool> = OnceLock::new();
    *TRACE.get_or_init(|| std::env::var("EMU_MOUSE_TRACE").is_ok())
}

/// Compara o estado observável da FPU (o `Fpu` não tem `PartialEq`).
/// Usado pelo `EMU_JIT_VERIFY` para detectar divergências do JIT x87.
fn fpu_eq(a: &emu_cpu::x87::Fpu, b: &emu_cpu::x87::Fpu) -> bool {
    a.top == b.top
        && a.control == b.control
        && a.status == b.status
        && (0..8).all(|i| a.st(i).to_bits() == b.st(i).to_bits() && a.is_empty(i) == b.is_empty(i))
}

/// Marcos HLE/COM que vão para o anel diagnóstico (BEGIN/END com
/// insn/frames/ret): as chamadas que delimitam o boot de um jogo
/// (janela, D3D, DI, DS, diálogo de vídeo, espera). Sem isto, no
/// celular não dá para saber se o guest chegou ao CreateDevice ou
/// travou antes — o eprintln se perde e só sobram as fatias.
fn hle_is_milestone(dll: &str, func: &str) -> bool {
    if dll.eq_ignore_ascii_case("com") {
        return matches!(
            func,
            // Sem CreateTexture/VB/IB/CreateSoundBuffer: são centenas
            // no boot e inundariam o anel (a GPU já loga create_texture).
            "IDirect3D8:15"          // CreateDevice
                | "IDirect3DDevice8:14" // Reset
                | "IDirect3DDevice8:15" // Present
                | "IDirect3DDevice8:34" // BeginScene
                | "IDirectInput8:3"     // CreateDevice (DI)
                | "IDirectInput8:4"     // EnumDevices
        );
    }
    matches!(
        func,
        "CreateWindowExA"
            | "ShowWindow"
            | "DialogBoxParamA"
            | "CreateDialogParamA"
            | "Direct3DCreate8"
            | "DirectInput8Create"
            | "DirectSoundCreate"
            | "DirectSoundCreate8"
            | "CoCreateInstance"
            | "CreateThread"
            | "WaitForSingleObject"
            | "WaitForMultipleObjects"
            | "Sleep"
            | "SleepEx"
            | "GetMessageA"
            | "ExitProcess"
            | "TerminateProcess"
    )
}

pub mod affinity;
pub mod com;
pub mod d3d8;
pub mod d3dx_image;
pub mod ddraw;
pub mod directshow;
pub mod dmusic;
pub mod imalloc;
pub mod preview;
pub mod savestate;
pub mod winmm_audio;

/// Contadores de diagnóstico do `mmioOpenA` (despejados como `[mmio]` sob
/// `EMU_PROF`): aberturas que acharam o arquivo (`hit`) vs sínteses de WAV
/// silencioso (`synth`, 1 por caminho distinto — depois da 1ª síntese o
/// overlay tem o arquivo e as próximas aberturas caem no `hit`).
static MMIO_OPEN_HIT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static MMIO_OPEN_SYNTH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Globais de processo dos módulos HLE que o guest observa
/// (`CoInitialize` S_OK/S_FALSE, `timeBeginPeriod`/`timeEndPeriod`,
/// `WSAStartup`, GUIDs, formatos WGL). Viviam como `static` dentro
/// das funções que montam os módulos — fora do alcance do savestate,
/// então um load herdava os valores da trajetória descartada e a
/// execução divergia da contínua (Fase 5, rodada 2). Agora são do
/// crate e o componente de threads os grava/restaura
/// (`hle_globals_snapshot`/`hle_globals_apply`).
pub(crate) static COM_INIT_COUNT: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);
pub(crate) static WSA_INIT_COUNT: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);
pub(crate) static GUID_SEQ: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0x9E37_79B9);
/// Resolução de timer pedida (período -> nº de pedidos ativos).
pub(crate) static TIMER_PERIODS: std::sync::Mutex<std::collections::BTreeMap<u32, u32>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());
/// Formato de pixel escolhido por DC (`wglSetPixelFormat`).
pub(crate) static WGL_PIXEL_FORMATS: std::sync::Mutex<std::collections::BTreeMap<u32, u32>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Foto dos globais HLE acima (savestate).
#[derive(Default)]
pub(crate) struct HleGlobals {
    pub com_init: u32,
    pub wsa_init: u32,
    pub guid_seq: u32,
    pub timer_periods: Vec<(u32, u32)>,
    pub wgl_pixel_formats: Vec<(u32, u32)>,
}

pub(crate) fn hle_globals_snapshot() -> HleGlobals {
    use std::sync::atomic::Ordering::SeqCst;
    HleGlobals {
        com_init: COM_INIT_COUNT.load(SeqCst),
        wsa_init: WSA_INIT_COUNT.load(SeqCst),
        guid_seq: GUID_SEQ.load(SeqCst),
        timer_periods: TIMER_PERIODS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(k, v)| (*k, *v))
            .collect(),
        wgl_pixel_formats: WGL_PIXEL_FORMATS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(k, v)| (*k, *v))
            .collect(),
    }
}

pub(crate) fn hle_globals_apply(g: HleGlobals) {
    use std::sync::atomic::Ordering::SeqCst;
    COM_INIT_COUNT.store(g.com_init, SeqCst);
    WSA_INIT_COUNT.store(g.wsa_init, SeqCst);
    GUID_SEQ.store(g.guid_seq, SeqCst);
    *TIMER_PERIODS.lock().unwrap_or_else(|e| e.into_inner()) =
        g.timer_periods.into_iter().collect();
    *WGL_PIXEL_FORMATS.lock().unwrap_or_else(|e| e.into_inner()) =
        g.wgl_pixel_formats.into_iter().collect();
}

/// `(hit, synth)` do `mmioOpenA` desde o boot.
pub fn mmio_open_stats() -> (u64, u64) {
    use std::sync::atomic::Ordering::Relaxed;
    (MMIO_OPEN_HIT.load(Relaxed), MMIO_OPEN_SYNTH.load(Relaxed))
}

pub mod thunks;

/// Endereço sentinela que marca o retorno de uma chamada host→guest.
pub const GUEST_CALL_SENTINEL: Address = 0xDEAD_0000;

/// Quantas instruções cada thread roda antes de o escalonador trocar (simula o
/// quantum do Windows). Pequeno o bastante para alternar rapidamente entre o
/// `main` e as threads do engine.
pub const THREAD_SLICE: u64 = 20_000;

/// Tamanho da pilha de cada thread de guest (256 KiB).
pub const THREAD_STACK_SIZE: u32 = 256 * 1024;

/// Módulo HLE de `d3d8.dll` (`Direct3DCreate8` + `DebugSetMute`; o resto é COM).
pub fn d3d8_module() -> emu_api::hle::HleModule {
    use emu_api::hle::{CallingConvention, HleFunction, HleModule};
    fn direct3d_create8(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let _sdk = ctx.arg32(0)?;
        let obj = ctx.create_com("IDirect3D8", emu_d3d8::IDIRECT3D8, &[0; 8]);
        Ok(obj)
    }
    // DebugSetMute(BOOL bMute) -> HRESULT: silencia a saída de debug do
    // D3D8. No-op: o jogo (Madagascar) resolve via GetProcAddress num
    // helper lazy-init (0x5279de) depois do load e chama com mute=1; sem
    // handler o run abortava com UnimplementedImport (o binário com o
    // imul correto — 8087ada — toma esse caminho, como no hardware real).
    // CONVENÇÃO: Cdecl, não Stdcall — o código do jogo faz caller-cleanup:
    // o helper dá `pop %ecx` após o call (0x527a5d) e o chamador do helper
    // também dá `pop %ecx` após o call (0x5262a8). Com Stdcall o HLE
    // limpava o arg E o `pop` comia o endereço de retorno — o tail-call
    // para o segundo DebugSetMute lia ret=[esp]=1 e pulava para 0x00000001.
    fn debug_set_mute(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let _mute = ctx.arg32(0)?;
        Ok(0) // S_OK
    }
    HleModule {
        dll: "d3d8.dll",
        functions: vec![
            HleFunction {
                dll: "d3d8.dll",
                name: "Direct3DCreate8",
                convention: CallingConvention::Stdcall,
                stack_args: 1,
                handler: direct3d_create8,
            },
            HleFunction {
                dll: "d3d8.dll",
                name: "DebugSetMute",
                convention: CallingConvention::Cdecl,
                stack_args: 1,
                handler: debug_set_mute,
            },
        ],
    }
}

/// Módulo HLE de `d3d8d.dll` (versão debug do D3D8 — só `DebugSetMute`).
///
/// O helper lazy-init do jogo (0x5279de) resolve o `DebugSetMute` das DUAS
/// DLLs (`d3d8.dll` e `d3d8d.dll`) e chama as duas em sequência (a segunda
/// por tail-call); sem este módulo o run abortava no segundo call com
/// `UnimplementedImport d3d8d.dll!DebugSetMute`.
/// Convenção Cdecl (ver o comentário no `d3d8_module`): o jogo faz
/// caller-cleanup (`pop %ecx` após cada call).
pub fn d3d8d_module() -> emu_api::hle::HleModule {
    use emu_api::hle::{CallingConvention, HleFunction, HleModule};
    fn debug_set_mute(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let _mute = ctx.arg32(0)?;
        Ok(0) // S_OK
    }
    HleModule {
        dll: "d3d8d.dll",
        functions: vec![HleFunction {
            dll: "d3d8d.dll",
            name: "DebugSetMute",
            convention: CallingConvention::Cdecl,
            stack_args: 1,
            handler: debug_set_mute,
        }],
    }
}

/// Módulo HLE mínimo de `ole32.dll` (COM básico).
pub fn ole32_module() -> emu_api::hle::HleModule {
    use emu_api::hle::{CallingConvention, HleFunction, HleModule};
    // Contador de inicializações COM: global do crate
    // (`COM_INIT_COUNT`, entra no savestate) — o apartamento é
    // virtual, mas o contador é real: o segundo `CoInitialize`
    // devolve S_FALSE.
    fn co_initialize(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let reserved = ctx.arg32(0)?;
        if reserved != 0 {
            return Ok(0x8007_0057); // E_INVALIDARG (pvReserved deve ser NULL)
        }
        let prev = COM_INIT_COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(if prev == 0 { 0 } else { 1 }) // S_OK na primeira, S_FALSE depois
    }
    fn co_uninitialize(_ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // Decrementa o contador do CoInitialize (satura em 0).
        let _ = COM_INIT_COUNT.fetch_update(
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
            |c| Some(c.saturating_sub(1)),
        );
        Ok(0)
    }
    fn co_task_mem_alloc(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let size = ctx.arg32(0)?;
        Ok(ctx.guest_alloc(size, 8))
    }
    fn co_task_mem_free(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // CoTaskMemFree(p): o bloco foi alocado por CoTaskMemAlloc
        // (`guest_alloc`) — devolve à free-list. NULL é no-op.
        let p = ctx.arg32(0)?;
        if p != 0 {
            ctx.guest_free(p);
        }
        Ok(0)
    }
    fn co_task_mem_realloc(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // CoTaskMemRealloc(pv, cb): mesmo alocador de tarefa do
        // IMalloc::Realloc — ver `crate::imalloc::realloc_task`.
        let pv = ctx.arg32(0)?;
        let cb = ctx.arg32(1)?;
        Ok(crate::imalloc::realloc_task(ctx, pv, cb))
    }
    // CoGetMalloc(dwMemContext, ppMalloc): devolve o alocador de
    // memória de tarefa COM (interface IMalloc). O `launch.exe` do
    // Antz (VB6, via MSVBVM60.DLL) pede o alocador logo no início; sem
    // ele o loader falha com `import não implementado:
    // ole32.dll!CoGetMalloc`. Só MEMCTX_TASK (1) é válido — qualquer
    // outro contexto é E_INVALIDARG. O IMalloc devolvido é um objeto
    // COM normal (ver `crate::imalloc`); cada chamada cria um objeto
    // novo, mas todos usam o mesmo heap do guest, então são
    // equivalentes ao alocador único do Windows.
    fn co_get_malloc(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let mem_context = ctx.arg32(0)?;
        let out = ctx.arg32(1)?;
        if mem_context != 1 {
            if out != 0 {
                ctx.memory_write_u32(out, 0)?;
            }
            return Ok(0x8007_0057); // E_INVALIDARG
        }
        if out == 0 {
            return Ok(0x8000_4003); // E_POINTER
        }
        let obj = crate::imalloc::create_task_allocator(ctx);
        ctx.memory_write_u32(out, obj)?;
        Ok(0) // S_OK
    }
    // CoCreateInstance(rclsid, pUnkOuter, dwClsContext, riid, ppv).
    //
    // Classes implementadas: CLSID_EAXDirectSound (IKsPropertySet),
    // CLSID_FilterGraph (DirectShow — o cutscene do Antz funciona) e
    // CLSID_DirectSound (IDirectSound8 — os sons do menu do Antz).
    // O `riid` NÃO é validado (leniência deliberada: qualquer interface
    // pedida de uma classe conhecida devolve o objeto); `pUnkOuter != 0`
    // é CLASS_E_NOAGGREGATION e uma classe desconhecida é
    // REGDB_E_CLASSNOTREG (o erro real para uma classe não registrada).
    fn co_create_instance(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let out = ctx.arg32(4)?;
        let outer = ctx.arg32(1)?;
        if outer != 0 {
            if out != 0 {
                ctx.memory_write_u32(out, 0)?;
            }
            return Ok(0x8004_0110); // CLASS_E_NOAGGREGATION
        }
        let mut rclsid = [0u8; 16];
        let clsid_ptr = ctx.arg32(0)?;
        if clsid_ptr != 0 {
            let _ = ctx.memory_read_buf(clsid_ptr, &mut rclsid);
        }
        // CLSID_EAXDirectSound = {EF985E71-D5C7-42D4-BA4D-2D073E2E96F4}
        const CLSID_EAX: [u8; 16] = [
            0x71, 0x5E, 0x98, 0xEF, 0xC7, 0xD5, 0xD4, 0x42, 0xBA, 0x4D, 0x2D, 0x07, 0x3E, 0x2E,
            0x96, 0xF4,
        ];
        if rclsid == CLSID_EAX {
            // Vtable de IKsPropertySet (IUnknown + Set/Get/QuerySupport) mais
            // slots extras (o engine de efeitos chama índices além dos 6
            // básicos). Preenchemos com no-ops.
            const EAX_METHODS: &[&str] = &[
                "QueryInterface",
                "AddRef",
                "Release",
                "Set",
                "Get",
                "QuerySupport",
                "op6",
                "op7",
                "op8",
                "op9",
                "op10",
                "op11",
                "op12",
                "op13",
                "op14",
                "op15",
            ];
            let obj = ctx.create_com("EAXPropertySet", EAX_METHODS, &[0; 4]);
            if out != 0 {
                ctx.memory_write_u32(out, obj)?;
            }
            return Ok(0); // S_OK
        }
        // DirectShow mínimo (cutscene do Antz): o FilterGraph é um stub que
        // finge que o vídeo carregou e terminou — ver
        // crates/emu-core/src/directshow.rs e
        // out/validate-render/directshow-findings.md.
        if rclsid == crate::directshow::CLSID_FILTER_GRAPH {
            let (obj, hr) = crate::directshow::create_filter_graph(ctx);
            if out != 0 {
                ctx.memory_write_u32(out, obj)?;
            }
            return Ok(hr);
        }
        // CLSID_DirectSound = {47D4D946-62E8-11CF-93BC-444553540000}.
        //
        // O Antz cria o objeto DirectSound via CoCreateInstance (não via
        // DirectSoundCreate8) para os sons do menu. Sem ele [0xabe6ec] fica
        // NULL, o loader de buffers (0x4bb411) desiste e a tabela de buffers
        // (0xabe0e0) fica vazia — o menu fault em 0x4bc0c6 ao chamar
        // SetVolume no buffer NULL. Devolvemos um IDirectSound8 válido; os
        // métodos são no-op (áudio mudo) — ver `idirect_sound8` /
        // `idirect_sound_buffer8` em crates/emu-core/src/d3d8.rs.
        const CLSID_DIRECTSOUND: [u8; 16] = [
            0x46, 0xD9, 0xD4, 0x47, 0xE8, 0x62, 0xCF, 0x11, 0x93, 0xBC, 0x44, 0x45, 0x53, 0x54,
            0x00, 0x00,
        ];
        if rclsid == CLSID_DIRECTSOUND {
            let obj = ctx.create_com("IDirectSound8", crate::IDIRECTSOUND8, &[0; 8]);
            if out != 0 {
                ctx.memory_write_u32(out, obj)?;
            }
            return Ok(0); // S_OK
        }
        // DirectMusic (ACHADO-054): Performance/Loader/Segment.
        if crate::dmusic::is_dmusic_clsid(&rclsid) {
            let mut riid = [0u8; 16];
            let riid_ptr = ctx.arg32(3)?;
            if riid_ptr != 0 {
                let _ = ctx.memory_read_buf(riid_ptr, &mut riid);
            }
            let (obj, hr) = crate::dmusic::create(ctx, &rclsid, &riid);
            if out != 0 {
                ctx.memory_write_u32(out, obj)?;
            }
            return Ok(hr);
        }
        if out != 0 {
            ctx.memory_write_u32(out, 0)?;
        }
        Ok(0x8004_0154) // REGDB_E_CLASSNOTREG — classe não registrada
    }
    // StringFromGUID2(rguid, lpsz, cchMax): formata o GUID como
    // "{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}" (38 chars + NUL) em
    // UTF-16. O ctor do CInputDI5Device do Batman (input_vf.dll,
    // 0x6754e77a) usa para nomear o device; sem ele o boot morria com
    // `UnimplementedImport` — o QI do round 7 destravou o caminho até
    // aqui (o callback passou do QI para o `new`). Devolve o nº de
    // caracteres escritos INCLUINDO o NUL (39), ou 0 se o buffer é
    // pequeno demais (cchMax < 39) ou os ponteiros são NULL.
    fn string_from_guid2(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let rguid = ctx.arg32(0)?;
        let lpsz = ctx.arg32(1)?;
        let cch_max = ctx.arg32(2)?;
        // 39 unidades UTF-16: 38 chars + NUL.
        if rguid == 0 || lpsz == 0 || cch_max < 39 {
            return Ok(0);
        }
        let mut guid = [0u8; 16];
        ctx.memory_read_buf(rguid, &mut guid)?;
        let d1 = u32::from_le_bytes(guid[0..4].try_into().unwrap());
        let d2 = u16::from_le_bytes(guid[4..6].try_into().unwrap());
        let d3 = u16::from_le_bytes(guid[6..8].try_into().unwrap());
        let d4 = &guid[8..16];
        let s = format!(
            "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
            d1, d2, d3, d4[0], d4[1], d4[2], d4[3], d4[4], d4[5], d4[6], d4[7]
        );
        debug_assert_eq!(s.chars().count(), 38);
        let mut bytes = Vec::with_capacity(39 * 2);
        for w in s.encode_utf16().chain(std::iter::once(0u16)) {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        ctx.memory_write_buf(lpsz, &bytes)?;
        Ok(39)
    }
    fn string_from_clsid(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // StringFromCLSID(rclsid, lplpsz): aloca (CoTaskMem) a string
        // wide "{...}" e grava o ponteiro em *lplpsz.
        let rguid = ctx.arg32(0)?;
        let out = ctx.arg32(1)?;
        if rguid == 0 || out == 0 {
            return Ok(0x8000_4003); // E_POINTER
        }
        let mut guid = [0u8; 16];
        ctx.memory_read_buf(rguid, &mut guid)?;
        let d1 = u32::from_le_bytes(guid[0..4].try_into().unwrap());
        let d2 = u16::from_le_bytes(guid[4..6].try_into().unwrap());
        let d3 = u16::from_le_bytes(guid[6..8].try_into().unwrap());
        let d4 = &guid[8..16];
        let s = format!(
            "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
            d1, d2, d3, d4[0], d4[1], d4[2], d4[3], d4[4], d4[5], d4[6], d4[7]
        );
        let units: Vec<u16> = s.encode_utf16().chain(std::iter::once(0u16)).collect();
        let p = ctx.guest_alloc((units.len() * 2) as u32, 8);
        if p == 0 {
            return Ok(0x8007_000E); // E_OUTOFMEMORY
        }
        let mut bytes = Vec::with_capacity(units.len() * 2);
        for w in units {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        ctx.memory_write_buf(p, &bytes)?;
        ctx.memory_write_u32(out, p)?;
        Ok(0) // S_OK
    }
    fn co_create_guid(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // CoCreateGuid(pguid): GUID pseudoaleatório (contador+tick).
        let out = ctx.arg32(0)?;
        if out == 0 {
            return Ok(0x8000_4003);
        }
        let a = GUID_SEQ.fetch_add(0x85EB_CA6B, std::sync::atomic::Ordering::Relaxed);
        let b = (ctx.tick_count() ^ a.rotate_left(7)) as u32;
        let mut guid = [0u8; 16];
        guid[0..4].copy_from_slice(&a.to_le_bytes());
        guid[4..8].copy_from_slice(&b.to_le_bytes());
        guid[8..12].copy_from_slice(&(a ^ b).to_le_bytes());
        guid[12..16].copy_from_slice(&b.rotate_left(13).to_le_bytes());
        ctx.memory_write_buf(out, &guid)?;
        Ok(0)
    }
    fn get_running_object_table(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // GetRunningObjectTable(riid, pprot): nenhuma ROT neste emulador.
        let out = ctx.arg32(1)?;
        if out != 0 {
            ctx.memory_write_u32(out, 0)?;
        }
        Ok(0x8004_01E3) // CO_E_OBJNOTREGISTERED-ish
    }
    fn stg_is_storage_file(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // StgIsStorageFile(pwcsName): S_OK se o arquivo existe.
        let name = match ctx.arg32(0) {
            Ok(ptr) if ptr != 0 => ctx
                .memory_read_wide(ptr, 1024)
                .map(|u| String::from_utf16_lossy(&u))
                .unwrap_or_default(),
            _ => String::new(),
        };
        Ok(if ctx.file_attributes(&name) != u32::MAX {
            0
        } else {
            0x8003_0002 // STG_E_FILENOTFOUND
        })
    }
    fn stg_open_storage(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // StgOpenStorage: sem suporte a structured storage (OLE/CFB).
        let out = ctx.arg32(4)?;
        if out != 0 {
            ctx.memory_write_u32(out, 0)?;
        }
        Ok(0x8003_0002)
    }
    fn create_item_moniker(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let out = ctx.arg32(2)?;
        if out != 0 {
            ctx.memory_write_u32(out, 0)?;
        }
        Ok(0x8000_4001) // E_NOTIMPL
    }
    let f = |name: &'static str, stack_args: u32, handler: emu_api::hle::HleHandler| HleFunction {
        dll: "ole32.dll",
        name,
        convention: CallingConvention::Stdcall,
        stack_args,
        handler,
    };
    HleModule {
        dll: "ole32.dll",
        functions: vec![
            f("CoInitialize", 1, co_initialize),
            f("CoUninitialize", 0, co_uninitialize),
            f("CoCreateInstance", 5, co_create_instance),
            f("CoTaskMemAlloc", 1, co_task_mem_alloc),
            f("CoTaskMemFree", 1, co_task_mem_free),
            f("CoTaskMemRealloc", 2, co_task_mem_realloc),
            f("CoGetMalloc", 2, co_get_malloc),
            f("StringFromGUID2", 3, string_from_guid2),
            f("StringFromCLSID", 2, string_from_clsid),
            f("CoCreateGuid", 1, co_create_guid),
            f("GetRunningObjectTable", 2, get_running_object_table),
            f("StgIsStorageFile", 1, stg_is_storage_file),
            f("StgOpenStorage", 5, stg_open_storage),
            f("CreateItemMoniker", 3, create_item_moniker),
        ],
    }
}

/// Módulo HLE mínimo de `winmm.dll` (o engine usa timers).
pub fn winmm_module() -> emu_api::hle::HleModule {
    use emu_api::hle::{CallingConvention, HleFunction, HleModule};
    fn time_get_time(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let t = ctx.tick_count();
        if std::env::var("EMU_TIME_TRACE").is_ok() {
            eprintln!("[timeGetTime] -> {t} ms");
        }
        Ok(t)
    }
    fn time_begin_period(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let period = ctx.arg32(0)?;
        // Limites do timeGetDevCaps (min 1 ms / max 1000 ms).
        if period < 1 || period > 1000 {
            return Ok(97); // TIMERR_NOCANDO
        }
        let mut map = TIMER_PERIODS.lock().unwrap_or_else(|e| e.into_inner());
        *map.entry(period).or_insert(0) += 1;
        Ok(0) // TIMERR_NOERROR
    }
    fn time_end_period(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let period = ctx.arg32(0)?;
        let mut map = TIMER_PERIODS.lock().unwrap_or_else(|e| e.into_inner());
        match map.get_mut(&period) {
            Some(n) => {
                *n -= 1;
                if *n == 0 {
                    map.remove(&period);
                }
                Ok(0) // TIMERR_NOERROR
            }
            None => Ok(97), // TIMERR_NOCANDO — nenhum pedido para esse período
        }
    }
    // Resolução de timer pedida: global do crate (`TIMER_PERIODS`,
    // entra no savestate). A resolução efetiva é o menor período
    // ativo; o timeGetTime já é em ms, então o valor só é estado.
    // timeSetEvent(uDelay, uResolution, lpTimeProc, dwUser, fuEvent):
    // cria um timer multimídia e devolve um id != 0. O callback é
    // disparado do loop principal (`run` → `fire_due_timers`) quando o
    // relógio virtual passa do período; `TIME_ONESHOT` dispara 1×,
    // `TIME_PERIODIC` repete. O SND do Batman usa para agendar áudio.
    fn time_set_event(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let delay = ctx.arg32(0)?;
        let _resolution = ctx.arg32(1)?;
        let callback = ctx.arg32(2)?;
        let user = ctx.arg32(3)?;
        let flags = ctx.arg32(4)?;
        Ok(ctx.timer_set_event(delay, callback, user, flags))
    }
    fn time_kill_event(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let id = ctx.arg32(0)?;
        if ctx.timer_kill_event(id) {
            Ok(0) // TIMERR_NOERROR
        } else {
            Ok(97) // TIMERR_NOCANDO — id desconhecido (já disparou / nunca existiu)
        }
    }
    // timeGetDevCaps(ptc, cbtc): TIMECAPS { wPeriodMin, wPeriodMax }.
    fn time_get_dev_caps(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let out = ctx.arg32(0)?;
        if out != 0 {
            // Periodo minimo/maximo em ms.
            ctx.memory_write_u32(out, 1)?;
            ctx.memory_write_u32(out + 4, 1000)?;
        }
        Ok(0) // TIMERR_NOERROR
    }
    // ---- mmio* (WAV/RIFF) ----
    //
    // O Antz carrega os sons do menu via mmioOpenA/mmioDescend/mmioRead
    // (loader 0x4bce60): abre o .wav, desce no chunk RIFF ('WAVE'), acha
    // o chunk 'fmt ', lê o WAVEFORMATEX (tem que ser PCM, tag 1) e depois
    // o chunk 'data'. O HMMIO é o handle do VFS (`file_open`); o MMCKINFO
    // fica na memória do guest. Sem isso o loader retorna erro 0xe100 e o
    // buffer de som do menu nunca é criado (fault em 0x4bc0c6).
    //
    // MMCKINFO (20 bytes): ckid +0, cksize +4, fccType +8, dwDataOffset
    // +12, dwFlags +16. FourCCs little-endian: 'RIFF'=0x46464952,
    // 'WAVE'=0x45564157, 'fmt '=0x20746d66, 'data'=0x61746164.
    // mmioDescend devolve 0 em sucesso, != 0 em erro.
    fn mmio_open_a(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let name_ptr = ctx.arg32(0)?;
        if name_ptr == 0 {
            return Ok(0);
        }
        let raw = ctx.memory_read_cstr(name_ptr, 260)?;
        let path = String::from_utf8_lossy(&raw).into_owned();
        let h = ctx.file_open(&path, false, false);
        if h != 0 {
            MMIO_OPEN_HIT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return Ok(h);
        }
        if !path.to_ascii_lowercase().ends_with(".wav") {
            return Ok(h);
        }
        // Política de compatibilidade (ACHADO-042): a síntese de WAV
        // silencioso é observável e desligável. Com
        // `EMU_MMIO_SYNTH=off` o `mmioOpenA` devolve NULL como no
        // Windows (o jogo trata o erro / o diagnóstico aparece).
        if matches!(
            std::env::var("EMU_MMIO_SYNTH").ok().as_deref(),
            Some("off") | Some("0") | Some("false")
        ) {
            eprintln!("[mmio] {path} ausente e EMU_MMIO_SYNTH=off — devolvendo NULL");
            return Ok(0);
        }
        {
            // Aviso 1× por caminho: instalação incompleta não pode
            // virar silêncio sem diagnóstico.
            static WARNED: std::sync::OnceLock<
                std::sync::Mutex<std::collections::HashSet<String>>,
            > = std::sync::OnceLock::new();
            let mut warned = WARNED
                .get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if warned.insert(path.clone()) {
                eprintln!(
                    "[mmio] AVISO: {path} ausente — sintetizando WAV silencioso                      (EMU_MMIO_SYNTH=off desliga)"
                );
            }
        }
        // Contador de diagnóstico (despejado como `[mmio]` sob EMU_PROF):
        // quantas vezes o caminho de síntese abaixo rodou (1 por caminho
        // distinto — depois da 1ª síntese o overlay tem o arquivo e as
        // próximas aberturas caem no `h != 0` acima).
        MMIO_OPEN_SYNTH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // WAV ausente na cópia do jogo (ex.: CDAUDIO\PRES*.WAV do Antz,
        // que vinha no CD): sem fallback, o loader de som aborta a
        // criação do buffer (helper 0xe100) e um wrapper posterior
        // chama método em ponteiro nulo (fault de leitura em 0x0 no
        // restart da corrida). Cria um WAV PCM silencioso válido no
        // overlay de escrita sob o MESMO caminho e abre: descend/fmt/
        // data funcionam e o jogo toca silêncio no lugar do efeito.
        let mut wav = Vec::with_capacity(44 + 22050 * 2);
        let data_bytes: u32 = 22050 * 2; // 1 s de silêncio (22050 Hz, mono, 16 bits)
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // canais
        wav.extend_from_slice(&22050u32.to_le_bytes());
        wav.extend_from_slice(&44100u32.to_le_bytes()); // byte rate
        wav.extend_from_slice(&2u16.to_le_bytes()); // block align
        wav.extend_from_slice(&16u16.to_le_bytes()); // bits
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        wav.resize(44 + data_bytes as usize, 0);
        let tmp = ctx.file_open(&path, true, true);
        if tmp == 0 {
            return Ok(0);
        }
        ctx.file_write(tmp, &wav);
        ctx.file_close(tmp);
        Ok(ctx.file_open(&path, false, false))
    }
    fn mmio_descend(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let h = ctx.arg32(0)?;
        let lpck = ctx.arg32(1)?;
        let parent = ctx.arg32(2)?;
        let flags = ctx.arg32(3)?;
        if h == 0 || lpck == 0 {
            return Ok(1);
        }
        const MMIO_FINDCHUNK: u32 = 0x10;
        if parent == 0 {
            // Desce no RIFF: lê 'RIFF' + tamanho + 'WAVE'.
            if ctx.file_seek(h, 0, 0).is_none() {
                return Ok(1);
            }
            let Some(hdr) = ctx.file_read(h, 12) else {
                return Ok(1);
            };
            if hdr.len() < 12 || &hdr[0..4] != b"RIFF" || &hdr[8..12] != b"WAVE" {
                return Ok(1);
            }
            let cksize = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
            ctx.memory_write_u32(lpck, 0x46464952)?; // 'RIFF'
            ctx.memory_write_u32(lpck + 4, cksize)?;
            ctx.memory_write_u32(lpck + 8, 0x45564157)?; // 'WAVE'
                                                         // dwDataOffset = 8 (offset do fccType 'WAVE'): o jogo soma +4
                                                         // para achar o 1º subchunk (12). Com 12, o seek ia para 16 e
                                                         // a busca do 'data' dessincronizava (lia o tamanho do 'fmt '
                                                         // como ckid). Ver 0x4bd0e0: mmioSeek(dwDataOffset+4).
            ctx.memory_write_u32(lpck + 12, 8)?; // dwDataOffset
            ctx.memory_write_u32(lpck + 16, 0)?; // dwFlags
            return Ok(0);
        }
        if flags & MMIO_FINDCHUNK == 0 {
            return Ok(1);
        }
        // Acha o chunk com o ckid pedido, varrendo a partir da posição
        // atual, limitado ao fim do chunk pai.
        let target = ctx.memory_read_u32(lpck)?;
        let p_off = ctx.memory_read_u32(parent + 12).unwrap_or(0);
        let p_size = ctx.memory_read_u32(parent + 4).unwrap_or(0);
        let end = if p_off != 0 || p_size != 0 {
            p_off.wrapping_add(p_size)
        } else {
            ctx.file_size(h).unwrap_or(0)
        };
        loop {
            let pos = ctx.file_tell(h).unwrap_or(0);
            if pos.checked_add(8).map(|e| e > end).unwrap_or(true) {
                return Ok(1);
            }
            let Some(hdr) = ctx.file_read(h, 8) else {
                return Ok(1);
            };
            if hdr.len() < 8 {
                return Ok(1);
            }
            let ckid = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
            let cksize = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
            let data_off = ctx.file_tell(h).unwrap_or(0);
            if ckid == target {
                ctx.memory_write_u32(lpck, ckid)?;
                ctx.memory_write_u32(lpck + 4, cksize)?;
                ctx.memory_write_u32(lpck + 8, 0)?;
                ctx.memory_write_u32(lpck + 12, data_off)?;
                ctx.memory_write_u32(lpck + 16, 0)?;
                return Ok(0);
            }
            // Pula o chunk (tamanho par: arredonda para cima).
            let skip = cksize.wrapping_add(cksize & 1) as i64;
            let next = data_off as i64 + skip;
            if ctx.file_seek(h, next, 0).is_none() {
                return Ok(1);
            }
        }
    }
    fn mmio_read(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let h = ctx.arg32(0)?;
        let pch = ctx.arg32(1)?;
        let cch = ctx.arg32(2)?;
        if h == 0 || pch == 0 || cch == 0 {
            return Ok(0);
        }
        let Some(data) = ctx.file_read(h, cch as usize) else {
            return Ok(0);
        };
        if data.is_empty() {
            return Ok(0);
        }
        ctx.memory_write_buf(pch, &data)?;
        Ok(data.len() as u32)
    }
    fn mmio_ascend(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let h = ctx.arg32(0)?;
        let lpck = ctx.arg32(1)?;
        if h == 0 || lpck == 0 {
            return Ok(1);
        }
        let data_off = ctx.memory_read_u32(lpck + 12)?;
        let cksize = ctx.memory_read_u32(lpck + 4)?;
        let mut end = data_off.wrapping_add(cksize);
        if end & 1 == 1 {
            end = end.wrapping_add(1);
        }
        if ctx.file_seek(h, end as i64, 0).is_none() {
            return Ok(1);
        }
        Ok(0)
    }
    fn mmio_close(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let h = ctx.arg32(0)?;
        if h != 0 {
            ctx.file_close(h);
        }
        Ok(0)
    }
    fn mmio_seek(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let h = ctx.arg32(0)?;
        let off = ctx.arg32(1)? as i32 as i64;
        let origin = ctx.arg32(2)?;
        match ctx.file_seek(h, off, origin) {
            Some(pos) => Ok(pos),
            None => Ok(0xFFFF_FFFF),
        }
    }
    // mmioGetInfo(hmmio, lpmmioinfo, fuInfo): preenche MMIOINFO e lê um
    // bloco do arquivo para o buffer (I/O com buffer). O jogo (0x4bd15b)
    // lê pchNext/pchEndRead e chama mmioAdvance quando o buffer esvazia.
    // MMIOINFO (72 bytes): dwFlags+0, fccIOProc+4, pIOProc+8, wErrorRet+12,
    // htask+16, cchBuffer+20, pchBuffer+24, pchNext+28, pchEndRead+32,
    // pchEndWrite+36, lBufOffset+40, lDiskOffset+44, adwInfo+48/52/56,
    // dwReserved1+60, dwReserved2+64, hmmio+68.
    fn mmio_get_info(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let h = ctx.arg32(0)?;
        let info = ctx.arg32(1)?;
        if h == 0 || info == 0 {
            return Ok(1);
        }
        const BUF_SIZE: u32 = 0x4000; // 16 KiB
        let buf = ctx.guest_alloc(BUF_SIZE, 8);
        if buf == 0 {
            return Ok(1);
        }
        let pos = ctx.file_tell(h).unwrap_or(0);
        let data = ctx.file_read(h, BUF_SIZE as usize).unwrap_or_default();
        let n = data.len() as u32;
        if n > 0 {
            ctx.memory_write_buf(buf, &data)?;
        }
        for off in [0u32, 4, 8, 12, 16] {
            ctx.memory_write_u32(info + off, 0)?;
        }
        ctx.memory_write_u32(info + 20, BUF_SIZE)?; // cchBuffer
        ctx.memory_write_u32(info + 24, buf)?; // pchBuffer
        ctx.memory_write_u32(info + 28, buf)?; // pchNext
        ctx.memory_write_u32(info + 32, buf.wrapping_add(n))?; // pchEndRead
        ctx.memory_write_u32(info + 36, buf.wrapping_add(BUF_SIZE))?; // pchEndWrite
        ctx.memory_write_u32(info + 40, 0)?; // lBufOffset
        ctx.memory_write_u32(info + 44, pos)?; // lDiskOffset
        for off in [48u32, 52, 56, 60, 64] {
            ctx.memory_write_u32(info + off, 0)?;
        }
        ctx.memory_write_u32(info + 68, h)?; // hmmio
        Ok(0)
    }
    // mmioAdvance(hmmio, lpmmioinfo, fuAdvance): o buffer esvaziou
    // (pchNext == pchEndRead); lê o próximo bloco do arquivo.
    fn mmio_advance(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let h = ctx.arg32(0)?;
        let info = ctx.arg32(1)?;
        if h == 0 || info == 0 {
            return Ok(1);
        }
        let pch_buffer = ctx.memory_read_u32(info + 24)?;
        let cch_buffer = ctx.memory_read_u32(info + 20)?;
        let l_disk_offset = ctx.memory_read_u32(info + 44)?;
        let pch_end_read = ctx.memory_read_u32(info + 32)?;
        if pch_buffer == 0 || cch_buffer == 0 {
            return Ok(1);
        }
        let data = ctx.file_read(h, cch_buffer as usize).unwrap_or_default();
        let n = data.len() as u32;
        if n == 0 {
            return Ok(1); // EOF
        }
        ctx.memory_write_buf(pch_buffer, &data)?;
        ctx.memory_write_u32(info + 28, pch_buffer)?; // pchNext
        ctx.memory_write_u32(info + 32, pch_buffer.wrapping_add(n))?; // pchEndRead
        let consumed = pch_end_read.wrapping_sub(pch_buffer);
        let new_disk = l_disk_offset.wrapping_add(consumed);
        ctx.memory_write_u32(info + 44, new_disk)?; // lDiskOffset
        ctx.memory_write_u32(info + 40, new_disk)?; // lBufOffset
        Ok(0)
    }
    // mmioSetInfo(hmmio, lpmmioinfo, fuInfo): valida os argumentos e
    // devolve MMSYSERR_NOERROR. Não há nada para aplicar: o MMIOINFO é o
    // estado (o mmioGetInfo/mmioAdvance o leem da memória do guest) — o
    // jogo só o usa para ajustar flags, e o buffer já está consistente.
    fn mmio_set_info(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let hmmio = ctx.arg32(0)?;
        let info = ctx.arg32(1)?;
        if hmmio == 0 {
            return Ok(5); // MMSYSERR_INVALHANDLE
        }
        if info == 0 || ctx.memory_read_u32(info).is_err() {
            return Ok(11); // MMSYSERR_INVALPARAM
        }
        Ok(0)
    }
    let f = |name: &'static str, stack_args: u32, handler: emu_api::hle::HleHandler| HleFunction {
        dll: "winmm.dll",
        name,
        convention: CallingConvention::Stdcall,
        stack_args,
        handler,
    };
    HleModule {
        dll: "winmm.dll",
        functions: vec![
            f("timeGetTime", 0, time_get_time),
            f("timeBeginPeriod", 1, time_begin_period),
            f("timeEndPeriod", 1, time_end_period),
            f("timeSetEvent", 5, time_set_event),
            f("timeKillEvent", 1, time_kill_event),
            f("timeGetDevCaps", 2, time_get_dev_caps),
            f("mmioOpenA", 3, mmio_open_a),
            f("mmioDescend", 4, mmio_descend),
            f("mmioRead", 3, mmio_read),
            f("mmioAscend", 3, mmio_ascend),
            f("mmioClose", 2, mmio_close),
            f("mmioSeek", 3, mmio_seek),
            f("mmioGetInfo", 3, mmio_get_info),
            f("mmioAdvance", 3, mmio_advance),
            f("mmioSetInfo", 3, mmio_set_info),
            // waveOut/MCI/PlaySound (ACHADO-054): handlers em winmm_audio.
            f(
                "waveOutGetNumDevs",
                0,
                crate::winmm_audio::wave_out_get_num_devs,
            ),
            f(
                "waveOutGetDevCapsA",
                3,
                crate::winmm_audio::wave_out_get_dev_caps_a,
            ),
            f("waveOutOpen", 6, crate::winmm_audio::wave_out_open),
            f("waveOutClose", 1, crate::winmm_audio::wave_out_close),
            f(
                "waveOutPrepareHeader",
                3,
                crate::winmm_audio::wave_out_prepare_header,
            ),
            f(
                "waveOutUnprepareHeader",
                3,
                crate::winmm_audio::wave_out_unprepare_header,
            ),
            f("waveOutWrite", 3, crate::winmm_audio::wave_out_write),
            f("waveOutPause", 1, crate::winmm_audio::wave_out_pause),
            f("waveOutRestart", 1, crate::winmm_audio::wave_out_restart),
            f("waveOutReset", 1, crate::winmm_audio::wave_out_reset),
            f(
                "waveOutGetPosition",
                3,
                crate::winmm_audio::wave_out_get_position,
            ),
            f(
                "waveOutGetVolume",
                2,
                crate::winmm_audio::wave_out_get_volume,
            ),
            f(
                "waveOutSetVolume",
                2,
                crate::winmm_audio::wave_out_set_volume,
            ),
            f(
                "waveOutGetPitch",
                2,
                crate::winmm_audio::wave_out_unsupported,
            ),
            f(
                "waveOutSetPitch",
                2,
                crate::winmm_audio::wave_out_unsupported,
            ),
            f(
                "waveOutGetPlaybackRate",
                2,
                crate::winmm_audio::wave_out_unsupported,
            ),
            f(
                "waveOutSetPlaybackRate",
                2,
                crate::winmm_audio::wave_out_unsupported,
            ),
            f(
                "waveOutBreakLoop",
                1,
                crate::winmm_audio::wave_out_unsupported,
            ),
            f("mciSendStringA", 4, crate::winmm_audio::mci_send_string_a),
            f("mciSendCommandA", 4, crate::winmm_audio::mci_send_command_a),
            f(
                "mciGetErrorStringA",
                3,
                crate::winmm_audio::mci_get_error_string_a,
            ),
            f("PlaySoundA", 3, crate::winmm_audio::play_sound_a),
            f("sndPlaySoundA", 2, crate::winmm_audio::snd_play_sound_a),
            f("auxGetNumDevs", 0, crate::winmm_audio::aux_get_num_devs),
            f("mixerGetNumDevs", 0, crate::winmm_audio::aux_get_num_devs),
        ],
    }
}

/// Nomes dos metodos de `IDirectSound8` (na ordem da vtable COM, apos IUnknown).
pub const IDIRECTSOUND8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "CreateSoundBuffer",
    "GetCaps",
    "DuplicateSoundBuffer",
    "SetCooperativeLevel",
    "Compact",
    "GetSpeakerConfig",
    "SetSpeakerConfig",
    "Initialize",
    "VerifyCertification",
];

/// Nomes dos metodos de `IDirectSoundBuffer8`.
pub const IDIRECTSOUNDBUFFER8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetCaps",
    "GetCurrentPosition",
    "GetFormat",
    "GetVolume",
    "GetPan",
    "GetFrequency",
    "GetStatus",
    "Initialize",
    "Lock",
    "Play",
    "SetCurrentPosition",
    "SetFormat",
    "SetVolume",
    "SetPan",
    "SetFrequency",
    "Stop",
    "Unlock",
    "Restore",
];

/// Nomes dos metodos de `IDirectSoundNotify8`.
pub const IDIRECTSOUNDNOTIFY8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "SetNotificationPositions",
];

/// Nomes dos metodos de `IKsPropertySet`.
pub const IKSPROPERTYSET: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "Set",
    "Get",
    "QuerySupport",
];

/// Nomes dos metodos de `IDirectSound3DBuffer8`.
pub const IDIRECTSOUND3DBUFFER8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetAllParameters",
    "GetConeOutsideVolume",
    "GetConeOrientation",
    "GetConeAngles",
    "GetMaxDistance",
    "GetMinDistance",
    "GetMode",
    "GetPosition",
    "GetVelocity",
    "SetAllParameters",
    "SetConeOutsideVolume",
    "SetConeOrientation",
    "SetConeAngles",
    "SetMaxDistance",
    "SetMinDistance",
    "SetMode",
    "SetPosition",
    "SetVelocity",
];

/// Nomes dos metodos de `IDirectSound3DListener8`.
pub const IDIRECTSOUND3DLISTENER8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetAllParameters",
    "GetDistanceFactor",
    "GetDopplerFactor",
    "GetOrientation",
    "GetPosition",
    "GetRolloffFactor",
    "GetVelocity",
    "SetAllParameters",
    "SetDistanceFactor",
    "SetDopplerFactor",
    "SetOrientation",
    "SetPosition",
    "SetRolloffFactor",
    "SetVelocity",
    "CommitDeferredSettings",
];

/// Métodos de `IDirectInput` (v7, `dinput.dll`): os 9 primeiros de
/// `IDirectInput8` (a v8 só acrescenta `EnumDevicesBySemantics` e
/// `ConfigureDevices`). O Batman usa `DirectInputCreateA`.
pub const IDIRECTINPUT: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "CreateDevice",
    "EnumDevices",
    "GetDeviceStatus",
    "RunControlPanel",
    "Initialize",
    "FindDevice",
];

/// Métodos de `IDirectInput8`.
pub const IDIRECTINPUT8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "CreateDevice",
    "EnumDevices",
    "GetDeviceStatus",
    "RunControlPanel",
    "Initialize",
    "FindDevice",
    "EnumDevicesBySemantics",
    "ConfigureDevices",
];

/// Métodos de `IDirectInputDevice8`.
pub const IDIRECTINPUTDEVICE8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetCapabilities",
    "EnumObjects",
    "GetProperty",
    "SetProperty",
    "Acquire",
    "Unacquire",
    "GetDeviceState",
    "GetDeviceData",
    "SetDataFormat",
    "SetEventNotification",
    "SetCooperativeLevel",
    "GetObjectInfo",
    "GetDeviceInfo",
    "RunControlPanel",
    "Initialize",
    "CreateEffect",
    "EnumEffects",
    "GetEffectInfo",
    "GetForceFeedbackState",
    "SendForceFeedbackCommand",
    "EnumCreatedEffectObjects",
    "Escape",
    "Poll",
    "SendDeviceData",
    "EnumEffectsInFile",
    "WriteEffectToFile",
    "BuildActionMap",
    "SetActionMap",
    "GetImageInfo",
];

/// Módulo HLE mínimo de `dinput.dll` (DirectInput 7).
///
/// O Batman (via `input_vf.dll`) chama `DirectInputCreateA`; sem o módulo
/// o ponteiro fica null. O objeto `IDirectInput` (v7) tem os mesmos 9
/// primeiros métodos da v8, então o dispatch reutiliza `idirect_input8`.
pub fn dinput_module() -> emu_api::hle::HleModule {
    use emu_api::hle::{CallingConvention, HleFunction, HleModule};
    // DirectInputCreateA(hinst, version, ppDirectInput, pUnkOuter)
    fn direct_input_create_a(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // DirectInputCreateA(hinst, dwVersion, lplpDirectInput, punkOuter).
        // A versão (0x0500/0x0700/0x0800) vai em `data[0]`: o `EnumDevices`
        // e o `GetDeviceInfo` codificam o dwDevType no esquema dessa
        // versão (ver `dev_type_for_version` em d3d8.rs).
        let version = ctx.arg32(1)?;
        let out = ctx.arg32(2)?;
        let obj = ctx.create_com("IDirectInput", IDIRECTINPUT, &[version, 0, 0, 0]);
        if out != 0 {
            ctx.memory_write_u32(out, obj)?;
        }
        Ok(0) // DI_OK
    }
    fn f(name: &'static str, stack_args: u32, handler: emu_api::hle::HleHandler) -> HleFunction {
        HleFunction {
            dll: "dinput.dll",
            name,
            convention: CallingConvention::Stdcall,
            stack_args,
            handler,
        }
    }
    HleModule {
        dll: "dinput.dll",
        functions: vec![
            f("DirectInputCreateA", 4, direct_input_create_a),
            f("DirectInputCreateW", 4, direct_input_create_a),
        ],
    }
}

/// Módulo HLE mínimo de `dinput8.dll` (DirectInput 8).
///
/// O engine carrega `dinput8.dll` e chama `DirectInput8Create`; sem o módulo o
/// ponteiro de função fica null e o `LoadLibraryA` falha. Os dispositivos são
/// no-op (a entrada vem do app Android pela camada de plataforma).
pub fn dinput8_module() -> emu_api::hle::HleModule {
    use emu_api::hle::{CallingConvention, HleFunction, HleModule};
    // DirectInput8Create(hinst, version, riid, ppvOut, pUnkOuter)
    fn direct_input8_create(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // DirectInput8Create(hinst, dwVersion, riid, ppvOut, pUnkOuter).
        // A versão vai em `data[0]` (mesmo motivo do `DirectInputCreateA`).
        let version = ctx.arg32(1)?;
        let out = ctx.arg32(3)?;
        let obj = ctx.create_com("IDirectInput8", IDIRECTINPUT8, &[version, 0, 0, 0, 0, 0]);
        // Slots de `data`: [0]=versão pedida na criação, [1..3] livres,
        // [4]=hinst de `Initialize`, [5]=versão de `Initialize`.
        if out != 0 {
            ctx.memory_write_u32(out, obj)?;
        }
        Ok(0) // DI_OK
    }
    fn f(name: &'static str, stack_args: u32, handler: emu_api::hle::HleHandler) -> HleFunction {
        HleFunction {
            dll: "dinput8.dll",
            name,
            convention: CallingConvention::Stdcall,
            stack_args,
            handler,
        }
    }
    HleModule {
        dll: "dinput8.dll",
        functions: vec![f("DirectInput8Create", 5, direct_input8_create)],
    }
}

/// Módulo HLE mínimo de `dsound.dll` (DirectSound 8).
pub fn dsound_module() -> emu_api::hle::HleModule {
    use emu_api::hle::{CallingConvention, HleFunction, HleModule};
    // DirectSoundCreate8(guid, ppDS8, pUnkOuter): devolve um objeto COM.
    // Os dados nascem com os defaults do DirectSound: cooperative level
    // DSSCL_NORMAL(1), hwnd 0, speaker config
    // DSSPEAKER_STEREO|GEOMETRY_NARROW (0x12).
    fn direct_sound_create8(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let out = ctx.arg32(1)?;
        let obj = ctx.create_com("IDirectSound8", IDIRECTSOUND8, &[1, 0, 0x12, 0, 0, 0, 0, 0]);
        if out != 0 {
            ctx.memory_write_u32(out, obj)?;
        }
        Ok(0) // DS_OK
    }
    fn f(name: &'static str, stack_args: u32, handler: emu_api::hle::HleHandler) -> HleFunction {
        HleFunction {
            dll: "dsound.dll",
            name,
            convention: CallingConvention::Stdcall,
            stack_args,
            handler,
        }
    }
    HleModule {
        dll: "dsound.dll",
        functions: vec![
            f("DirectSoundCreate8", 3, direct_sound_create8),
            // O import por ordinal #11 e' o DirectSoundCreate8.
            f("ord#11", 3, direct_sound_create8),
            // DirectSoundCreate (ordinal #1): devolve um IDirectSound.
            // A vtable de IDirectSound (11 métodos) é um prefixo da de
            // IDirectSound8 (12 métodos, +VerifyCertification); o objeto
            // IDirectSound8 serve para os dois — o jogo só chama os
            // slots 0–10. O SND do Batman importa por ordinal.
            f("DirectSoundCreate", 3, direct_sound_create8),
            f("ord#1", 3, direct_sound_create8),
        ],
    }
}

/// Módulo HLE mínimo de `shell32.dll`.
///
/// O engine usa `SHGetFolderPathA` para achar a pasta de documentos/saves.
pub fn shell32_module() -> emu_api::hle::HleModule {
    use emu_api::hle::{CallingConvention, HleFunction, HleModule};
    // SHGetFolderPathA(hwndOwner, nFolder, hToken, dwFlags, pszPath)
    fn sh_get_folder_path_a(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let folder = ctx.arg32(1)?;
        let out = ctx.arg32(4)?;
        // CSIDL_PERSONAL(0x0005) / CSIDL_APPDATA(0x001a) etc. mapeiam para
        // `C:\Documents and Settings\...`; simplificamos para uma pasta real.
        let path = match folder & 0xFFFF {
            0x001a => "C:\\WINDOWS\\Application Data",
            0x0023 => "C:\\WINDOWS\\Application Data",
            _ => "C:\\Documents and Settings\\User\\My Documents",
        };
        if out != 0 {
            ctx.memory_write_buf(out, path.as_bytes())?;
            ctx.memory_write_buf(out + path.len() as u32, &[0])?;
        }
        Ok(0) // S_OK
    }
    // SHGetSpecialFolderPathA(hwndOwner, lpszPath, csidl, fCreate)
    // BOOL, stdcall, 4 args. O Bob Esponja (sb4.exe) chama com
    // csidl=0x2e (CSIDL_COMMON_DOCUMENTS) para montar o caminho do
    // save-game (`"%s\last.sb4"` / `"%s\%s.sb4"`, helpers 0x40b4c0 e
    // 0x40b550) e CHECA o retorno (`test %eax,%eax; je` em 0x40b515 e
    // 0x40b59c): FALSE pula a concatenação e o save não acontece.
    // No Windows real o 0x2e seria
    // "C:\Documents and Settings\All Users\Documents", mas o VFS não
    // tem essa árvore: todo caminho guest resolve sob a raiz do jogo,
    // e o diretório do jogo É `C:\` no guest (`GetModuleFileNameA`
    // devolve `C:\sb4.exe`; o CWD é o diretório do exe). Devolve o
    // diretório do exe — para qualquer CSIDL, não só o 0x2e — então o
    // save cai ao lado do jogo (`C:\last.sb4` -> raiz do jogo) e o
    // load o reencontra pelo mesmo caminho. fCreate=FALSE: não cria
    // diretório (o diretório do exe já existe).
    fn sh_get_special_folder_path_a(
        ctx: &mut dyn emu_api::hle::HleContext,
    ) -> emu_api::EmuResult<u32> {
        let out = ctx.arg32(1)?;
        let _csidl = ctx.arg32(2)?;
        let _f_create = ctx.arg32(3)?;
        let module = ctx.module_path();
        let mut dir = match module.rfind('\\') {
            Some(i) if i > 0 => module[..i].to_string(),
            _ => "C:".to_string(),
        };
        if !dir.ends_with('\\') {
            dir.push('\\');
        }
        if out != 0 {
            ctx.memory_write_buf(out, dir.as_bytes())?;
            ctx.memory_write_buf(out + dir.len() as u32, &[0])?;
        }
        Ok(1) // TRUE
    }
    fn sh_browse_for_folder_a(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // SHBrowseForFolderA: sem UI de seleção de pasta headless —
        // NULL (usuário cancelou).
        let _ = ctx.arg32(0)?;
        Ok(0)
    }
    fn sh_get_malloc(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // SHGetMalloc(*ppMalloc): o alocador de tarefa COM existente.
        let out = ctx.arg32(0)?;
        if out == 0 {
            return Ok(0x8000_4003);
        }
        let obj = crate::imalloc::create_task_allocator(ctx);
        ctx.memory_write_u32(out, obj)?;
        Ok(0)
    }
    fn sh_get_path_from_id_list_a(
        ctx: &mut dyn emu_api::hle::HleContext,
    ) -> emu_api::EmuResult<u32> {
        // SHGetPathFromIDListA(pidl, pszPath): raiz do drive.
        let out = ctx.arg32(1)?;
        if out != 0 {
            ctx.memory_write_buf(out, b"C:\\")?;
            ctx.memory_write_buf(out + 3, &[0])?;
        }
        Ok(1)
    }
    fn f(name: &'static str, stack_args: u32, handler: emu_api::hle::HleHandler) -> HleFunction {
        HleFunction {
            dll: "shell32.dll",
            name,
            convention: CallingConvention::Stdcall,
            stack_args,
            handler,
        }
    }
    HleModule {
        dll: "shell32.dll",
        functions: vec![
            f("SHGetFolderPathA", 5, sh_get_folder_path_a),
            f("SHGetSpecialFolderPathA", 4, sh_get_special_folder_path_a),
            f("SHBrowseForFolderA", 1, sh_browse_for_folder_a),
            f("SHGetMalloc", 1, sh_get_malloc),
            f("SHGetPathFromIDListA", 2, sh_get_path_from_id_list_a),
        ],
    }
}

/// Módulo HLE mínimo de `version.dll`: sem recursos de versão do
/// guest expostos — tamanho 0 / FALSE (o chamador trata como
/// "sem informação de versão", como um arquivo sem VS_VERSIONINFO).
pub fn version_module() -> emu_api::hle::HleModule {
    use emu_api::hle::{CallingConvention, HleFunction, HleModule};
    fn get_file_version_info_size_a(
        ctx: &mut dyn emu_api::hle::HleContext,
    ) -> emu_api::EmuResult<u32> {
        let out = ctx.arg32(1)?;
        if out != 0 {
            ctx.memory_write_u32(out, 0)?;
        }
        Ok(0)
    }
    fn get_file_version_info_a(_ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        Ok(0)
    }
    fn ver_query_value_a(_ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        Ok(0)
    }
    fn f(name: &'static str, stack_args: u32, handler: emu_api::hle::HleHandler) -> HleFunction {
        HleFunction {
            dll: "version.dll",
            name,
            convention: CallingConvention::Stdcall,
            stack_args,
            handler,
        }
    }
    HleModule {
        dll: "version.dll",
        functions: vec![
            f("GetFileVersionInfoSizeA", 2, get_file_version_info_size_a),
            f("GetFileVersionInfoSizeW", 2, get_file_version_info_size_a),
            f("GetFileVersionInfoA", 3, get_file_version_info_a),
            f("GetFileVersionInfoW", 3, get_file_version_info_a),
            f("VerQueryValueA", 4, ver_query_value_a),
            f("VerQueryValueW", 4, ver_query_value_a),
        ],
    }
}

/// Módulo HLE mínimo de `comctl32.dll` (common controls).
///
/// O `antzextremeracing.exe` importa só `ord#17` = `InitCommonControlsEx`
/// por ordinal. As duas `Init*` são no-op que devolvem TRUE (nenhum
/// controle visual é criado de fato — a UI é do guest). `ImageList_Create`
/// devolve um handle fake não-nulo e `ImageList_Destroy` TRUE: stub
/// mínimo para código que aloca uma image list no boot não abortar;
/// nenhum pixel sai daí.
pub fn comctl32_module() -> emu_api::hle::HleModule {
    use emu_api::hle::{CallingConvention, HleFunction, HleModule};
    fn init_common_controls_ex(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let _picce = ctx.arg32(0)?;
        Ok(1) // TRUE
    }
    fn init_common_controls(_ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        Ok(1) // TRUE
    }
    fn image_list_create(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // ImageList_Create(cx, cy, flags, cInitial, cGrow): handle fake.
        for i in 0..5 {
            let _ = ctx.arg32(i)?;
        }
        Ok(ctx.alloc_handle(HandleTag::Other))
    }
    fn image_list_destroy(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let himl = ctx.arg32(0)?;
        if himl != 0 {
            ctx.close_handle(himl);
        }
        Ok(1) // TRUE
    }
    fn f(name: &'static str, stack_args: u32, handler: emu_api::hle::HleHandler) -> HleFunction {
        HleFunction {
            dll: "comctl32.dll",
            name,
            convention: CallingConvention::Stdcall,
            stack_args,
            handler,
        }
    }
    HleModule {
        dll: "comctl32.dll",
        functions: vec![
            f("InitCommonControlsEx", 1, init_common_controls_ex),
            // O import por ordinal #17 é o InitCommonControlsEx.
            f("ord#17", 1, init_common_controls_ex),
            f("InitCommonControls", 0, init_common_controls),
            f("ImageList_Create", 5, image_list_create),
            f("ImageList_Destroy", 1, image_list_destroy),
        ],
    }
}

/// Módulo HLE mínimo de `ddraw.dll` (DirectDraw 7).
///
/// Funções flat de criação/enumeração; os objetos COM vivem em
/// `crate::ddraw` (dispatch próprio, roteado no `call_com`). Stub
/// aproximado documentado lá.
pub fn ddraw_module() -> emu_api::hle::HleModule {
    use emu_api::hle::{CallingConvention, HleFunction, HleModule};
    // DirectDrawCreate(lpGUID, lplpDD, pUnkOuter) -> DD_OK + IDirectDraw (v1).
    fn direct_draw_create(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let _guid = ctx.arg32(0)?;
        let out = ctx.arg32(1)?;
        if out == 0 {
            return Ok(0x8000_4003); // E_POINTER
        }
        let obj = crate::ddraw::create_direct_draw(ctx);
        ctx.memory_write_u32(out, obj)?;
        Ok(0) // DD_OK
    }
    // DirectDrawCreateEx(lpGUID, lplpDD, riid, pUnkOuter): objeto da
    // versão pedida na IID (IDirectDraw/2/3/4/7, ACHADO-054);
    // IID desconhecida é E_NOINTERFACE com *lplpDD = NULL, como na
    // API real. riid NULL é leniência (cai no v7).
    fn direct_draw_create_ex(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let _guid = ctx.arg32(0)?;
        let out = ctx.arg32(1)?;
        let riid = ctx.arg32(2)?;
        if out == 0 {
            return Ok(0x8000_4003); // E_POINTER
        }
        if riid == 0 {
            let obj = crate::ddraw::create_direct_draw_kind(
                ctx,
                "IDirectDraw7",
                crate::ddraw::IDIRECTDRAW7,
            );
            ctx.memory_write_u32(out, obj)?;
            return Ok(0); // DD_OK
        }
        let mut guid = [0u8; 16];
        let _ = ctx.memory_read_buf(riid, &mut guid);
        match crate::ddraw::device_kind_for_iid(&guid) {
            Some((kind, methods)) => {
                let obj = crate::ddraw::create_direct_draw_kind(ctx, kind, methods);
                ctx.memory_write_u32(out, obj)?;
                Ok(0) // DD_OK
            }
            None => {
                ctx.memory_write_u32(out, 0)?;
                Ok(0x8000_0402) // E_NOINTERFACE
            }
        }
    }
    fn enumerate_ex_a(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        crate::ddraw::enumerate(ctx, false, true)
    }
    fn enumerate_ex_w(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        crate::ddraw::enumerate(ctx, true, true)
    }
    fn enumerate_a(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        crate::ddraw::enumerate(ctx, false, false)
    }
    fn enumerate_w(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        crate::ddraw::enumerate(ctx, true, false)
    }
    fn f(name: &'static str, stack_args: u32, handler: emu_api::hle::HleHandler) -> HleFunction {
        HleFunction {
            dll: "ddraw.dll",
            name,
            convention: CallingConvention::Stdcall,
            stack_args,
            handler,
        }
    }
    HleModule {
        dll: "ddraw.dll",
        functions: vec![
            f("DirectDrawCreate", 3, direct_draw_create),
            f("DirectDrawCreateEx", 4, direct_draw_create_ex),
            f("DirectDrawEnumerateExA", 3, enumerate_ex_a),
            f("DirectDrawEnumerateExW", 3, enumerate_ex_w),
            f("DirectDrawEnumerateA", 2, enumerate_a),
            f("DirectDrawEnumerateW", 2, enumerate_w),
        ],
    }
}

/// Módulo HLE mínimo de `wsock32.dll` (Winsock 1.1).
///
/// O Batman (`NetDll_vf.dll`) importa 1 função por ordinal (ord#116).
/// Mapeamento de ordinais conforme a spec do Wine
/// (`dlls/wsock32/wsock32.spec`, que reproduz a numeração do
/// `wsock32.dll` real): 1=accept, 2=bind, 3=closesocket, 4=connect,
/// 5=getpeername, 6=getsockname, 7=getsockopt, 8=htonl, 9=htons,
/// 10=inet_addr, 11=inet_ntoa, 12=ioctlsocket, 13=listen, 14=ntohl,
/// 15=ntohs, 16=recv, 17=recvfrom, 18=select, 19=send, 20=sendto,
/// 21=setsockopt, 22=shutdown, 23=socket, 52=gethostbyname,
/// 57=gethostname, 101..114=WSAAsync*/WSA* (bloqueantes),
/// 115=WSAStartup, 116=WSACleanup, 151=__WSAFDIsSet.
/// Portanto ord#116 == WSACleanup (certeza alta: a spec do Wine é a
/// fonte que este projeto já usa para contagens de superfície).
///
/// Sem rede real: sockets são handles fake (`HandleTag::Other` do
/// `Machine`, via `ctx.alloc_handle` — nenhum outro módulo usa essa
/// tag). Semântica segura documentada por função abaixo; onde o
/// comportamento real seria bloquear (accept/recv/select), devolvemos
/// erro de não-pronto ou 0 resultados em vez de bloquear o guest.
/// O refcount de `WSAStartup` segue o precedente de `COM_INIT_COUNT`
/// em `ole32_module` (estático `AtomicU32`).
pub fn wsock32_module() -> emu_api::hle::HleModule {
    use emu_api::hle::{CallingConvention, HleFunction, HleModule};
    const SOCKET_ERROR: u32 = 0xFFFF_FFFF; // -1
    const INVALID_SOCKET: u32 = 0xFFFF_FFFF;
    const WSANOTINITIALISED: u32 = 10093;
    const WSANOTNITSOCK: u32 = 10038;
    const WSAEFAULT: u32 = 10014;
    const WSAEINVAL: u32 = 10022;
    const WSAEWOULDBLOCK: u32 = 10035;
    const WSAHOST_NOT_FOUND: u32 = 11001;
    const WSAVERNOTSUPPORTED: u32 = 10092;
    fn wsa_inited() -> bool {
        WSA_INIT_COUNT.load(std::sync::atomic::Ordering::SeqCst) > 0
    }
    fn fail(ctx: &mut dyn emu_api::hle::HleContext, code: u32) -> emu_api::EmuResult<u32> {
        ctx.set_last_error(code);
        Ok(SOCKET_ERROR)
    }
    fn sock_ok(ctx: &dyn emu_api::hle::HleContext, s: u32) -> bool {
        ctx.handle_tag(s) == Some(HandleTag::Other)
    }
    fn check(ctx: &mut dyn emu_api::hle::HleContext, s: u32) -> emu_api::EmuResult<Option<u32>> {
        if !wsa_inited() {
            return Ok(Some(WSANOTINITIALISED));
        }
        if !sock_ok(ctx, s) {
            return Ok(Some(WSANOTNITSOCK));
        }
        Ok(None)
    }
    fn write_sockaddr_in(
        ctx: &mut dyn emu_api::hle::HleContext,
        name: u32,
    ) -> emu_api::EmuResult<()> {
        // sockaddr_in mínimo: sin_family=AF_INET(2), resto zerado (0.0.0.0:0).
        let mut sa = [0u8; 16];
        sa[0..2].copy_from_slice(&2u16.to_le_bytes());
        ctx.memory_write_buf(name, &sa)
    }

    fn wsa_startup(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let req = ctx.arg32(0)?;
        let lp = ctx.arg32(1)?;
        if lp == 0 {
            return Ok(WSANOTINITIALISED);
        }
        // WSADATA (396 bytes): wVersion, wHighVersion, szDescription[257],
        // szSystemStatus[129], iMaxUdpDg, lpVendorInfo. Anunciamos 2.2.
        let mut buf = [0u8; 396];
        buf[0..2].copy_from_slice(&0x0202u16.to_le_bytes());
        buf[2..4].copy_from_slice(&0x0202u16.to_le_bytes());
        let desc = b"WinSock 2.2";
        buf[4..4 + desc.len()].copy_from_slice(desc);
        let status = b"Running";
        buf[261..261 + status.len()].copy_from_slice(status);
        buf[390..392].copy_from_slice(&512u16.to_le_bytes());
        ctx.memory_write_buf(lp, &buf)?;
        let major = req & 0xFF;
        if major != 1 && major != 2 {
            // wVersion já recebeu a maior suportada (2.2), como no MSDN.
            return Ok(WSAVERNOTSUPPORTED);
        }
        WSA_INIT_COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(0)
    }
    fn wsa_cleanup(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // NOTA: sockets abertos NÃO são invalidados (o real invalida);
        // o refcount é só o de inicialização.
        let prev = WSA_INIT_COUNT.load(std::sync::atomic::Ordering::SeqCst);
        if prev == 0 {
            return fail(ctx, WSANOTINITIALISED);
        }
        WSA_INIT_COUNT.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        Ok(0)
    }
    fn socket_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let af = ctx.arg32(0)?;
        let ty = ctx.arg32(1)?;
        let _protocol = ctx.arg32(2)?;
        if !wsa_inited() {
            ctx.set_last_error(WSANOTINITIALISED);
            return Ok(INVALID_SOCKET);
        }
        // AF_INET(2)/AF_UNSPEC(0) e SOCK_STREAM/DGRAM/RAW são os únicos
        // que o Winsock 1.1 conhece; o resto é WSAEINVAL.
        if (af != 2 && af != 0) || !(1..=3).contains(&ty) {
            ctx.set_last_error(WSAEINVAL);
            return Ok(INVALID_SOCKET);
        }
        Ok(ctx.alloc_handle(HandleTag::Other))
    }
    fn bind_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let s = ctx.arg32(0)?;
        let name = ctx.arg32(1)?;
        let _len = ctx.arg32(2)?;
        if let Some(e) = check(ctx, s)? {
            return fail(ctx, e);
        }
        if name == 0 {
            return fail(ctx, WSAEFAULT);
        }
        Ok(0) // endereço fake aceito sem registro real
    }
    fn listen_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let s = ctx.arg32(0)?;
        let _backlog = ctx.arg32(1)?;
        if let Some(e) = check(ctx, s)? {
            return fail(ctx, e);
        }
        Ok(0)
    }
    fn connect_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let s = ctx.arg32(0)?;
        let name = ctx.arg32(1)?;
        let _len = ctx.arg32(2)?;
        if let Some(e) = check(ctx, s)? {
            return fail(ctx, e);
        }
        if name == 0 {
            return fail(ctx, WSAEFAULT);
        }
        Ok(0) // "conectado" fake: send finge sucesso, recv devolve 0 (EOF)
    }
    fn accept_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let s = ctx.arg32(0)?;
        let _addr = ctx.arg32(1)?;
        let _addrlen = ctx.arg32(2)?;
        if let Some(e) = check(ctx, s)? {
            ctx.set_last_error(e);
            return Ok(INVALID_SOCKET);
        }
        // Nenhuma conexão pendente de verdade: em vez de bloquear como
        // o accept real, devolvemos o equivalente não-bloqueante.
        ctx.set_last_error(WSAEWOULDBLOCK);
        Ok(INVALID_SOCKET)
    }
    fn getpeername_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let s = ctx.arg32(0)?;
        let name = ctx.arg32(1)?;
        let len_ptr = ctx.arg32(2)?;
        if let Some(e) = check(ctx, s)? {
            return fail(ctx, e);
        }
        if name == 0 {
            return fail(ctx, WSAEFAULT);
        }
        write_sockaddr_in(ctx, name)?;
        if len_ptr != 0 {
            ctx.memory_write_u32(len_ptr, 16)?;
        }
        Ok(0)
    }
    fn getsockname_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        getpeername_fn(ctx)
    }
    fn getsockopt_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let s = ctx.arg32(0)?;
        let _level = ctx.arg32(1)?;
        let _optname = ctx.arg32(2)?;
        let optval = ctx.arg32(3)?;
        let optlen_ptr = ctx.arg32(4)?;
        if let Some(e) = check(ctx, s)? {
            return fail(ctx, e);
        }
        if optval == 0 || optlen_ptr == 0 {
            return fail(ctx, WSAEFAULT);
        }
        ctx.memory_write_u32(optval, 0)?;
        ctx.memory_write_u32(optlen_ptr, 4)?;
        Ok(0)
    }
    fn setsockopt_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let s = ctx.arg32(0)?;
        let _level = ctx.arg32(1)?;
        let _optname = ctx.arg32(2)?;
        let _optval = ctx.arg32(3)?;
        let _optlen = ctx.arg32(4)?;
        if let Some(e) = check(ctx, s)? {
            return fail(ctx, e);
        }
        Ok(0) // opções ignoradas (sem transporte real)
    }
    fn shutdown_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let s = ctx.arg32(0)?;
        let _how = ctx.arg32(1)?;
        if let Some(e) = check(ctx, s)? {
            return fail(ctx, e);
        }
        Ok(0)
    }
    fn ioctlsocket_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let s = ctx.arg32(0)?;
        let _cmd = ctx.arg32(1)?;
        let argp = ctx.arg32(2)?;
        if let Some(e) = check(ctx, s)? {
            return fail(ctx, e);
        }
        if argp != 0 {
            ctx.memory_write_u32(argp, 0)?; // FIONREAD=0 / FIONBIO arg
        }
        Ok(0)
    }
    fn closesocket_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let s = ctx.arg32(0)?;
        if !wsa_inited() {
            return fail(ctx, WSANOTINITIALISED);
        }
        if sock_ok(ctx, s) && ctx.close_handle(s) {
            Ok(0)
        } else {
            fail(ctx, WSANOTNITSOCK)
        }
    }
    fn recv_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let s = ctx.arg32(0)?;
        let _buf = ctx.arg32(1)?;
        let _len = ctx.arg32(2)?;
        let _flags = ctx.arg32(3)?;
        if let Some(e) = check(ctx, s)? {
            return fail(ctx, e);
        }
        Ok(0) // par "fechou graciosamente" (sem transporte real)
    }
    fn recvfrom_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let s = ctx.arg32(0)?;
        let _buf = ctx.arg32(1)?;
        let _len = ctx.arg32(2)?;
        let _flags = ctx.arg32(3)?;
        let from = ctx.arg32(4)?;
        let fromlen_ptr = ctx.arg32(5)?;
        if let Some(e) = check(ctx, s)? {
            return fail(ctx, e);
        }
        if from != 0 {
            write_sockaddr_in(ctx, from)?;
            if fromlen_ptr != 0 {
                ctx.memory_write_u32(fromlen_ptr, 16)?;
            }
        }
        Ok(0)
    }
    fn send_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let s = ctx.arg32(0)?;
        let _buf = ctx.arg32(1)?;
        let len = ctx.arg32(2)?;
        let _flags = ctx.arg32(3)?;
        if let Some(e) = check(ctx, s)? {
            return fail(ctx, e);
        }
        Ok(len) // finge que enviou tudo (o par é fake)
    }
    fn sendto_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let s = ctx.arg32(0)?;
        let _buf = ctx.arg32(1)?;
        let len = ctx.arg32(2)?;
        let _flags = ctx.arg32(3)?;
        let _to = ctx.arg32(4)?;
        let _tolen = ctx.arg32(5)?;
        if let Some(e) = check(ctx, s)? {
            return fail(ctx, e);
        }
        Ok(len)
    }
    fn select_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let _nfds = ctx.arg32(0)?;
        let readfds = ctx.arg32(1)?;
        let writefds = ctx.arg32(2)?;
        let exceptfds = ctx.arg32(3)?;
        let timeout = ctx.arg32(4)?;
        // Sem transporte real nada fica pronto: avança o relógio virtual
        // pelo timeout (capado em 5 s) e devolve 0 "timeout", zerando os
        // contadores dos fd_sets como o real faz nesse caminho.
        if timeout != 0 {
            let mut tv = [0u8; 8];
            if ctx.memory_read_buf(timeout, &mut tv).is_ok() {
                let sec = u32::from_le_bytes(tv[0..4].try_into().unwrap()) as u64;
                let usec = u32::from_le_bytes(tv[4..8].try_into().unwrap()) as u64;
                ctx.advance_clock((sec * 1_000_000 + usec).min(5_000_000));
            }
        }
        for set in [readfds, writefds, exceptfds] {
            if set != 0 {
                let _ = ctx.memory_write_u32(set, 0);
            }
        }
        Ok(0)
    }
    fn gethostname_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let name = ctx.arg32(0)?;
        let len = ctx.arg32(1)?;
        if name == 0 || len == 0 {
            return fail(ctx, WSAEFAULT);
        }
        let host = b"localhost";
        let n = (host.len() as u32).min(len - 1) as usize;
        ctx.memory_write_buf(name, &host[..n])?;
        ctx.memory_write_buf(name + n as u32, &[0])?;
        Ok(0)
    }
    fn gethostbyname_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let _name = ctx.arg32(0)?;
        // Sem DNS: NULL + WSAHOST_NOT_FOUND (decisão documentada).
        ctx.set_last_error(WSAHOST_NOT_FOUND);
        Ok(0)
    }
    fn inet_addr_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let cp = ctx.arg32(0)?;
        if cp == 0 {
            return Ok(0xFFFF_FFFF); // INADDR_NONE
        }
        let bytes = ctx.memory_read_cstr(cp, 64)?;
        let text = String::from_utf8_lossy(&bytes).trim().to_string();
        match text.parse::<std::net::Ipv4Addr>() {
            Ok(ip) => {
                let o = ip.octets();
                // s_addr em ordem de rede: o byte menos significativo
                // (em LE) é o primeiro octeto.
                Ok(o[0] as u32 | (o[1] as u32) << 8 | (o[2] as u32) << 16 | (o[3] as u32) << 24)
            }
            Err(_) => Ok(0xFFFF_FFFF), // INADDR_NONE
        }
    }
    fn inet_ntoa_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // struct in_addr passado por valor (4 bytes na pilha).
        let v = ctx.arg32(0)?;
        let o = v.to_le_bytes();
        let s = format!("{}.{}.{}.{}", o[0], o[1], o[2], o[3]);
        // O real devolve ponteiro para buffer estático interno; aqui cada
        // chamada aloca um bloco novo no heap do guest (nunca liberado —
        // vazamento pequeno e delimitado, como o buffer estático real
        // que a próxima chamada sobrescreveria).
        let addr = ctx.guest_alloc(s.len() as u32 + 1, 1);
        if addr != 0 {
            ctx.memory_write_buf(addr, s.as_bytes())?;
            ctx.memory_write_buf(addr + s.len() as u32, &[0])?;
        }
        Ok(addr)
    }
    fn htons_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let v = (ctx.arg32(0)? & 0xFFFF) as u16;
        Ok(v.swap_bytes() as u32)
    }
    fn htonl_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let v = ctx.arg32(0)?;
        Ok(v.swap_bytes())
    }
    fn get_last_error_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // Compartilha o storage do GetLastError do Machine (o Winsock
        // real tem storage próprio por thread — aproximação aceita).
        Ok(ctx.last_error())
    }
    fn set_last_error_fn(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let e = ctx.arg32(0)?;
        ctx.set_last_error(e);
        Ok(0)
    }
    fn zero_fn(_ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        Ok(0) // WSAIsBlocking(FALSE)/WSACancelBlockingCall(stub)
    }
    fn wsa_unhook_blocking_hook(
        _ctx: &mut dyn emu_api::hle::HleContext,
    ) -> emu_api::EmuResult<u32> {
        Ok(0) // FALSE: nenhum hook instalado para remover (stub)
    }
    fn wsa_fd_is_set(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let s = ctx.arg32(0)?;
        let set = ctx.arg32(1)?;
        if set == 0 {
            return Ok(0);
        }
        // fd_set { u32 fd_count; SOCKET fd_array[FD_SETSIZE(64)] }.
        let count = ctx.memory_read_u32(set)?.min(1024);
        for i in 0..count {
            let entry = match ctx.memory_read_u32(set + 4 + 4 * i) {
                Ok(v) => v,
                Err(_) => break,
            };
            if entry == s {
                return Ok(1);
            }
        }
        Ok(0)
    }
    fn f(name: &'static str, stack_args: u32, handler: emu_api::hle::HleHandler) -> HleFunction {
        HleFunction {
            dll: "wsock32.dll",
            name,
            convention: CallingConvention::Stdcall,
            stack_args,
            handler,
        }
    }
    HleModule {
        dll: "wsock32.dll",
        functions: vec![
            f("WSAStartup", 2, wsa_startup),
            f("WSACleanup", 0, wsa_cleanup),
            // ord#116 do Wine/MS == WSACleanup (ver doc do módulo).
            f("ord#116", 0, wsa_cleanup),
            f("socket", 3, socket_fn),
            f("ord#23", 3, socket_fn),
            f("bind", 3, bind_fn),
            f("ord#2", 3, bind_fn),
            f("listen", 2, listen_fn),
            f("ord#13", 2, listen_fn),
            f("connect", 3, connect_fn),
            f("ord#4", 3, connect_fn),
            f("accept", 3, accept_fn),
            f("ord#1", 3, accept_fn),
            f("getpeername", 3, getpeername_fn),
            f("ord#5", 3, getpeername_fn),
            f("getsockname", 3, getsockname_fn),
            f("ord#6", 3, getsockname_fn),
            f("getsockopt", 5, getsockopt_fn),
            f("ord#7", 5, getsockopt_fn),
            f("setsockopt", 5, setsockopt_fn),
            f("ord#21", 5, setsockopt_fn),
            f("shutdown", 2, shutdown_fn),
            f("ord#22", 2, shutdown_fn),
            f("ioctlsocket", 3, ioctlsocket_fn),
            f("ord#12", 3, ioctlsocket_fn),
            f("closesocket", 1, closesocket_fn),
            f("ord#3", 1, closesocket_fn),
            f("recv", 4, recv_fn),
            f("ord#16", 4, recv_fn),
            f("recvfrom", 6, recvfrom_fn),
            f("ord#17", 6, recvfrom_fn),
            f("send", 4, send_fn),
            f("ord#19", 4, send_fn),
            f("sendto", 6, sendto_fn),
            f("ord#20", 6, sendto_fn),
            f("select", 5, select_fn),
            f("ord#18", 5, select_fn),
            f("gethostname", 2, gethostname_fn),
            f("ord#57", 2, gethostname_fn),
            f("gethostbyname", 1, gethostbyname_fn),
            f("ord#52", 1, gethostbyname_fn),
            f("inet_addr", 1, inet_addr_fn),
            f("ord#10", 1, inet_addr_fn),
            f("inet_ntoa", 1, inet_ntoa_fn),
            f("ord#11", 1, inet_ntoa_fn),
            f("htons", 1, htons_fn),
            f("ord#9", 1, htons_fn),
            f("htonl", 1, htonl_fn),
            f("ord#8", 1, htonl_fn),
            f("ntohs", 1, htons_fn),
            f("ord#15", 1, htons_fn),
            f("ntohl", 1, htonl_fn),
            f("ord#14", 1, htonl_fn),
            f("WSAGetLastError", 0, get_last_error_fn),
            f("ord#111", 0, get_last_error_fn),
            f("WSASetLastError", 1, set_last_error_fn),
            f("ord#112", 1, set_last_error_fn),
            f("WSAIsBlocking", 0, zero_fn),
            f("ord#114", 0, zero_fn),
            f("WSACancelBlockingCall", 0, zero_fn),
            f("ord#113", 0, zero_fn),
            f("WSAUnhookBlockingHook", 0, wsa_unhook_blocking_hook),
            f("ord#110", 0, wsa_unhook_blocking_hook),
            f("__WSAFDIsSet", 2, wsa_fd_is_set),
            f("ord#151", 2, wsa_fd_is_set),
        ],
    }
}

/// Módulo HLE núcleo de `oleaut32.dll` (BSTR/VARIANT/SafeArray).
///
/// O MSVBVM60.DLL (runtime VB6 do Antz) importa 69 funções daqui, mas o
/// runtime VB6 em si NÃO é implementado (decisão em docs/progress.md:
/// "do not implement ThunRTMain") — este módulo é o núcleo reutilizável
/// de automação: strings BSTR, VARIANT de 16 bytes e SAFEARRAY, sobre o
/// heap do guest (`guest_alloc`/`guest_free`, como o `CoTaskMemAlloc`
/// do ole32).
///
/// Layouts (Win32, 32 bits):
/// - BSTR: `u32 byte_len` imediatamente antes dos dados UTF-16 + NUL.
/// - VARIANT: vt u16@0, reservados@2..8, payload u64@8 (BSTR* em @8).
/// - SAFEARRAY: cDims u16@0, fFeatures u16@2, cbElements u32@4,
///   cLocks u32@8, pvData*@12, bounds {cElements u32, lLbound i32}@16.
pub fn oleaut32_module() -> emu_api::hle::HleModule {
    use emu_api::hle::{CallingConvention, HleFunction, HleModule};
    const E_INVALIDARG: u32 = 0x8007_0057;
    const E_OUTOFMEMORY: u32 = 0x8007_000E;
    const E_POINTER: u32 = 0x8000_4003;

    fn rd_u16(ctx: &mut dyn emu_api::hle::HleContext, addr: u32) -> emu_api::EmuResult<u16> {
        let mut b = [0u8; 2];
        ctx.memory_read_buf(addr, &mut b)?;
        Ok(u16::from_le_bytes(b))
    }
    fn rd_u32(ctx: &mut dyn emu_api::hle::HleContext, addr: u32) -> emu_api::EmuResult<u32> {
        ctx.memory_read_u32(addr)
    }
    fn wr_u16(ctx: &mut dyn emu_api::hle::HleContext, addr: u32, v: u16) -> emu_api::EmuResult<()> {
        ctx.memory_write_buf(addr, &v.to_le_bytes())
    }
    // ---- BSTR ----
    fn alloc_bstr(ctx: &mut dyn emu_api::hle::HleContext, units: &[u16]) -> u32 {
        let byte_len = (units.len() * 2) as u32;
        let base = ctx.guest_alloc(4 + byte_len + 2, 4);
        if base == 0 {
            return 0;
        }
        let mut data = Vec::with_capacity(units.len() * 2 + 2);
        for u in units {
            data.extend_from_slice(&u.to_le_bytes());
        }
        data.extend_from_slice(&0u16.to_le_bytes());
        let _ = ctx.memory_write_u32(base, byte_len);
        let _ = ctx.memory_write_buf(base + 4, &data);
        base + 4
    }
    fn bstr_byte_len(ctx: &mut dyn emu_api::hle::HleContext, bstr: u32) -> u32 {
        if bstr == 0 {
            return 0;
        }
        rd_u32(ctx, bstr - 4).unwrap_or(0)
    }
    fn free_bstr(ctx: &mut dyn emu_api::hle::HleContext, bstr: u32) {
        if bstr != 0 {
            ctx.guest_free(bstr - 4);
        }
    }
    fn read_bstr_units(ctx: &mut dyn emu_api::hle::HleContext, bstr: u32) -> Vec<u16> {
        let blen = bstr_byte_len(ctx, bstr);
        let mut buf = vec![0u8; blen as usize];
        if blen > 0 && ctx.memory_read_buf(bstr, &mut buf).is_err() {
            return Vec::new();
        }
        buf.chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect()
    }
    fn sys_alloc_string(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let psz = ctx.arg32(0)?;
        if psz == 0 {
            return Ok(0); // SysAllocString(NULL) == NULL (MSDN)
        }
        let units = ctx.memory_read_wide(psz, 0x1_0000)?;
        Ok(alloc_bstr(ctx, &units))
    }
    fn sys_free_string(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let bstr = ctx.arg32(0)?;
        free_bstr(ctx, bstr);
        Ok(0)
    }
    fn sys_string_len(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let bstr = ctx.arg32(0)?;
        Ok(bstr_byte_len(ctx, bstr) / 2)
    }
    fn sys_string_byte_len(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let bstr = ctx.arg32(0)?;
        Ok(bstr_byte_len(ctx, bstr))
    }
    fn sys_alloc_string_len(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let psz = ctx.arg32(0)?;
        let len = ctx.arg32(1)? as usize;
        let mut units = vec![0u16; len];
        if psz != 0 && len > 0 {
            let mut buf = vec![0u8; len * 2];
            ctx.memory_read_buf(psz, &mut buf)?;
            for (i, c) in buf.chunks_exact(2).enumerate() {
                units[i] = u16::from_le_bytes([c[0], c[1]]);
            }
        }
        Ok(alloc_bstr(ctx, &units))
    }
    fn sys_alloc_string_byte_len(
        ctx: &mut dyn emu_api::hle::HleContext,
    ) -> emu_api::EmuResult<u32> {
        let psz = ctx.arg32(0)?;
        let byte_len = ctx.arg32(1)? as usize;
        let nbytes = byte_len & !1; // unidades UTF-16 inteiras
        let mut units = vec![0u16; nbytes / 2];
        if psz != 0 && nbytes > 0 {
            let mut buf = vec![0u8; nbytes];
            ctx.memory_read_buf(psz, &mut buf)?;
            for (i, c) in buf.chunks_exact(2).enumerate() {
                units[i] = u16::from_le_bytes([c[0], c[1]]);
            }
        }
        Ok(alloc_bstr(ctx, &units))
    }
    fn sys_realloc_string(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let pbstr = ctx.arg32(0)?;
        let psz = ctx.arg32(1)?;
        if pbstr == 0 {
            return Ok(E_POINTER);
        }
        let old = rd_u32(ctx, pbstr)?;
        let newb = if psz == 0 {
            0 // SysReAllocString(&b, NULL): libera e zera *b
        } else {
            let units = ctx.memory_read_wide(psz, 0x1_0000)?;
            let v = alloc_bstr(ctx, &units);
            if v == 0 {
                return Ok(E_OUTOFMEMORY); // mantém o antigo intacto
            }
            v
        };
        free_bstr(ctx, old);
        ctx.memory_write_u32(pbstr, newb)?;
        Ok(0) // S_OK
    }
    fn sys_realloc_string_len(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // SysReAllocStringLen(&bstr, psz, len): como o SysReAllocString,
        // mas copia só `len` unidades de psz.
        let pbstr = ctx.arg32(0)?;
        let psz = ctx.arg32(1)?;
        let len = ctx.arg32(2)? as usize;
        if pbstr == 0 {
            return Ok(E_POINTER);
        }
        let old = rd_u32(ctx, pbstr)?;
        let newb = if psz == 0 {
            alloc_bstr(ctx, &vec![0u16; len])
        } else {
            let mut buf = vec![0u8; len * 2];
            if len > 0 {
                ctx.memory_read_buf(psz, &mut buf)?;
            }
            let units: Vec<u16> = buf
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            alloc_bstr(ctx, &units)
        };
        if newb == 0 {
            return Ok(E_OUTOFMEMORY);
        }
        free_bstr(ctx, old);
        ctx.memory_write_u32(pbstr, newb)?;
        Ok(0) // S_OK
    }
    fn variant_change_type(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        variant_change_type_at(ctx, 3)
    }
    fn variant_change_type_ex(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // VariantChangeTypeEx(pvargDest, pvarSrc, lcid, wFlags, vt):
        // o vt é o 5º arg (o lcid é ignorado — sem locales no emulador).
        variant_change_type_at(ctx, 4)
    }
    fn variant_change_type_at(
        ctx: &mut dyn emu_api::hle::HleContext,
        vt_arg: u32,
    ) -> emu_api::EmuResult<u32> {
        // VariantChangeType(pvargDest, pvarSrc, wFlags, vt):
        // conversão mínima VT_I2/I4/R4/R8/BOOL<->, ->BSTR e BSTR->numérica.
        let dest = ctx.arg32(0)?;
        let src = ctx.arg32(1)?;
        let vt = ctx.arg32(vt_arg)?;
        if dest == 0 || src == 0 {
            return Ok(E_POINTER);
        }
        let src_vt = rd_u16(ctx, src)?;
        let val = rd_u32(ctx, src + 8)?;
        let val_hi = rd_u32(ctx, src + 12)?;
        let as_f64 = |vt: u16, lo: u32, hi: u32| -> f64 {
            match vt {
                2 => (lo as i16) as f64,
                3 => (lo as i32) as f64,
                4 => f32::from_bits(lo) as f64,
                5 => f64::from_bits(((hi as u64) << 32) | lo as u64),
                11 => {
                    if lo != 0 {
                        1.0
                    } else {
                        0.0
                    }
                }
                _ => 0.0,
            }
        };
        // Zera o destino (liberando BSTR antigo, como o VariantClear).
        let _ = variant_clear_at(ctx, dest);
        ctx.memory_write_u32(dest, vt)?;
        match (src_vt, vt & 0xFF) {
            (_, 8) => {
                // -> BSTR
                let text = if src_vt == 8 {
                    let units = read_bstr_units(ctx, val);
                    String::from_utf16_lossy(&units)
                } else if src_vt == 5 || src_vt == 4 {
                    format!("{}", as_f64(src_vt, val, val_hi))
                } else {
                    format!("{}", as_f64(src_vt, val, val_hi) as i64)
                };
                let units: Vec<u16> = text.encode_utf16().collect();
                let b = alloc_bstr(ctx, &units);
                ctx.memory_write_u32(dest + 8, b)?;
            }
            (8, dst_vt) => {
                let units = read_bstr_units(ctx, val);
                let text = String::from_utf16_lossy(&units);
                let n: f64 = text.trim().parse().unwrap_or(0.0);
                write_variant_number(ctx, dest, dst_vt, n)?;
            }
            (_, dst_vt) => {
                let n = as_f64(src_vt, val, val_hi);
                write_variant_number(ctx, dest, dst_vt, n)?;
            }
        }
        Ok(0) // S_OK
    }
    fn write_variant_number(
        ctx: &mut dyn emu_api::hle::HleContext,
        dest: u32,
        vt: u32,
        n: f64,
    ) -> emu_api::EmuResult<()> {
        match vt {
            2 => ctx.memory_write_u32(dest + 8, (n as i16) as u32),
            3 => ctx.memory_write_u32(dest + 8, (n as i32) as u32),
            4 => ctx.memory_write_u32(dest + 8, (n as f32).to_bits()),
            5 => {
                let bits = n.to_bits();
                ctx.memory_write_u32(dest + 8, bits as u32)?;
                ctx.memory_write_u32(dest + 12, (bits >> 32) as u32)
            }
            11 => ctx.memory_write_u32(dest + 8, if n != 0.0 { 0xFFFF } else { 0 }),
            _ => ctx.memory_write_u32(dest + 8, n as u32),
        }
    }
    // ---- VARIANT ----
    fn variant_clear_at(ctx: &mut dyn emu_api::hle::HleContext, pv: u32) -> emu_api::EmuResult<()> {
        let vt = rd_u16(ctx, pv)?;
        if vt == 8 {
            // VT_BSTR simples: libera a string (VT_BSTR|VT_BYREF e outros
            // tipos com posse indireta NÃO são liberados — fora do núcleo).
            let p = rd_u32(ctx, pv + 8)?;
            free_bstr(ctx, p);
        }
        ctx.memory_write_buf(pv, &[0u8; 16])
    }
    fn variant_init(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let pv = ctx.arg32(0)?;
        if pv == 0 {
            return Ok(E_POINTER);
        }
        ctx.memory_write_buf(pv, &[0u8; 16])?; // vt = VT_EMPTY(0)
        Ok(0)
    }
    fn variant_clear(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let pv = ctx.arg32(0)?;
        if pv == 0 {
            return Ok(E_POINTER);
        }
        variant_clear_at(ctx, pv)?;
        Ok(0) // S_OK
    }
    fn variant_copy(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let dest = ctx.arg32(0)?;
        let src = ctx.arg32(1)?;
        if dest == 0 || src == 0 {
            return Ok(E_POINTER);
        }
        let vt = rd_u16(ctx, src)?;
        let mut raw = [0u8; 16];
        ctx.memory_read_buf(src, &mut raw)?;
        variant_clear_at(ctx, dest)?; // libera o destino antigo, como o real
        ctx.memory_write_buf(dest, &raw)?;
        if vt == 8 {
            let p = rd_u32(ctx, src + 8)?;
            if p != 0 {
                let units = read_bstr_units(ctx, p);
                let np = alloc_bstr(ctx, &units);
                if np == 0 {
                    return Ok(E_OUTOFMEMORY);
                }
                ctx.memory_write_u32(dest + 8, np)?;
            }
        }
        Ok(0) // S_OK
    }
    // ---- SAFEARRAY ----
    fn elem_size(vt: u32) -> u32 {
        // vt sem os bits VT_ARRAY/VT_BYREF/VT_VECTOR.
        match vt & 0x0FFF {
            16 | 17 => 1,             // VT_I1/VT_UI1
            2 | 11 | 18 => 2,         // VT_I2/VT_BOOL/VT_UI2
            5 | 6 | 7 | 20 | 21 => 8, // VT_R8/VT_CY/VT_DATE/VT_I8/VT_UI8
            12 | 14 => 16,            // VT_VARIANT/VT_DECIMAL
            _ => 4, // I4/R4/BSTR/DISPATCH/ERROR/UNKNOWN/UI4/INT/UINT/HRESULT/PTR...
        }
    }
    fn bound_at(
        ctx: &mut dyn emu_api::hle::HleContext,
        psa: u32,
        dim1: u32,
    ) -> emu_api::EmuResult<Option<(u32, i32)>> {
        let cdims = rd_u16(ctx, psa)? as u32;
        if dim1 == 0 || dim1 > cdims {
            return Ok(None);
        }
        let at = psa + 16 + (dim1 - 1) * 8;
        let elems = rd_u32(ctx, at)?;
        let lbound = rd_u32(ctx, at + 4)? as i32;
        Ok(Some((elems, lbound)))
    }
    fn sa_create(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let vt = ctx.arg32(0)?;
        let cdims = ctx.arg32(1)?;
        let bounds_ptr = ctx.arg32(2)?;
        if cdims == 0 || cdims > 32 || bounds_ptr == 0 {
            return Ok(0); // NULL (sem erro para reportar: retorno é o ponteiro)
        }
        let cb = elem_size(vt);
        let mut bounds = Vec::new();
        let mut total: u64 = 1;
        for i in 0..cdims {
            let at = bounds_ptr + i * 8;
            let elems = rd_u32(ctx, at)?;
            let lbound = rd_u32(ctx, at + 4)?;
            bounds.push((elems, lbound));
            total = total.saturating_mul(elems as u64);
            if total > 1 << 24 {
                return Ok(0); // guarda contra alocação gigante/absurda
            }
        }
        let data_size = ((total * cb as u64) as u32).max(1);
        let data = ctx.guest_alloc(data_size, 8);
        if data == 0 {
            return Ok(0);
        }
        let _ = ctx.memory_write_buf(data, &vec![0u8; data_size as usize]);
        let desc_size = 16 + 8 * cdims;
        let desc = ctx.guest_alloc(desc_size, 8);
        if desc == 0 {
            ctx.guest_free(data);
            return Ok(0);
        }
        let _ = ctx.memory_write_buf(desc, &vec![0u8; desc_size as usize]);
        wr_u16(ctx, desc, cdims as u16)?;
        wr_u16(ctx, desc + 2, 0)?; // fFeatures
        ctx.memory_write_u32(desc + 4, cb)?;
        ctx.memory_write_u32(desc + 8, 0)?; // cLocks
        ctx.memory_write_u32(desc + 12, data)?;
        for (i, (elems, lbound)) in bounds.iter().enumerate() {
            ctx.memory_write_u32(desc + 16 + (i as u32) * 8, *elems)?;
            ctx.memory_write_u32(desc + 16 + (i as u32) * 8 + 4, *lbound)?;
        }
        Ok(desc)
    }
    fn sa_destroy(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let psa = ctx.arg32(0)?;
        if psa == 0 {
            return Ok(E_INVALIDARG);
        }
        let data = rd_u32(ctx, psa + 12).unwrap_or(0);
        if data != 0 {
            ctx.guest_free(data);
        }
        ctx.guest_free(psa);
        Ok(0) // S_OK
    }
    fn sa_get_dim(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let psa = ctx.arg32(0)?;
        if psa == 0 {
            return Ok(0);
        }
        Ok(rd_u16(ctx, psa)? as u32)
    }
    fn sa_bound(ctx: &mut dyn emu_api::hle::HleContext, upper: bool) -> emu_api::EmuResult<u32> {
        let psa = ctx.arg32(0)?;
        let dim = ctx.arg32(1)?;
        let out = ctx.arg32(2)?;
        if psa == 0 || out == 0 {
            return Ok(E_INVALIDARG);
        }
        match bound_at(ctx, psa, dim)? {
            Some((elems, lbound)) => {
                let v = if upper {
                    lbound + elems as i32 - 1
                } else {
                    lbound
                };
                ctx.memory_write_u32(out, v as u32)?;
                Ok(0) // S_OK
            }
            None => Ok(E_INVALIDARG),
        }
    }
    fn sa_access_data(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let psa = ctx.arg32(0)?;
        let out = ctx.arg32(1)?;
        if psa == 0 {
            return Ok(E_INVALIDARG);
        }
        if out == 0 {
            return Ok(E_POINTER);
        }
        let data = rd_u32(ctx, psa + 12)?;
        ctx.memory_write_u32(out, data)?;
        let locks = rd_u32(ctx, psa + 8)?;
        ctx.memory_write_u32(psa + 8, locks + 1)?;
        Ok(0)
    }
    fn sa_unaccess_data(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let psa = ctx.arg32(0)?;
        if psa == 0 {
            return Ok(E_INVALIDARG);
        }
        let locks = rd_u32(ctx, psa + 8)?;
        ctx.memory_write_u32(psa + 8, locks.saturating_sub(1))?;
        Ok(0)
    }
    fn sa_ptr_of_index(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        let psa = ctx.arg32(0)?;
        let indices_ptr = ctx.arg32(1)?;
        let out = ctx.arg32(2)?;
        if psa == 0 || indices_ptr == 0 || out == 0 {
            return Ok(E_INVALIDARG);
        }
        let cdims = rd_u16(ctx, psa)? as u32;
        let cb = rd_u32(ctx, psa + 4)?;
        let data = rd_u32(ctx, psa + 12)?;
        let mut linear: u64 = 0;
        for d in 0..cdims {
            let (elems, lbound) = match bound_at(ctx, psa, d + 1)? {
                Some(v) => v,
                None => return Ok(E_INVALIDARG),
            };
            let idx = rd_u32(ctx, indices_ptr + d * 4)? as i32;
            let rel = idx.wrapping_sub(lbound);
            if rel < 0 || rel as u32 >= elems {
                ctx.memory_write_u32(out, 0)?;
                return Ok(E_INVALIDARG); // fora dos limites
            }
            linear = linear * elems as u64 + rel as u64;
        }
        ctx.memory_write_u32(out, data + (linear * cb as u64) as u32)?;
        Ok(0) // S_OK
    }
    fn f(name: &'static str, stack_args: u32, handler: emu_api::hle::HleHandler) -> HleFunction {
        HleFunction {
            dll: "oleaut32.dll",
            name,
            convention: CallingConvention::Stdcall,
            stack_args,
            handler,
        }
    }
    HleModule {
        dll: "oleaut32.dll",
        functions: vec![
            f("SysAllocString", 1, sys_alloc_string),
            f("SysFreeString", 1, sys_free_string),
            f("SysStringLen", 1, sys_string_len),
            f("SysStringByteLen", 1, sys_string_byte_len),
            f("SysReAllocString", 2, sys_realloc_string),
            f("SysAllocStringLen", 2, sys_alloc_string_len),
            f("SysAllocStringByteLen", 2, sys_alloc_string_byte_len),
            f("SysReAllocStringLen", 3, sys_realloc_string_len),
            f("VariantChangeType", 4, variant_change_type),
            f("VariantChangeTypeEx", 5, variant_change_type_ex),
            // Ordinais clássicos do OLEAUT32 (BSTR): o setup do Shrek 2
            // importa-os por ordinal (ord#4 = SysAllocStringLen).
            f("ord#2", 1, sys_alloc_string),
            f("ord#3", 2, sys_realloc_string),
            f("ord#4", 2, sys_alloc_string_len),
            f("ord#5", 1, sys_free_string),
            f("ord#6", 1, sys_string_len),
            f("ord#7", 1, sys_string_byte_len),
            f("ord#8", 2, sys_alloc_string_byte_len),
            f("VariantInit", 1, variant_init),
            f("VariantClear", 1, variant_clear),
            f("VariantCopy", 2, variant_copy),
            f("SafeArrayCreate", 3, sa_create),
            f("SafeArrayDestroy", 1, sa_destroy),
            f("SafeArrayGetDim", 1, sa_get_dim),
            f("SafeArrayGetLBound", 3, |ctx| sa_bound(ctx, false)),
            f("SafeArrayGetUBound", 3, |ctx| sa_bound(ctx, true)),
            f("SafeArrayAccessData", 2, sa_access_data),
            f("SafeArrayUnaccessData", 1, sa_unaccess_data),
            f("SafeArrayPtrOfIndex", 3, sa_ptr_of_index),
        ],
    }
}

/// Módulo HLE mínimo de `msi.dll` (Windows Installer): NÃO há engine
/// MSI neste emulador — só respostas de erro plausíveis para o
/// instalador falhar de forma limpa e diagnosticável, em vez de
/// abortar no primeiro import. O setup do Shrek 2 (InstallShield 9)
/// é um wrapper fino: extrai para %TEMP%\_MSI*.\_IS, lê o Setup.ini e
/// chama MsiOpenDatabaseA/MsiInstallProductA no .msi do jogo — sem
/// um motor MSI (extrair o .msi/OLE+CAB e aplicar as tabelas), a
/// instalação via setup.exe não completa. (O app Android já tem um
/// extrator nativo de MSI/CAB para este caso.)
pub fn msi_module() -> emu_api::hle::HleModule {
    use emu_api::hle::{CallingConvention, HleContext, HleFunction, HleModule};
    // ERROR_INSTALL_FAILURE = 1603; ERROR_UNKNOWN_PRODUCT = 1605;
    // ERROR_INVALID_HANDLE = 1608.
    fn msi_get_product_info(_ctx: &mut dyn HleContext) -> emu_api::EmuResult<u32> {
        Ok(1605) // produto não instalado (nenhum produto jamais está)
    }
    fn msi_open_database(_ctx: &mut dyn HleContext) -> emu_api::EmuResult<u32> {
        if std::env::var("EMU_TRACE").is_ok() {
            eprintln!("[MsiOpenDatabaseA] sem engine MSI — ERROR_INSTALL_FAILURE");
        }
        Ok(1603)
    }
    fn msi_install_product(_ctx: &mut dyn HleContext) -> emu_api::EmuResult<u32> {
        if std::env::var("EMU_TRACE").is_ok() {
            eprintln!("[MsiInstallProductA] sem engine MSI — ERROR_INSTALL_FAILURE");
        }
        Ok(1603)
    }
    fn msi_set_internal_ui(_ctx: &mut dyn HleContext) -> emu_api::EmuResult<u32> {
        Ok(0)
    }
    fn msi_close_handle(_ctx: &mut dyn HleContext) -> emu_api::EmuResult<u32> {
        Ok(0)
    }
    fn msi_get_summary_info(_ctx: &mut dyn HleContext) -> emu_api::EmuResult<u32> {
        Ok(1603)
    }
    fn msi_summary_get_property(_ctx: &mut dyn HleContext) -> emu_api::EmuResult<u32> {
        Ok(1603)
    }
    fn msi_get_product_info_w(_ctx: &mut dyn HleContext) -> emu_api::EmuResult<u32> {
        Ok(1605)
    }
    fn f(name: &'static str, stack_args: u32, handler: emu_api::hle::HleHandler) -> HleFunction {
        HleFunction {
            dll: "msi.dll",
            name,
            convention: CallingConvention::Stdcall,
            stack_args,
            handler,
        }
    }
    HleModule {
        dll: "msi.dll",
        functions: vec![
            f("MsiGetProductInfoA", 4, msi_get_product_info),
            f("MsiGetProductInfoW", 4, msi_get_product_info_w),
            f("MsiOpenDatabaseA", 3, msi_open_database),
            f("MsiOpenDatabaseW", 3, msi_open_database),
            f("MsiInstallProductA", 2, msi_install_product),
            f("MsiInstallProductW", 2, msi_install_product),
            f("MsiSetInternalUI", 2, msi_set_internal_ui),
            f("MsiCloseHandle", 1, msi_close_handle),
            f("MsiGetSummaryInformationA", 4, msi_get_summary_info),
            f("MsiSummaryInfoGetPropertyA", 5, msi_summary_get_property),
        ],
    }
}

/// Módulo HLE de `opengl32.dll` (mínimo, só o `wgl*`).
///
/// O Batman (osr_opengl_vf.dll) resolve as funções `wgl*` por
/// `GetProcAddress` e as chama na inicialização do renderer OpenGL. O
/// emulador não tem backend OpenGL (só D3D8→Vulkan), então estas são
/// stubs que devolvem valores plausíveis para o jogo prosseguir (e, se
/// ele insistir no caminho OpenGL, falhar de forma visível mais tarde
/// em vez de abortar no primeiro import). `wglGetProcAddress` devolve
/// NULL — não há funções `gl*` reais para servir.
pub fn opengl32_module() -> emu_api::hle::HleModule {
    use emu_api::hle::{CallingConvention, HleFunction, HleModule};
    // Formato de pixel por DC: global do crate
    // (`WGL_PIXEL_FORMATS`, entra no savestate). Mapa próprio (o da
    // gdi32 vive no `emu-win32-ui`); um DC só passa por um dos dois.
    fn wgl_choose_pixel_format(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // Há um só formato virtual (índice 1); qualquer PFD válido casa
        // com ele. 0 com hdc/ppfd NULL.
        let hdc = ctx.arg32(0)?;
        let ppfd = ctx.arg32(1)?;
        Ok(if hdc != 0 && ppfd != 0 { 1 } else { 0 })
    }
    fn wgl_describe_pixel_format(
        ctx: &mut dyn emu_api::hle::HleContext,
    ) -> emu_api::EmuResult<u32> {
        // (hdc, ipfd, nbytes, ppfd): preenche um PIXELFORMATDESCRIPTOR
        // mínimo (32bpp, double-buffer, OpenGL) se houver buffer.
        let nbytes = ctx.arg32(2)?;
        let ppfd = ctx.arg32(3)?;
        if ppfd != 0 && nbytes >= 40 {
            // PFD: nSize=40, nVersion=1, dwFlags=0x25 (DRAW_TO_WINDOW |
            // SUPPORT_OPENGL | DOUBLEBUFFER), iPixelType=0 (RGBA),
            // cColorBits=32, cDepthBits=24.
            let mut pfd = [0u8; 40];
            pfd[0] = 40;
            pfd[1] = 1;
            pfd[4] = 0x25;
            pfd[9] = 32;
            pfd[24] = 24;
            ctx.memory_write_buf(ppfd, &pfd)?;
        }
        Ok(1)
    }
    fn wgl_create_context(_ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // Sem backend OpenGL no emulador: a criação do contexto FALHA
        // (NULL) para o engine cair para o renderer D3D8 (osr_dx8_vf.dll),
        // que é o único que o emulador implementa (D3D8→Vulkan).
        Ok(0)
    }
    fn wgl_make_current(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // MSDN: `hglrc == NULL` desliga o contexto corrente da thread
        // (detach — `hdc` é ignorado) e o retorno é TRUE. Qualquer
        // `hglrc != 0` é um handle inválido por construção (o
        // `wglCreateContext` acima nunca cria um) — o Wine devolve FALSE
        // para handle inválido (`get_handle_ptr(hglrc)` NULL). O código
        // antigo estava invertido (0 para NULL, 1 caso contrário).
        let hglrc = ctx.arg32(1)?;
        Ok(if hglrc == 0 { 1 } else { 0 })
    }
    fn wgl_delete_context(_ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // Nenhum handle pode ser válido (nenhum contexto é criado), e o
        // Wine devolve FALSE para handle inválido, incluindo NULL
        // (`get_handle_ptr(hglrc)` NULL → FALSE). O `1` incondicional
        // antigo mentia: no Windows real apagar `NULL` falha.
        Ok(0)
    }
    fn wgl_get_proc_address(_ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        Ok(0) // nenhuma função gl* real
    }
    fn wgl_swap_buffers(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // Sem contexto GL para trocar (o Present do D3D8 faz a
        // apresentação real); 0 com hdc NULL.
        let hdc = ctx.arg32(0)?;
        Ok(if hdc != 0 { 1 } else { 0 })
    }
    fn wgl_get_current_context(_ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        Ok(0)
    }
    fn wgl_get_current_dc(_ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        Ok(0)
    }
    fn wgl_set_pixel_format(ctx: &mut dyn emu_api::hle::HleContext) -> emu_api::EmuResult<u32> {
        // Como o `SetPixelFormat` da gdi32: só o índice 1 existe; trocar
        // o formato de um DC que já tem um é FALSE (redefinir o mesmo
        // formato é idempotente).
        let hdc = ctx.arg32(0)?;
        let fmt = ctx.arg32(1)?;
        if hdc == 0 || fmt != 1 {
            return Ok(0);
        }
        let mut map = WGL_PIXEL_FORMATS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&old) = map.get(&hdc) {
            return Ok(if old == fmt { 1 } else { 0 });
        }
        map.insert(hdc, fmt);
        Ok(1)
    }
    fn f(name: &'static str, stack_args: u32, handler: emu_api::hle::HleHandler) -> HleFunction {
        HleFunction {
            dll: "opengl32.dll",
            name,
            convention: CallingConvention::Stdcall,
            stack_args,
            handler,
        }
    }
    HleModule {
        dll: "opengl32.dll",
        functions: vec![
            f("wglChoosePixelFormat", 2, wgl_choose_pixel_format),
            f("wglDescribePixelFormat", 4, wgl_describe_pixel_format),
            f("wglSetPixelFormat", 3, wgl_set_pixel_format),
            f("wglCreateContext", 1, wgl_create_context),
            f("wglMakeCurrent", 2, wgl_make_current),
            f("wglDeleteContext", 1, wgl_delete_context),
            f("wglGetProcAddress", 1, wgl_get_proc_address),
            f("wglSwapBuffers", 1, wgl_swap_buffers),
            f("wglGetCurrentContext", 0, wgl_get_current_context),
            f("wglGetCurrentDC", 0, wgl_get_current_dc),
        ],
    }
}

/// Valores padrão do registro virtual, como uma instalação real teria.
///
/// O jogo lê `HKCU\Software\Activision\Madagascar\Settings\...` no boot; se as
/// chaves não existirem, ele pode desistir. Semeamos os padrões usuais.
///
/// O Antz lê `HKLM\SOFTWARE\Empire Interactive\antz extreme racing\CDroot`
/// (REG_SZ) no boot com `-C2`: o valor é a base do path do áudio de CD — o
/// jogo concatena essa base (sem separador) com a entrada da tabela
/// (`CDAUDIO\CHASE4.WAV`). Sem o seed, o helper do jogo devolve o default
/// hardcoded `c:\antz` (sem `\` final), o path sai `c:\antzCDAUDIO\...`,
/// o buffer de CD nunca é criado e o jogo dá fault em ~3B quando a faixa 4
/// começa. O valor semeado é a raiz do jogo como o guest a vê, terminada em
/// `\` — como o instalador escreve no hardware real.
pub fn seed_registry() -> std::collections::HashMap<String, (u32, Vec<u8>)> {
    use std::collections::HashMap;
    let mut r: HashMap<String, (u32, Vec<u8>)> = HashMap::new();
    let base = "software\\activision\\madagascar\\settings";
    let set = |r: &mut HashMap<String, (u32, Vec<u8>)>, path: String, v: u32| {
        r.insert(path.to_ascii_lowercase(), (4u32, v.to_le_bytes().to_vec()));
    };
    set(&mut r, format!("{base}\\options\\unlocklevels"), 0);
    set(&mut r, format!("{base}\\options\\rumbleoff"), 0);
    set(&mut r, format!("{base}\\options\\music"), 8);
    set(&mut r, format!("{base}\\options\\effect"), 8);
    set(&mut r, format!("{base}\\display\\resolution"), 3);
    set(&mut r, format!("{base}\\display\\distanceclipping"), 1);
    set(&mut r, format!("{base}\\display\\distance"), 100);
    set(&mut r, format!("{base}\\display\\detailedshadows"), 1);
    // Antz Extreme Racing: CDroot (REG_SZ = tipo 1, com NUL final).
    // Qualquer valor sem `\` final reproduz o bug da concatenação cega.
    let set_sz = |r: &mut HashMap<String, (u32, Vec<u8>)>, path: &str, v: &str| {
        let mut bytes = v.as_bytes().to_vec();
        bytes.push(0);
        r.insert(path.to_ascii_lowercase(), (1u32, bytes));
    };
    set_sz(
        &mut r,
        "software\\empire interactive\\antz extreme racing\\cdroot",
        "C:\\",
    );
    // (Fase 2/ACHADO-037: opens aninhados agora concatenam o pai,
    // então a seed duplicada `antz extreme racing\cdroot` saiu.)
    r
}

/// Import de **dados** de uma DLL do sistema: devolve o valor inicial da
/// variável (a IAT apontará para uma célula no guest com esse valor).
///
/// A maioria dos imports são funções; estes são globais da CRT/kernel.
pub fn data_import(dll: &str, func: &str) -> Option<u32> {
    let d = dll.trim_end_matches(".dll").to_ascii_lowercase();
    if d == "msvcrt" {
        match func {
            // `_adjust_fdiv` é uma VARIÁVEL da CRT (uint), não função.
            "_adjust_fdiv" => return Some(0),
            // `_acmdln` é um `char*` global (preenchido em `start`).
            "_acmdln" => return Some(0),
            _ => {}
        }
    }
    if d == "kernel32" {
        return None;
    }
    None
}

pub use thunks::{ThunkTable, THUNK_BASE};

/// Matriz identidade 4×4 row-major (estado inicial das matrizes de
/// transformação do D3D8 — `Machine::transform_*`).
pub const MAT4_IDENTITY: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
];

/// Estado completo do emulador para uma execução.
/// Tipo de callback de um timer multimídia (`timeSetEvent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimerKind {
    /// `TIME_CALLBACK_FUNCTION`: chama `lpTimeProc` (função do guest).
    Function,
    /// `TIME_CALLBACK_EVENT_SET`: sinaliza o evento `lpTimeProc`.
    EventSet,
    /// `TIME_CALLBACK_EVENT_PULSE`: pulsa o evento `lpTimeProc`.
    EventPulse,
}

/// Um timer multimídia (`timeSetEvent`): dispara o callback quando o
/// relógio virtual (`now_micros`) passa de `next_fire`.
#[derive(Debug, Clone)]
struct TimeEvent {
    id: u32,
    /// Período em ms (0 é tratado como 1).
    delay_ms: u32,
    /// Função do guest (Function) ou handle de evento (EventSet/Pulse).
    callback: u32,
    /// `dwUser` passado ao callback.
    user: u32,
    /// `TIME_PERIODIC` (repete) ou `TIME_ONESHOT` (dispara 1×).
    periodic: bool,
    kind: TimerKind,
    /// Instante virtual (micros) do próximo disparo.
    next_fire: u64,
    /// Frame em que o timer foi criado (`frames` no `timeSetEvent`).
    /// O callback só dispara depois que o jogo apresentou N frames
    /// desde a criação (ver `TIMER_MIN_FRAMES_AFTER_CREATION`) — o
    /// relógio virtual faz um timer de 10 ms disparar após só ~30 mil
    /// instruções, no meio do init do SND do Batman, com o SND sem
    /// estado (fault NULL+3 em 0x100aff6d). O gate por frames garante
    /// que o init teve tempo de terminar.
    created_frame: u64,
}

/// Nº mínimo de frames que o jogo precisa apresentar depois que um
/// timer foi criado, antes do 1º disparo do callback. Calibrado no
/// Batman: o SND cria o timer no frame 2 (insn ~29,3M) e o callback
/// quebra o boot se disparar no mesmo frame; o SND init termina nos
/// primeiros frames do logo. N=10 atrasa o 1º disparo para ~frame 12,
/// já depois do init.
///
/// ACHADO-042 (Fase 6): o gate NÃO vale mais para todo jogo — é uma
/// flag do perfil de compatibilidade do Batman (`timer_frame_gate`),
/// com override `EMU_TIMER_FRAME_GATE=on|off`. Sem a flag, o timer
/// dispara no prazo pedido, como no Windows.
const TIMER_MIN_FRAMES_AFTER_CREATION: u64 = 10;

/// Perfil de compatibilidade por jogo (ACHADO-042): hacks calibrados
/// num título moram aqui, nomeados e com override por ambiente, em
/// vez de constantes escondidas no caminho genérico. A chave é o
/// basename do exe principal (case-insensitive).
pub(crate) fn compat_timer_frame_gate(module_path: &str) -> bool {
    match std::env::var("EMU_TIMER_FRAME_GATE").ok().as_deref() {
        Some("on") | Some("1") | Some("true") => return true,
        Some("off") | Some("0") | Some("false") => return false,
        _ => {}
    }
    let base = module_path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(module_path)
        .to_ascii_lowercase();
    // Batman: Vengeance — SND init (ver TIMER_MIN_FRAMES_AFTER_CREATION).
    base == "batman.exe"
}

/// Memória embrulhada que registra os writes do replay (undo log do
/// verify noskip/collect). Cada `write` guarda (addr, bytes_antigos)
/// antes de escrever. No DIVERGE coletado, desfazer o log (ordem
/// reversa) devolve a memória ao estado pós-JIT exato — sem isso o
/// replay deixa o heap corrompido (ele escreve valores errados nos
/// endereços que a cadeia leu após escrever, fora do snapshot de
/// escopo) e a trajetória do jogo desvia (o collect 1B ficou com
/// frames=0 aos 700M por causa disso).
/// Todos os writes do interpretador passam por `write` (os
/// `write_u8/u16/u32` padrão delegam para ele) e o interpretador não
/// usa `slice_mut`, então basta interceptar `write`. Os writes do JIT
/// não passam por aqui (vão direto pelo ponteiro base), então o log só
/// vê o replay.
struct ReplayLogMem<'a> {
    inner: &'a mut dyn GuestMemory,
    /// (addr, len, bytes_antigos) — inline até 8 bytes, que cobre todos
    /// os writes do interpretador (u8/u16/u32 e pares u32 do x87). Sem
    /// alocação por write: a versão com `Vec<u8>` por entrada deixou o
    /// collect ~2,5× mais lento.
    log: Vec<(u32, u8, [u8; 8])>,
    /// Writes maiores que 8 bytes (não ocorrem no interpretador hoje).
    overflow: Vec<(u32, Vec<u8>)>,
}

impl<'a> ReplayLogMem<'a> {
    fn new(inner: &'a mut dyn GuestMemory) -> Self {
        ReplayLogMem {
            inner,
            log: Vec::new(),
            overflow: Vec::new(),
        }
    }
}

impl GuestMemory for ReplayLogMem<'_> {
    fn read(&self, addr: Address, dst: &mut [u8]) -> EmuResult<()> {
        self.inner.read(addr, dst)
    }

    fn write(&mut self, addr: Address, src: &[u8]) -> EmuResult<()> {
        if src.len() <= 8 {
            let mut old = [0u8; 8];
            if self.inner.read(addr, &mut old[..src.len()]).is_ok() {
                self.log.push((addr, src.len() as u8, old));
            }
        } else {
            let mut old = vec![0u8; src.len()];
            if self.inner.read(addr, &mut old).is_ok() {
                self.overflow.push((addr, old));
            }
        }
        self.inner.write(addr, src)
    }

    fn slice(&self, addr: Address, len: usize) -> EmuResult<&[u8]> {
        self.inner.slice(addr, len)
    }

    fn slice_mut(&mut self, addr: Address, len: usize) -> EmuResult<&mut [u8]> {
        self.inner.slice_mut(addr, len)
    }

    fn is_mapped(&self, addr: Address, len: usize) -> bool {
        self.inner.is_mapped(addr, len)
    }
}

pub struct Machine {
    pub mem: GuestArena,
    pub regs: Registers,
    pub hle: HleRegistry,
    pub thunks: ThunkTable,
    pub interp: Interpreter,
    /// Saída de stdout capturada (diagnóstico).
    pub stdout: Vec<u8>,
    /// Código de saída, se o guest pediu.
    pub exit_code: Option<u32>,
    /// Base do módulo principal.
    pub main_base: Address,
    /// Se `true`, ecoa o stdout no terminal.
    pub echo_stdout: bool,
    /// Base do TEB (apontada pelo FS).
    pub teb_base: Address,
    /// Tabela de handles do guest.
    pub handles: Vec<(u32, HandleTag)>,
    /// Próximo handle livre.
    next_handle: u32,
    /// Último erro do guest.
    pub last_error: u32,
    /// Imprime cada instrução executada (diagnóstico).
    /// `EMU_FORCE_ACTIVE` lido uma vez na construção (o loop principal o
    /// testava a cada iteração — `env::var` aloca e varre o ambiente).
    pub force_active: bool,
    /// `EMU_OPSTATS` lido uma vez (idem, a cada passo do interpretador).
    pub opstats_enabled: bool,
    /// `EMU_SEH_TRACE` lido uma vez (o dispatch testava a cada frame SEH).
    pub seh_trace: bool,
    /// Perfil por seção (`EMU_PROF=1`): tempos acumulados do loop principal.
    pub prof_enabled: bool,
    prof_wall0: std::time::Instant,
    prof_jit_ns: u64,
    /// Diagnóstico do loop principal (só incrementa com EMU_PROF):
    /// iterações, hits de thunk, iters com watch armado, writes em
    /// recent_eips, chamadas a fire_due_timers com timers, e o tempo
    /// amostrado (x1024) do segmento pré-JIT.
    dbg_iters: u64,
    dbg_thunk_hit: u64,
    dbg_watch_iters: u64,
    dbg_recent_writes: u64,
    dbg_timer_calls: u64,
    prof_loop_pre_ns: u64,
    /// Sub-split amostrado (x1024) do `loop_pre`: do início do segmento
    /// até depois de `schedule_threads`/timers/polls (o resto do
    /// segmento é force_active/trap/trace/thunk/watch).
    prof_pre_sched_ns: u64,
    /// Sub-splits amostrados (x1024) do `loop_pre`: até o fim de
    /// `schedule_threads` e do início do thunk até o fim do segmento.
    prof_pre_schedcall_ns: u64,
    prof_pre_thunk_ns: u64,
    /// Tempos do caminho de draw do HLE (só sob EMU_PROF): resolução
    /// em emit_draw e enqueue (emit_draw_resolved) por draw.
    prof_emit_resolve_ns: u64,
    prof_emit_enqueue_ns: u64,
    /// Custo do `build_draw_state` por draw (Fase 3 rodada 2): só
    /// sob EMU_PROF; `prof_draw_state_calls` = nº de draws medidos.
    pub prof_draw_state_ns: u64,
    pub prof_draw_state_calls: u64,
    /// Amostragem do resíduo: contabilidade pós-despacho JIT e glue do
    /// caminho interp (mnemonic + match), somas brutas + amostras.
    prof_post_ns_raw: u64,
    prof_post_samples: u64,
    prof_interp_glue_ns_raw: u64,
    prof_interp_glue_samples: u64,
    prof_interp_ns: u64,
    prof_hle_ns: u64,
    /// Por-função (só com `EMU_PROF=1`): (dll, func) → (chamadas, ns).
    /// Chave `(Rc<str>, Rc<str>)` do thunk: sem `format!` por chamada
    /// (ACHADO-051) — o relatório monta o "dll!func" só na impressão.
    prof_hle_by_func: std::collections::HashMap<(std::rc::Rc<str>, std::rc::Rc<str>), (u64, u64)>,
    /// Cache de 1 entrada do lookup de thunk (o mesmo call-site COM repete
    /// a cada draw; o `HashMap` custava por iteração do loop principal).
    thunk_cache_eip: u32,
    thunk_cache_val: Option<crate::thunks::ThunkEntry>,
    pub trace: bool,
    /// Imprime apenas chamadas HLE (diagnóstico leve; não imprime instruções).
    pub hle_trace: bool,
    /// Contador de instruções (para limitar o trace).
    pub trace_count: u64,
    /// Heap do guest (bump).
    pub heap_cursor: Address,
    /// Fim do heap.
    pub heap_limit: Address,
    /// Valores TLS alocados.
    pub tls: Vec<u32>,
    /// Relógio virtual em microssegundos.
    pub clock_micros: u64,
    /// Relógio ancorado no relógio de parede (modo tempo-real, Android):
    /// `now_micros` devolve o tempo real decorrido em vez do virtual por
    /// instrução. Sem isto os jogos rodam ~19x acelerados no celular —
    /// o virtual avança a ~3B insn/s e o celular executa 20–30M/s, então
    /// cada frame real carrega ~476 ms virtuais (vídeos de 2026-12-13).
    /// Headless fica determinístico (controles de regressão exatos);
    /// `EMU_WALLCLOCK=1` liga no CLI para medir, o JNI liga no Android.
    wallclock: bool,
    /// Âncora do modo parede: (instante do host, micros do guest nele).
    /// `now_micros` = base + decorrido: monotônico e contínuo na troca
    /// de modo (sem salto de tempo para o guest). `Some` sse `wallclock`.
    wall_anchor: Option<(std::time::Instant, u64)>,
    /// Instante guest congelado no início da pausa (ACHADO-046):
    /// `pause_wallclock` grava, `reanchor_wallclock` retoma dele —
    /// sem isto a reancoragem no resume usaria o relógio já saltado.
    wall_paused_at: Option<u64>,
    /// Teto de parede de uma chamada a `run()` (ms; 0 = sem teto, o
    /// padrão headless). O JNI arma 250 ms por fatia: sem isto uma
    /// fatia de 5M instruções num loop `Sleep(100)` do guest (logos
    /// do Antz: 47 instruções por 100 ms de parede) nunca retorna e
    /// pause/stop — checados entre fatias — ficam mortos por dezenas
    /// de segundos (log do celular 2026-12-18).
    run_wall_budget_ms: u64,
    /// Ritmo do Present no modo parede (micros entre presents; 0 = sem
    /// ritmo, o padrão). O swapchain é MAILBOX (não ritma o produtor):
    /// jogo de passo fixo por frame apresentaria acima do refresh
    /// mesmo com o relógio certo. Opt-in via `EMU_PRESENT_HZ` (ex.:
    /// 120) — desligado por padrão porque segurar presents empurrou o
    /// Antz (delta-time) para um equilíbrio ruim de substeps.
    present_interval_micros: u64,
    /// Próxima deadline de Present (modo parede).
    present_next: Option<std::time::Instant>,
    /// Média móvel do trabalho do jogo entre presents (micros): o ritmo
    /// só atua se o jogo apresenta sustentadamente mais rápido que o
    /// refresh. Jogo mais lento que o refresh nunca é segurado — segurar
    /// infla o delta que ele lê do relógio e ele faz mais substeps por
    /// frame (medido no Antz: pace fixo derrubou 45,8 para 10,8 FPS
    /// neste host, com o mesmo insn/s).
    present_work_ema_micros: u64,
    /// Fim do último Present (pós-espera), para medir o trabalho.
    present_last_end: Option<std::time::Instant>,
    /// Divisor do relógio determinístico (`instructions / clock_div`
    /// micros). Padrão 3 (inalterado); `EMU_CLOCK_DIV=N` reproduz
    /// regimes de ritmo do guest (ex.: 30 ≈ JIT do celular a ~30M
    /// guest/s) sem recompilar — diagnóstico de pacing/espiral.
    clock_div: u64,
    /// Anti-espiral de timestep fixo: teto (micros) de quanto o
    /// relógio do guest pode avançar entre dois Presents. `None` =
    /// padrão do modo (100 ms no modo parede, desligado no
    /// determinístico p/ os controles exatos); `EMU_ANTISPIRAL_MS`
    /// força um valor (0 desliga em qualquer modo).
    antispiral_cap_env: Option<u64>,
    /// Instante do guest no último Present (âncora do teto);
    /// `None` até o primeiro Present — antes dele não há teto
    /// (boot/load sem apresentar não pode congelar timeouts).
    antispiral_anchor_micros: Option<u64>,
    /// Atraso absorvido pela dilatação: `now = raw - lag`, preso ao
    /// teto `âncora + cap`. No Present o excesso vira lag (perdoado),
    /// então o guest roda em câmera lenta quando não acompanha, em
    /// vez de acumular dívida de acumulador sem fim (a espiral).
    antispiral_lag_micros: u64,
    /// Quantas vezes o teto mordeu (diagnóstico/medição da política).
    pub antispiral_clamps: u64,
    /// Caminho do módulo principal.
    pub module_path: String,
    /// Módulos carregados dinamicamente (handle → nome).
    pub loaded_libs: std::collections::HashMap<u32, String>,
    /// EIP da última instrução que falhou (diagnóstico).
    pub fault_eip: u32,
    /// Anel dos últimos `(eip, esp)` executados (diagnóstico em falhas).
    pub recent_eips: Vec<(u32, u32)>,
    /// Índice de escrita do anel de EIPs.
    recent_pos: usize,
    /// Endereços monitorados (watchpoints): imprime `eip` quando algum
    /// deles muda. Vários separados por vírgula em `EMU_WATCH`.
    pub watch_addrs: Vec<u32>,
    /// Poke de diagnóstico com atraso: `(instruções, endereço, valor)` —
    /// escreve `valor` em `endereço` quando o contador de instruções
    /// desta chamada a `run()` atinge `instruções` (uma vez por entrada;
    /// `EMU_POKE_AT`).
    pub poke_at: Vec<(u64, u32, u32)>,
    /// Endereço de função do guest cuja entrada deve ser logada (diagnóstico).
    pub trap_entry: Option<u32>,
    /// Loga o trap só a partir de N instruções executadas (`EMU_TRAP_AT=N:addr`;
    /// 0 = desde o início). Permite ver o estado perto do congelamento.
    pub trap_start_insn: u64,
    /// Pump de eventos injetado pelo host (`EMU_PUMP=addr:arg1:arg2:every:start`):
    /// a cada `every` instruções (a partir de `start`) chama
    /// `call_guest(addr, [arg1, arg2])`. O Madagascar depende de um pump de
    /// eventos do Windows (WM_TIMER) que o HLE não entrega; com isso o drain
    /// de load re-dribla pelo host. O `start` evita injetar durante o boot.
    pub pump: Option<(Address, Vec<u32>, u64, u64)>,
    /// Última instrução em que o pump rodou.
    pub pump_last_insn: u64,
    /// Multi-trap: lista de `(endereço, contagem)` monitorada silenciosamente.
    pub trap_points: Vec<(u32, u64)>,
    /// Janela de trace de EIPs: quando `Some((start, end, count))`, registra os
    /// EIPs das próximas `count` instruções (a partir da instrução `start`).
    pub eip_trace_window: Option<(u32, u32, u32)>,
    /// EIPs registrados na janela.
    pub eip_trace: Vec<u32>,
    /// Contagem silenciosa de entradas no `trap_entry` (sem log por chamada).
    pub trap_hits: u64,
    /// Último ESP observado na entrada do `trap_entry` (diagnóstico).
    pub trap_last_esp: u32,
    /// Imprime um resumo de progresso a cada N instruções (0 = desligado).
    pub status_every: u64,
    /// Próxima marca de instruções do anel diagnóstico (a cada 1M até
    /// 400M: no celular, se uma fatia nunca retorna, a última marca
    /// nomeia o EIP de despacho e o último marco HLE antes do hang).
    diag_next_mark: u64,
    /// Último marco HLE/COM chamado (p/ a marca de instruções).
    diag_last_hle: String,
    /// Bisseção por hash de estado (`EMU_STATE_HASH=N`, rodada 4 do JIT
    /// zero-interpretador): a cada N instruções registra um hash da
    /// memória do guest (0 = desligado). Loga um hash combinado por
    /// amostra + as páginas que mudaram desde a amostra anterior, para
    /// comparar runs do JIT e do interpretador e achar o primeiro
    /// intervalo em que a memória diverge (divergência só-de-memória:
    /// registradores iguais, valor escrito diferente — invisível ao
    /// verify por bloco, que "cura" o valor no replay).
    pub state_hash_every: u64,
    /// Última instrução em que o hash de estado foi registrado.
    pub state_hash_last: u64,
    /// Último hash visto por página (índice de 4 KiB) — para logar só
    /// os deltas entre amostras.
    pub state_hash_cache: std::collections::HashMap<u32, u64>,
    /// Dump de memória pontual (`EMU_MEM_DUMP_AT=<insn>:<addr>:<len>`):
    /// quando o contador de instruções atinge `insn`, despeja `len`
    /// bytes a partir de `addr` em hexadecimal e desarma (uso único).
    /// Serve para comparar byte a byte uma página entre runs do JIT e
    /// do interpretador depois que o hash de estado isolou a janela.
    /// Dumps de memória pontuais (`EMU_MEM_DUMP_AT`, rodada 4): lista de
    /// `(insn, addr, len)`; cada um dispara uma só vez quando o contador
    /// de instruções atinge `insn`. Aceita vários, separados por `;`.
    pub mem_dump_at: Vec<(u64, u32, u32)>,
    /// Dump de memória por EIP (`EMU_MEM_DUMP_EIP=<eip>:<addr>:<len>`):
    /// dispara na primeira vez em que o loop principal está prestes a
    /// executar a instrução em `eip`. Ao contrário do dump por contador
    /// de instruções, é exato por trajetória: JIT e interpretador contam
    /// instruções de forma diferente (o JIT não conta chamadas HLE via
    /// thunk em `instructions`; REP conta iterações num modo e 1 passo
    /// no outro), então só o EIP alinha os dois modos no mesmo ponto do
    /// programa. O EIP precisa ser início de bloco (alvo de salto/call/
    /// retorno) — dentro de um bloco o loop não o observa.
    pub mem_dump_eip: Option<(u32, u32, u32)>,
    /// Dump do estado x87 por EIP (`EMU_X87_DUMP_EIP=<eip>:<min_insn>:<max_insn>[;...]`,
    /// rodada 9): dispara toda vez em que o loop principal está prestes a
    /// executar a instrução em `eip` com `min_insn <= instructions <= max_insn`
    /// (até 200 dumps no total). Imprime TOP, control/status, st(0..7) em bits
    /// + tags, e os registradores inteiros. Serve para comparar o estado da
    /// pilha x87 entre JIT e interpretador no início do teste de frustum
    /// (0x513c03) e na entrada do bloco do `setg` (0x513c4a). O EIP precisa
    /// ser início de bloco (ponto de despacho), como no `mem_dump_eip`.
    pub x87_dump_eip: Vec<(u32, u64, u64)>,
    /// Quantos dumps x87 já foram impressos (teto de 200, anti-explosão).
    pub x87_dump_count: u32,
    /// Loga draws descartados (`EMU_DROP_LOG=1`, rodada 4): no descarte
    /// por falta de recurso GPU do VB, imprime o ret do chamador, o VB
    /// e a primitiva — para achar qual código do jogo emite os draws
    /// extras que só um modo faz.
    pub drop_log: bool,
    /// Contador de "dicas" de progresso do render (log único por evento).
    pub render_hints: std::collections::HashSet<&'static str>,
    /// Contadores de render D3D8.
    pub counters: RenderCounters,
    /// Histograma de tipos de instrução x86 (diagnóstico `EMU_OPSTATS`).
    pub op_stats: std::collections::HashMap<String, u64>,
    /// Amostragem de EIP por thread (diagnóstico `EMU_EIP_SAMPLE=N`): a cada N
    /// instruções, registra `(thread, eip)` num histograma; `print_status`
    /// mostra os maiores. Serve para achar onde o tempo vai sem trace pesado.
    pub eip_hist: std::collections::HashMap<(u32, u32), u64>,
    /// Intervalo de amostragem do histograma (0 = desligado).
    pub eip_sample_every: u64,
    /// Histograma de endereços de retorno `[esp]` por thread (agrupa por
    /// função chamadora; `EMU_EIP_SAMPLE` liga ambos).
    pub ret_hist: std::collections::HashMap<(u32, u32), u64>,
    /// Histograma de `[ebp+4]` (ret do frame atual) por thread.
    pub frame_hist: std::collections::HashMap<(u32, u32), u64>,
    /// Histograma dos endereços de retorno dos `Present` do guest
    /// (diagnóstico `EMU_PRESENT_RET=1`).
    pub present_ret_hist: std::collections::HashMap<u32, u64>,
    /// Modo de verificação: compara o JIT com o interpretador bloco a bloco.
    pub verify_jit: bool,
    /// Variante `EMU_JIT_VERIFY_NOSKIP` do verify: não pula a comparação
    /// dos blocos que escrevem memória (o verify comum os pula por causa
    /// do `chain_wrote_mem` — foi o esconderijo do `sin`/`fprem1` do CRT).
    /// Por padrão o noskip é "lite" (replay sobre a memória pós-JIT);
    /// ver `verify_noskip_snap` para o modo com snapshot.
    pub verify_noskip: bool,
    /// `EMU_JIT_VERIFY_NOSKIP_SNAP=1`: liga o snapshot integral acima.
    /// Desligado, o noskip usa o snapshot com escopo (pilha + TEB,
    /// `GuestArena::snapshot_scoped`) — ~70× mais barato e suficiente
    /// para a classe dominante de falsos positivos (contadores locais
    /// de loop). `EMU_JIT_VERIFY_NOSKIP_LITE=1` desliga até o escopo:
    /// o replay roda sobre a memória pós-JIT (só para comparação de
    /// velocidade; dá falso positivo em qualquer RMW).
    pub verify_noskip_snap: bool,
    pub verify_noskip_lite: bool,
    /// `EMU_JIT_VERIFY_NOSKIP_EIP=0x...`: com snapshot ligado, só tira
    /// snapshot dos blocos que começam neste eip (confirmação direcionada
    /// de um candidato achado no lite).
    pub verify_noskip_only_eip: Option<u32>,
    /// `EMU_JIT_VERIFY_NOSKIP_SKIP=0x...,0x...`: eips cujas cadeias que
    /// escrevem memória NÃO são comparadas nem no lite — falsos positivos
    /// já classificados (ex.: 0x52eb60, o entry point, que lê `fs:[0]`
    /// e depois o escreve: o replay relê o valor escrito pelo JIT).
    /// Também exclui o eip do verify inteiro (ver o `if self.verify_jit`
    /// no loop principal): um eip listado roda só no JIT, sem snapshot
    /// nem replay — o que também economiza o snapshot dos sites quentes
    /// já listados.
    pub verify_noskip_skip_eips: Vec<u32>,
    /// `EMU_JIT_VERIFY_COLLECT=1`: no DIVERGE, em vez de abortar, loga,
    /// põe o eip na blocklist em memória, restaura o snapshot pós-JIT
    /// (fotografado antes do replay) e segue com o estado do JIT. Uma só
    /// run varre 1B coletando TODOS os candidatos, em vez de uma run por
    /// candidato. A classificação (falso positivo vs real) é feita depois,
    /// pelo desmontado de cada eip. Só funciona com snapshot (não no
    /// lite/gap); sem snapshot, aborta como antes.
    pub verify_collect: bool,
    /// Quantos DIVERGEs o collect já coletou (diagnóstico).
    pub verify_collected: u64,
    /// Buffers reutilizáveis do snapshot noskip (páginas + conteúdo).
    pub verify_snap_pages: Vec<u32>,
    pub verify_snap_buf: Vec<u8>,
    /// Buffer do snapshot pós-JIT: fotografado logo após o JIT rodar
    /// (quando há snapshot), nas mesmas páginas do pré-snapshot.
    /// Após o replay ele é restaurado, para a memória voltar exatamente
    /// ao estado pós-JIT e o replay ser transparente (ver o comentário
    /// no `if diverged` do loop principal).
    pub verify_post_buf: Vec<u8>,
    /// Contadores do verify (diagnóstico): blocos pulados por escreverem
    /// memória (só no verify comum), snapshots tirados, cadeias que
    /// escreveram sem snapshot (primeiro bloco não escrevia — o replay
    /// continua pulado nesses), e comparações lite (noskip sem snapshot).
    pub verify_skipped: u64,
    pub verify_noskip_snaps: u64,
    pub verify_noskip_gap: u64,
    pub verify_lite_cmps: u64,
    /// Ponteiro para a linha de comando em memória do guest.
    pub cmd_line_ptr: u32,
    /// Argumentos extras da linha de comando do guest (após o caminho do
    /// exe, ex.: "-C3"). Vem de `EMU_CMDLINE` no emu-cli. Jogos como o
    /// Antz Extreme Racing exigem um `-C<n>` (nível de detalhe) e saem
    /// com código 123 sem ele — o parser retorna -1 quando não há switch.
    pub cmdline_args: String,
    /// HWND da janela principal (0 = ainda não criada).
    pub main_hwnd: Address,
    /// `WndProc` do guest (capturado em `RegisterClassExA`), se registrado.
    pub wndproc: Address,
    /// Resultado do último `EndDialog` (para `DialogBoxParamA` devolver).
    pub dialog_result: Option<u32>,
    /// Fila de mensagens sintéticas pendentes: `(hwnd, message, wparam, lparam)`.
    pub msg_queue: std::collections::VecDeque<(u32, u32, u32, u32)>,
    /// HWND aguardando a injeção de ativação (feita após abrir o `.stream`).
    pub pending_activate_hwnd: Option<u32>,
    /// A injeção de ativação já foi feita?
    pub pending_activate_done: bool,
    /// Contador de faults tolerados (diagnóstico `EMU_TOLERATE_FAULT`).
    pub fault_count: u32,
    /// Largura x altura da tela virtual.
    pub display: (u32, u32),
    /// Tabela de arquivos (VFS).
    pub files: FileTable,
    /// Dispositivos winmm abertos (waveOut/MCI, ACHADO-054).
    pub winmm: emu_api::hle::WinmmState,
    /// Linha do tempo do FilterGraph DirectShow (ACHADO-054).
    pub dshow: crate::directshow::Timeline,
    /// *File mappings* (`CreateFileMappingA`): mapping handle -> bytes do arquivo.
    /// Mapping id → handle de arquivo do VFS (o conteúdo é relido no
    /// `MapViewOfFile`, nunca snapshot no create: um mapping criado
    /// antes das escritas e visto depois precisa ver os dados novos).
    pub file_mappings: std::collections::HashMap<u32, u32>,
    /// Views mapeadas vivas (ACHADO-036): sincronizadas com o arquivo
    /// nas fronteiras de API (Read/Write/Unmap/Flush/Close).
    pub file_views: Vec<FileView>,
    /// Mappings anônimos (`CreateFileMappingA` com INVALID_HANDLE_VALUE):
    /// handle -> backing store.
    pub anon_mappings: std::collections::HashMap<u32, Vec<u8>>,
    /// Tamanho declarado de cada mapping (0 = tamanho do arquivo).
    pub mapping_sizes: std::collections::HashMap<u32, u64>,
    /// `flProtect` de cada mapping (PAGE_READONLY não propaga escrita).
    pub mapping_protect: std::collections::HashMap<u32, u32>,
    /// Mappings já fechados via `CloseHandle` cujo backing anônimo
    /// ainda vive para as views abertas (MapView novo falha).
    pub closed_mappings: std::collections::HashSet<u32>,
    /// Handles de arquivo já fechados pelo guest mas retidos no VFS
    /// por um mapping/view vivo: o arquivo continua existindo para a
    /// view, mas o guest não pode mais usar o handle.
    pub closed_file_handles: std::collections::HashSet<u32>,
    /// Arquivos abertos via CreateFile: (handle, caminho normalizado,
    /// access, share) — p/ ERROR_SHARING_VIOLATION (ACHADO-036).
    pub open_file_shares: Vec<(u32, String, u32, u32)>,
    /// Próximo handle de mapping.
    pub next_mapping: u32,
    /// Registro virtual: `caminho\valor -> (tipo, bytes)`.
    pub registry: std::collections::HashMap<String, (u32, Vec<u8>)>,
    /// Handles de chave abertos: `(handle, caminho)`.
    pub registry_handles: Vec<(u32, String)>,
    /// Chaves que existem (mesmo sem valores) — `RegOpenKey` de chave
    /// ausente falha com ERROR_FILE_NOT_FOUND (ACHADO-037).
    pub registry_keys: std::collections::HashSet<String>,
    /// Caixa de exibição das chaves: caminho minúsculo -> caminho
    /// como criado (o registro é case-insensitive na busca, mas
    /// `RegEnumKeyExA` devolve a caixa original).
    pub registry_key_case: std::collections::HashMap<String, String>,
    /// Caixa de exibição dos valores: `chave\\valor` minúsculo ->
    /// nome do valor como criado (`RegEnumValueA`).
    pub registry_value_case: std::collections::HashMap<String, String>,
    /// Arquivo de persistência do registro (None = volátil; definido
    /// por `EMU_REGISTRY_FILE` ou `set_registry_path` no JNI).
    pub registry_path: Option<std::path::PathBuf>,
    /// Próximo handle de registro.
    next_reg_handle: u32,
    /// Tamanho de cada alocação do guest (`endereço -> tamanho`).
    pub alloc_sizes: std::collections::HashMap<u32, u32>,
    /// Blocos liberados do heap do guest (`endereço -> tamanho`), prontos
    /// para reuso por `guest_alloc` (free-list, round 6). Ordenado por
    /// endereço para coalescer blocos vizinhos no `guest_free`. As
    /// páginas continuam mapeadas (não há decommit).
    pub free_blocks: std::collections::BTreeMap<u32, u32>,
    /// Profundidade atual de `call_guest` (reentrância).
    guest_call_depth: u32,
    /// Células de imports de dados (`dll!func` -> endereço da variável).
    data_imports: std::collections::HashMap<String, u32>,
    /// Módulos do guest carregados (nome minúsculo -> base + exports).
    pub guest_modules: Vec<GuestModule>,
    /// Módulos em processo de carga (proteção contra ciclo de imports).
    loading_modules: std::collections::HashSet<String>,
    /// Nomes de objetos de sincronização criados (mutex/evento).
    pub named_objects: Vec<String>,
    /// Objetos de sincronização nomeados DESTA máquina: nome
    /// minúsculo -> handle (antes era um mapa global no handler,
    /// que vazava handles entre execuções no mesmo processo).
    pub named_sync: std::collections::HashMap<String, u32>,
    /// Objetos de sincronização com estado (semáforo/evento/mutex).
    pub sync_objects: Vec<SyncObject>,
    /// Próxima base de pilha de thread (região 0x0100_0000).
    thread_stack_cursor: u32,
    /// Próxima base de TEB de thread (região 0x7F00_0000).
    thread_teb_cursor: u32,
    /// Próximo handle de objeto de sincronização.
    next_sync_handle: u32,
    /// Profundidade de carga (limite de segurança).
    load_depth: u32,
    /// Objetos COM vivos (D3D8 etc.).
    pub com: crate::com::ComRegistry,
    /// Threads cooperativas (a 0 é a principal).
    pub threads: Vec<ThreadCtx>,
    /// Índice da thread em execução.
    cur_thread: usize,
    /// Se a HLE pediu para ceder a vez (`Sleep`/`Wait`/`GetMessage`).
    pub thread_yield: bool,
    /// Contador de trocas de thread do escalonador. Usado pelo wake por
    /// timeout finito: uma deadline só expira depois que as outras threads
    /// prontas rodaram desde o bloqueio (ver `deadline_may_expire`).
    sched_switches: u64,
    /// Próximo handle de thread.
    next_thread_handle: u32,
    /// Próximo TID (a principal é 0x1238, histórico; workers sobem).
    next_tid: u32,
    /// CriticalSections vivas por endereço guest (ACHADO-033).
    pub critical_sections: std::collections::HashMap<u32, CsState>,
    /// Timers de user32 (`SetTimer`/`WM_TIMER`, ACHADO-034).
    pub user_timers: Vec<UserTimer>,
    /// Próximo id sintético de timer user32 (hwnd=0).
    next_user_timer_id: u32,
    /// Dona de cada hwnd: hwnd -> handle da thread criadora.
    pub hwnd_owners: std::collections::HashMap<u32, u32>,
    /// Vezes que o anti-deadlock acordou uma thread sem satisfazer o
    /// wait (telemetria do ACHADO-033; logado sob EMU_TRACE).
    pub anti_deadlock_wakes: u64,
    /// Filtro de exceção não tratada (`SetUnhandledExceptionFilter`).
    pub unhandled_filter: u32,
    /// Guarda anti-loop de re-dispatch SEH: (eip, código, repetições).
    seh_redispatch: (u32, u32, u32),
    /// O próximo bloqueio de `advance_clock` é alertável (SleepEx).
    next_sleep_alertable: bool,
    /// Timers multimídia ativos (`timeSetEvent`).
    timers: Vec<TimeEvent>,
    /// Próximo id de timer multimídia (começa em 1; 0 nunca é válido).
    next_timer_id: u32,
    /// Último instante virtual (µs) em que `dsound_poll_notifications`
    /// varreu as notificações do DirectSound. O poll roda no loop
    /// principal a cada instrução, mas o trabalho real só acontece a cada
    /// 1 ms virtual — sem isto o scan dos objetos COM custaria por
    /// instrução enquanto um som com notificações toca.
    pub dsound_notify_last_poll: u64,
    /// Áudio DirectSound empurrado ao sink global (`emu_audio`): frames PCM
    /// entregues e número de pushes (0 = nenhum sink instalado — mudo, como
    /// antes). Contadores por máquina, não o estado do sink.
    pub audio_frames_pushed: u64,
    pub audio_pushes: u64,
    /// Total de instruções executadas (estatística).
    pub instructions: u64,
    /// Instruções executadas dentro de `call_guest` desde o último dreno
    /// em `run()` (F8 Bob Esponja). O `call_guest` não passava pelo loop
    /// principal, então suas instruções não contavam em `executed` nem em
    /// `instructions`: uma chamada longa (ex.: o blitter MMX do Bink, ~7M
    /// insn/frame) congelava o contador e o orçamento nunca era atingido.
    /// `call_guest` soma aqui (e em `instructions`); `run()` drena para
    /// `executed` no topo de cada iteração.
    pub guest_insn: u64,
    /// Teclas fake temporizadas via `EMU_FAKE_KEYS`
    /// (`inicio:fim:dik_hex,...` em instruções): (início, fim_exclusivo, DIK).
    /// Injetadas no estado de teclado do DirectInput (256 bytes) p/ navegar
    /// menus em capturas/testes — sem isto não há caminho de teclado no
    /// desktop (ver README § Input mapping).
    pub fake_keys: Vec<(u64, u64, u8)>,
    /// Última posição do cursor já postada ao guest pelo poll de mouse
    /// (diff → `WM_MOUSEMOVE`); `None` até o primeiro poll com posição.
    mouse_prev_pos: Option<(i32, i32)>,
    /// Espelho do último estado de teclado postado como mensagens
    /// (WM_KEYDOWN/WM_KEYUP). Diff do `emu_input::keyboard_state_bytes`:
    /// só transição posta, então a fila não inunda com o jogo
    /// bombeando mensagens por frame.
    real_keys_prev: [bool; 256],
    /// Última geração de `emu_input` processada no loop principal: evita
    /// chamar `keyboard_state_bytes()` (mutex + 256 B) em toda iteração.
    last_keyboard_gen: u64,
    /// Último `ButtonDown(0)` do poll (tick, x, y), para a detecção de
    /// duplo clique (janela de `GetDoubleClickTime` e retângulo de
    /// `SM_CXDOUBLECLK` — o segundo down vira `WM_LBUTTONDBLCLK`).
    mouse_last_down: Option<(u32, i32, i32)>,
    /// Quadros apresentados (estatística).
    pub frames: u64,
    /// JIT x86→AArch64 (opcional; desligado por padrão).
    pub jit: Option<Box<emu_cpu_jit::Jit>>,
    /// Backend gráfico (Vulkan ou nulo). A camada D3D8 fala só com este trait.
    pub gpu: Option<Box<dyn emu_api::gpu::GpuBackend>>,
    /// Alvo de renderização atual (superfície/backbuffer).
    pub render_target: Option<emu_api::gpu::GpuResource>,
    /// Última cor de limpeza pedida pelo D3D8 (para tirar screenshot).
    pub last_clear: Option<emu_api::gpu::ClearColor>,
    /// Se o D3D8 pediu `Present` desde a última leitura.
    pub present_pending: bool,
    /// Buffer temporário reutilizável para `LockRect` do D3D8.
    pub d3d8_lockrect_buffer: Address,
    /// Capacidade do buffer temporário de `LockRect`.
    pub d3d8_lockrect_capacity: u32,
    /// Buffer reutilizável para `Lock` de buffer de áudio.
    pub d3d8_audio_buffer: Address,
    /// Capacidade do buffer de áudio.
    pub d3d8_audio_capacity: u32,
    /// Fonte de vértices ativa (`SetStreamSource`, slot 83).
    pub stream_source: Option<StreamSource>,
    /// Fonte de índices ativa (`SetIndices`, slot 85).
    pub index_buffer: Option<IndexSource>,
    /// Textura ligada por stage (`SetTexture`, slot 61): `this` do
    /// `IDirect3DTexture8` no espaço do guest (`None` = nenhuma).
    pub bound_textures: [Option<Address>; 8],
    /// Alpha blending ligado (`SetRenderState`, state 27).
    pub blend_enable: bool,
    /// Fatores de blend (`SetRenderState`, states 19/20).
    pub blend_src: emu_api::gpu::Blend,
    pub blend_dst: emu_api::gpu::Blend,
    /// Último `LockRect` de textura (`texture8`, slot 16): `(tex, level,
    /// pRect, pitch)` — o `UnlockRect` precisa do retângulo para enviar só
    /// os pixels garantidos. `None` = nenhuma textura travada.
    pub tex_lock: Option<(Address, u32, u32, u32)>,
    /// FVF corrente (`SetVertexShader`, slot 76 do device): é ele que
    /// descreve os vértices dos draws UP (slots 72/73), que não têm
    /// vertex buffer com FVF próprio. 0 = nenhum setado ainda. Pode ser
    /// um código FVF direto (ex.: 0x144) ou um handle de vertex shader
    /// criado por `CreateVertexShader` (nesse caso o fallback por stride
    /// do `emit_draw_up` tenta resolver).
    pub current_fvf: u32,
    /// Matrizes de transformação do D3D8 (`SetTransform`, slot 37 do
    /// device): world, view e projection. Estados `D3DTS_*` do
    /// `d3d8types.h`: VIEW=2, PROJECTION=3, WORLD=256 (WORLD1..3 =
    /// 257..259). Identidade até o jogo setar. Vértices não-transformados
    /// (FVF 0x102, XYZ+TEX1) precisam de world × view × projection,
    /// aplicada na CPU (nada de aritmética float nos shaders, regra do
    /// llvmpipe) — ver `combined_transform` em `d3d8.rs`.
    pub transform_world: [f32; 16],
    pub transform_view: [f32; 16],
    pub transform_projection: [f32; 16],
    /// Cache de `resolve_transform` (world×view×proj) e de `world×view`:
    /// as matrizes mudam só no `SetTransform`, mas eram recombinadas (2
    /// matmul 4×4) a CADA draw. Chave = bits das matrizes (+ viewport p/ o
    /// fallback orto). Comparar 48 floats é ordens mais barato que multiplicar.
    xform_cache_key: ([u32; 16], [u32; 16], [u32; 16], u32, u32),
    xform_cache_val: [f32; 16],
    xform_cache_valid: bool,
    wv_cache_key: ([u32; 16], [u32; 16]),
    wv_cache_val: [f32; 16],
    wv_cache_valid: bool,
    /// Últimas matrizes já logadas no diagnóstico (`SetTransform` só
    /// loga a primeira de cada estado e quando a matriz muda):
    /// (world, view, projection) — `None` = ainda não logada.
    pub transform_logged: [Option<[f32; 16]>; 3],
    /// Linhas de log de matriz já emitidas (teto: o log não pode
    /// explodir se o jogo mudar a matriz world a cada draw).
    pub transform_log_lines: u64,
    /// Viewport corrente (`SetTransform` não — `SetViewport`, slot 40):
    /// (x, y, w, h, min_z, max_z). Padrão = alvo inteiro (0,0,1024,768),
    /// o default do D3D8. O jogo (RenderWare) calcula a projeção
    /// ortográfica a partir dele — com `GetViewport` stub (sem escrever
    /// nada de volta) o jogo lia 0×0 e a projeção saía inf/NaN (ver
    /// `fvf102-findings.md` §1). Guardar o viewport aqui alimenta o
    /// fallback ortográfico de `resolve_transform` em `d3d8.rs`.
    pub viewport: (u32, u32, u32, u32, f32, f32),
    /// `true` só depois de um `SetViewport` válido do guest (ou até
    /// um `SetRenderTarget`, que redefine o viewport p/ o alvo
    /// inteiro). Sem isso o `DrawState` carrega `viewport: None`
    /// (alvo inteiro no backend): o default 1024×768 fotografado em
    /// todo draw virava viewport real num alvo de outro aspecto e
    /// escalava/clipava geometria que o jogo nunca pediu p/ clipar
    /// (rodada 2 da Fase 3). `GetViewport` continua devolvendo
    /// `viewport` (default D3D8) independente da flag.
    pub viewport_explicit: bool,
    /// Anel de vertex buffers temporários para os draws UP: cada draw UP
    /// copia os vértices do ponteiro do guest para o próximo slot e
    /// desenha a partir dele. O anel existe porque o backend só lê o
    /// conteúdo do buffer no `Present` (`prepara_vertices` em
    /// `record_and_submit_frame`): um único buffer compartilhado faria
    /// todos os draws UP de um frame pintarem com os dados do último
    /// upload. `(recurso, tamanho)`.
    pub up_vb_ring: [(Option<emu_api::gpu::GpuResource>, u64); 4],
    /// Próximo slot do anel de VBs temporários.
    pub up_vb_next: usize,
    /// Anel de index buffers temporários para `DrawIndexedPrimitiveUP`
    /// (mesmo motivo do anel de VBs). `(recurso, tamanho)`.
    pub up_ib_ring: [(Option<emu_api::gpu::GpuResource>, u64); 2],
    /// Próximo slot do anel de IBs temporários.
    pub up_ib_next: usize,
    /// Ids GPU criados pelo último restore de savestate NESTE
    /// backend. São os únicos que o próximo load pode destruir: os
    /// ids gravados no arquivo são do backend da sessão do save e
    /// podem colidir com recursos vivos deste backend (Fase 5,
    /// rodada 2). Ids dos backends são monotônicos (nunca reusados),
    /// então destruir um já liberado pelo guest é no-op seguro.
    pub savestate_gpu_ids: Vec<u32>,
    /// Scratch reutilizável p/ compactar uploads de textura não
    /// contíguos (Fase 4, ACHADO-051): antes cada `UnlockRect` alocava
    /// um `Vec` novo do tamanho da textura. Capacidade retida é capada
    /// na devolução (ver `submit_texture_upload_region`).
    pub upload_scratch: Vec<u8>,
}

/// Fonte de vértices ativa definida por `SetStreamSource`.
///
/// O `vb` é o `this` do `IDirect3DVertexBuffer8` no espaço do guest (0 = nenhum).
#[derive(Debug, Clone, Copy)]
pub struct StreamSource {
    /// `this` do vertex buffer.
    pub vb: Address,
    /// Distância entre vértices consecutivos em bytes.
    pub stride: u32,
}

/// Fonte de índices ativa definida por `SetIndices`.
#[derive(Debug, Clone, Copy)]
pub struct IndexSource {
    /// `this` do `IDirect3DIndexBuffer8` (0 = nenhum).
    pub ib: Address,
    /// `BaseVertexIndex` informado no `SetIndices`.
    pub base_vertex: u32,
}

/// Contadores de eventos de render do D3D8 (diagnóstico e progresso).
#[derive(Debug, Default, Clone, Copy)]
pub struct RenderCounters {
    /// Chamadas a `Clear`.
    pub clear: u64,
    /// Chamadas a `BeginScene`.
    pub begin_scene: u64,
    /// Chamadas a `EndScene`.
    pub end_scene: u64,
    /// Chamadas a `Present`.
    pub present: u64,
    /// Chamadas de desenho (slots 70–73).
    pub draws: u64,
    /// Total de primitivas desenhadas (soma de `PrimitiveCount`).
    pub primitives: u64,
    /// Chamadas a `DrawPrimitive` (slot 70).
    pub draw_slot70: u64,
    /// Chamadas a `DrawIndexedPrimitive` (slot 71).
    pub draw_slot71: u64,
    /// Chamadas a `DrawPrimitiveUP` (slot 72).
    pub draw_slot72: u64,
    /// Chamadas a `DrawIndexedPrimitiveUP` (slot 73).
    pub draw_slot73: u64,
    /// Chamadas a `emit_draw` (slots 70/71).
    pub draw_emit: u64,
    /// `emit_draw` descartado: tipo de primitiva desconhecido.
    pub draw_drop_bad_prim: u64,
    /// `emit_draw` descartado: sem `SetStreamSource`.
    pub draw_drop_no_stream: u64,
    /// `emit_draw` descartado: `vb == 0`.
    pub draw_drop_vb_zero: u64,
    /// `emit_draw` descartado: vertex buffer sem recurso GPU (`data[4]==0`).
    pub draw_drop_no_gpu_res: u64,
    /// `emit_draw` descartado: sem backend GPU (`m.gpu` é `None`).
    pub draw_drop_no_gpu: u64,
    /// `GpuCommand::Draw` submetidos ao backend.
    pub draw_submits: u64,
    /// Draws indexados submetidos sem index buffer.
    pub draw_submit_no_ib: u64,
    /// `GpuCommand::UpdateBuffer` submetidos (uploads de `Unlock`).
    pub draw_update_buf: u64,
    /// 1 se o primeiro draw submetido tinha algum byte não-zero no vertex buffer.
    pub draw_first_vb_nonzero: u64,
    /// Chamadas a `CreateTexture` (device, slot 20).
    pub tex_create: u64,
    /// Chamadas a `UpdateTexture` (device, slot 29).
    pub tex_update_texture: u64,
    /// Chamadas a `LockRect` de textura (`texture8`, slot 13).
    pub tex_lockrect: u64,
    /// Chamadas a `UnlockRect` de textura (`texture8`, slot 14).
    pub tex_unlockrect: u64,
    /// Chamadas a `GetSurfaceLevel` (`texture8`, slot 12).
    pub tex_get_surface_level: u64,
    /// Chamadas a `GetLevelDesc` (`texture8`, slot 11).
    pub tex_get_level_desc: u64,
    /// Chamadas a `LockRect` de superfície (`surface8`, slot 9).
    pub surf_lockrect: u64,
    /// Chamadas a `UnlockRect` de superfície (`surface8`, slot 10).
    pub surf_unlockrect: u64,
    /// Chamadas a `SetTexture` (device, slot 61).
    pub set_texture: u64,
    /// Chamadas a `SetTexture` com textura não-nula.
    pub set_texture_nonnull: u64,
    /// Chamadas a `SetTextureStageState` (device, slot 63).
    pub tex_stage_state: u64,
    /// `SetRenderState(D3DRS_ALPHABLENDENABLE)` (state 27).
    pub rs_blend_enable: u64,
    /// `SetRenderState(D3DRS_SRCBLEND)` (state 19).
    pub rs_srcblend: u64,
    /// `SetRenderState(D3DRS_DESTBLEND)` (state 20).
    pub rs_dstblend: u64,
    /// Draws submetidos com uma textura ligada no stage 0.
    pub draw_tex_bound: u64,
    /// `GpuCommand::UpdateTexture` submetidos (uploads de `UnlockRect`).
    pub tex_uploads: u64,
    /// Uploads (buffer+textura) submetidos zero-copy, direto da memória
    /// do guest (Fase 4): o restante passou pelo scratch de compactação.
    pub upload_zero_copy: u64,
    /// Bytes de upload zero-copy (idem).
    pub upload_zero_copy_bytes: u64,
    /// `CopyRects` para o backbuffer emitidos como blit diferido
    /// (`GpuCommand::BlitToRenderTarget` — o vídeo do Bob Esponja).
    pub copyrects_blit: u64,
    /// Chamadas a `SetVertexShader` (device, slot 76).
    pub set_vertex_shader: u64,
    /// Draws UP (slots 72/73) submetidos ao backend (via buffer temporário).
    pub draw_up_submitted: u64,
    /// Draws UP descartados: sem FVF utilizável (nem `SetVertexShader`
    /// nem o fallback por stride).
    pub draw_up_no_fvf: u64,
    /// Draws UP que usaram o fallback de FVF por stride (0x144 quando
    /// stride == 28 e o `SetVertexShader` não deixou um FVF).
    pub draw_up_fvf_fallback: u64,
    /// Draws UP descartados: primitiva inválida ou leitura do ponteiro
    /// do guest falhou.
    pub draw_up_drop: u64,
    /// Crescimentos (criação/substituição) dos buffers temporários de UP.
    pub draw_up_vb_grow: u64,
    /// Chamadas a `SetTransform`/`MultiplyTransform` por estado
    /// (world/view/projection/outros estados `D3DTS_*`).
    pub set_transform_world: u64,
    pub set_transform_view: u64,
    pub set_transform_projection: u64,
    pub set_transform_other: u64,
    /// Draws 0x102 cuja matriz combinada era não-finita (inf/NaN) e
    /// usaram o fallback ortográfico tela→NDC (ver `resolve_transform`).
    pub transform_fallback: u64,
    /// Chamadas a `SetViewport` (slot 40) / `GetViewport` (slot 41).
    pub set_viewport: u64,
    pub get_viewport: u64,
}

/// Contexto de uma thread cooperativa.
/// Contexto de uma thread cooperativa do guest.
#[derive(Clone)]
pub struct ThreadCtx {
    pub handle: u32,
    /// Registradores salvos da thread.
    pub regs: emu_api::cpu::Registers,
    /// Estado: 0 = pronta, 1 = bloqueada, 2 = terminada.
    pub state: u8,
    /// Contador de suspensão (`SuspendThread`/`ResumeThread`): enquanto
    /// > 0 o escalonador não roda a thread (mesmo pronta). Suspender a
    /// si mesma só cede a vez se houver outra thread pronta; se todas
    /// estiverem suspensas, a atual continua (evita travar o emulador —
    /// no Windows real o processo travaria).
    pub suspend_count: u32,
    /// Base da pilha alocada (0 para a principal).
    pub stack_base: u32,
    /// Endereço sentinela de retorno (fim da thread).
    pub sentinel: u32,
    /// Se bloqueada, o handle do objeto que ela espera (0 = nenhum).
    pub wait_handle: u32,
    /// Deadline do wait com timeout (microssegundos do relógio virtual);
    /// 0 = sem deadline (espera infinita, ou bloqueio sem timeout).
    pub wait_deadline_micros: u64,
    /// Valor de `Machine::sched_switches` quando a thread bloqueou com
    /// deadline. A deadline só expira depois que as outras threads prontas
    /// rodaram (ver `deadline_may_expire`).
    pub wait_blocked_at_switch: u64,
    /// Valor de `Machine::sched_switches` quando a thread começou a rodar
    /// pela última vez (foi escalonada).
    pub last_ran_at_switch: u64,
    /// TEB (Thread Environment Block) desta thread (`fs_base`).
    pub teb: Address,
    /// TID único da thread (ACHADO-032; principal = 0x1238).
    pub tid: u32,
    /// Código de saída (`ExitThread`/`TerminateThread`/retorno).
    pub exit_code: Option<u32>,
    /// Prioridade Win32 (-15..=15); o escalonador pondera a fatia.
    pub priority: i32,
    /// Estado x87 próprio (ACHADO-020): salvo/restaurado no switch.
    /// A thread em execução usa `Machine::interp.fpu` como cópia viva.
    pub fpu: emu_cpu::x87::Fpu,
    /// Fila de mensagens própria (ACHADO-034). A principal usa
    /// `Machine::msg_queue` (compatibilidade com injeções internas);
    /// esta fila é a das workers.
    pub msg_queue: std::collections::VecDeque<(u32, u32, u32, u32)>,
    /// APCs pendentes `(rotina, arg)` (ACHADO-033).
    pub apc_queue: Vec<(u32, Vec<u32>)>,
    /// Acordada de wait alertável por APC: entregar ao ser escalonada.
    pub apc_pending_delivery: bool,
    /// Conjunto de handles do wait corrente (WFMO); `wait_handle`
    /// guarda o primeiro p/ compatibilidade com diagnósticos.
    pub wait_handles: Vec<u32>,
    /// Wait corrente é `bWaitAll`?
    pub wait_all: bool,
    /// Wait corrente é alertável (entrega APC)?
    pub wait_alertable: bool,
    /// Wait corrente também acorda por mensagem (MsgWait, máscara QS_*)?
    pub wait_msg_mask: Option<u32>,
    /// MsgWaitEx com `MWMO_INPUTAVAILABLE`: input já enfileirado
    /// acorda. Sem a flag, só input NOVO (postado depois do início
    /// do wait) acorda — ver `wait_msg_snapshot`.
    pub wait_msg_input_available: bool,
    /// Foto da fila no início de um MsgWaitEx sem
    /// `MWMO_INPUTAVAILABLE`: mensagem que já estava lá não acorda;
    /// só uma que não casa com a foto (input novo) satisfaz.
    pub wait_msg_snapshot: Vec<(u32, u32, u32, u32)>,
    /// Wait interno de handler (`GetOverlappedResult`): o wake não
    /// sobrescreve `eax` — o retorno do handler é o valor final.
    pub wait_preserve_eax: bool,
    /// `GetMessage` bloqueado: (msg_ptr, hwnd, min, max) p/ preencher
    /// a struct ao acordar.
    pub pending_get_msg: Option<(u32, u32, u32, u32)>,
    /// Endereço da CriticalSection em que está bloqueada, se houver.
    pub cs_wait: Option<u32>,
    /// Tamanho da pilha alocada (dwStackSize honrado).
    pub stack_size: u32,
}

/// Estado de uma `CRITICAL_SECTION` viva (ACHADO-033).
#[derive(Debug, Clone)]
pub struct CsState {
    /// TID da dona (`None` = livre).
    pub owner: Option<u32>,
    /// Contagem de recursão da dona.
    pub recursion: u32,
    /// Spin count (`InitializeCriticalSectionAndSpinCount`).
    pub spin_count: u32,
}

/// Timer de user32 (`SetTimer`): posta `WM_TIMER` na fila da dona.
#[derive(Debug, Clone)]
pub struct UserTimer {
    pub hwnd: u32,
    pub id: u32,
    pub elapse_ms: u32,
    pub func: u32,
    /// Handle da thread dona (0 = principal).
    pub owner_thread: u32,
    /// Próximo disparo (µs do relógio da máquina).
    pub next_deadline_micros: u64,
}

/// View viva de file mapping (ACHADO-036).
#[derive(Debug, Clone)]
pub struct FileView {
    pub addr: u32,
    pub mapping: u32,
    /// Handle de arquivo do VFS (0 = mapping anônimo).
    pub file_handle: u32,
    pub offset: u64,
    pub len: u32,
    /// A view propaga escrita ao backing? `false` p/ `FILE_MAP_READ`,
    /// `FILE_MAP_COPY` e mapping `PAGE_READONLY`/`PAGE_WRITECOPY`.
    pub writable: bool,
}

impl ThreadCtx {
    fn new(handle: u32, tid: u32, regs: emu_api::cpu::Registers, teb: Address) -> Self {
        Self {
            handle,
            regs,
            state: 0,
            suspend_count: 0,
            stack_base: 0,
            sentinel: 0,
            wait_handle: 0,
            wait_deadline_micros: 0,
            wait_blocked_at_switch: 0,
            last_ran_at_switch: 0,
            teb,
            tid,
            exit_code: None,
            priority: 0,
            fpu: emu_cpu::x87::Fpu::default(),
            msg_queue: std::collections::VecDeque::new(),
            apc_queue: Vec::new(),
            apc_pending_delivery: false,
            wait_handles: Vec::new(),
            wait_all: false,
            wait_alertable: false,
            wait_msg_mask: None,
            wait_msg_input_available: false,
            wait_msg_snapshot: Vec::new(),
            wait_preserve_eax: false,
            pending_get_msg: None,
            cs_wait: None,
            stack_size: 0,
        }
    }
}

/// Um objeto de sincronização com estado (semáforo/evento/mutex).
#[derive(Debug, Clone)]
pub struct SyncObject {
    pub handle: u32,
    pub kind: u8, // 0=semáforo, 1=evento, 2=mutex
    /// Contagem (semáforo) ou sinalizado (evento) ou dono (mutex).
    pub count: i32,
    /// Só para eventos: `true` = manual-reset (o sinal permanece até
    /// `ResetEvent`), `false` = auto-reset (o sinal é consumido por um
    /// único waiter — o padrão das notificações do DirectSound). Criado
    /// como `true` por `create_sync` (o comportamento histórico: o
    /// `CreateEventA` ignorava o `bManualReset`).
    pub manual_reset: bool,
    /// Teto do semáforo (`lMaximumCount`; ACHADO-033).
    pub max_count: i32,
    /// Mutex: TID da dona (`None` = livre).
    pub owner: Option<u32>,
    /// Mutex: contagem de recursão da dona.
    pub recursion: u32,
    /// Mutex abandonado pela morte da dona: o próximo waiter recebe
    /// `WAIT_ABANDONED` e vira dono.
    pub abandoned: bool,
}

/// Uma DLL do guest carregada no espaço do jogo.
pub struct GuestModule {
    /// Nome em minúsculas, sem caminho (ex.: `base_vf.dll`).
    pub name: String,
    pub base: Address,
    pub size_of_image: u32,
    /// Ponto de entrada (DllMain) absoluto no guest, 0 se não houver.
    pub entry_point: Address,
    /// Exportações: nome -> endereço absoluto no guest.
    pub exports: std::collections::HashMap<String, Address>,
}

/// `true` se `op2` (segundo byte após `0F`) é uma op SSE/MMX coberta por
/// `decode_sse()` em emu-cpu — usado só pelo detalhe SSE do histograma
/// `EMU_OPSTATS`. Faixas: moves 10–17, moves/cvt/comis 28–2F, FP 50–5F,
/// vetores inteiros 60–76, 7E/7F, fences 0F AE, cmp/shuf C2/C4/C5/C6,
/// vetores inteiros D1–F6 e F8–FE. Fora ficam EMMS (77), PREFETCH
/// (0D/18–1F), MASKMOVQ (F7) e o resto do mapa 0F.
fn is_sse_op2(op2: u8) -> bool {
    matches!(op2,
        0x10..=0x17 | 0x28..=0x2F | 0x50..=0x5F | 0x60..=0x76 | 0x7E | 0x7F
        | 0xAE | 0xC2 | 0xC4 | 0xC5 | 0xC6 | 0xD1..=0xF6 | 0xF8..=0xFE)
}

/// Janela de código entregue ao tradutor JIT (Fase 4, ACHADO-017:
/// blocos maiores). Default 128 bytes (era 64); `EMU_JIT_BLOCK_BYTES`
/// (16..=256) permite A/B sem recompilar. Lido uma vez.
fn jit_block_bytes() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| {
        std::env::var("EMU_JIT_BLOCK_BYTES")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .map(|n| n.clamp(16, 256))
            .unwrap_or(128)
    })
}

/// Lê a janela de código em `eip` tolerando borda de região mapeada:
/// tenta a janela inteira e reduz pela metade até caber (um bloco
/// perto do fim da página não pode cair no interpretador só porque
/// os 128 bytes cruzam p/ página não mapeada). Devolve quantos
/// bytes válidos há em `buf` (0 = nem 16 bytes legíveis).
fn read_code_window(mem: &emu_mem::GuestArena, eip: u32, buf: &mut [u8; 256]) -> usize {
    let mut n = jit_block_bytes();
    loop {
        if mem.read(eip, &mut buf[..n]).is_ok() {
            return n;
        }
        if n <= 16 {
            return 0;
        }
        n /= 2;
    }
}

impl Machine {
    /// Cria uma máquina com memória reservada e HLE mínimo registrado.

    /// Parseia `EMU_FAKE_KEYS` ("inicio:fim:dik,...", dik em hex ou decimal;
    /// intervalos em instruções do guest, [inicio, fim)).
    fn parse_fake_keys() -> Vec<(u64, u64, u8)> {
        let Ok(v) = std::env::var("EMU_FAKE_KEYS") else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for part in v.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let mut it = part.split(':');
            let (Some(a), Some(b), Some(c)) = (it.next(), it.next(), it.next()) else {
                continue;
            };
            let (Ok(a), Ok(b)) = (a.trim().parse::<u64>(), b.trim().parse::<u64>()) else {
                continue;
            };
            let c = c.trim();
            let dik = u8::from_str_radix(c.trim_start_matches("0x"), 16)
                .or_else(|_| c.parse::<u8>())
                .ok();
            if let Some(dik) = dik {
                if b > a {
                    out.push((a, b, dik));
                }
            }
        }
        out
    }

    /// DIK (scancode set 1) → (VK, caractere WM_CHAR) p/ teclas comuns
    /// de digitação/navegação. `ch=0` = sem WM_CHAR (só KEYDOWN/UP).
    pub fn dik_to_vk_char(dik: u8) -> Option<(u8, u8)> {
        Some(match dik {
            0x1C => (0x0D, b'\r'),
            0x01 => (0x1B, 0),
            0x39 => (0x20, b' '),
            0x0E => (0x08, 0x08),
            0x10 => (b'Q', b'q'),
            0x11 => (b'W', b'w'),
            0x12 => (b'E', b'e'),
            0x13 => (b'R', b'r'),
            0x14 => (b'T', b't'),
            0x15 => (b'Y', b'y'),
            0x16 => (b'U', b'u'),
            0x17 => (b'I', b'i'),
            0x18 => (b'O', b'o'),
            0x19 => (b'P', b'p'),
            0x1E => (b'A', b'a'),
            0x1F => (b'S', b's'),
            0x20 => (b'D', b'd'),
            0x21 => (b'F', b'f'),
            0x22 => (b'G', b'g'),
            0x23 => (b'H', b'h'),
            0x24 => (b'J', b'j'),
            0x25 => (b'K', b'k'),
            0x26 => (b'L', b'l'),
            0x2C => (b'Z', b'z'),
            0x2D => (b'X', b'x'),
            0x2E => (b'C', b'c'),
            0x2F => (b'V', b'v'),
            0x30 => (b'B', b'b'),
            0x31 => (b'N', b'n'),
            0x32 => (b'M', b'm'),
            0x02 => (b'1', b'1'),
            0x03 => (b'2', b'2'),
            0x04 => (b'3', b'3'),
            0x05 => (b'4', b'4'),
            0x06 => (b'5', b'5'),
            0x07 => (b'6', b'6'),
            0x08 => (b'7', b'7'),
            0x09 => (b'8', b'8'),
            0x0A => (b'9', b'9'),
            0x0B => (b'0', b'0'),
            0x48 => (0x26, 0), // ↑ VK_UP
            0x50 => (0x28, 0), // ↓ VK_DOWN
            0x4B => (0x25, 0), // ← VK_LEFT
            0x4D => (0x27, 0), // → VK_RIGHT
            // Setas DIK reais (set 2) — as que a ponte do gamepad e o
            // teclado virtual escrevem (`PAD_TO_KEY`: 0xC8/0xD0/0xCB/0xCD;
            // `nativeKey` manda DIK de verdade). Sem elas o teclado do
            // host nunca virava WM_KEYDOWN de seta.
            0xC8 => (0x26, 0), // DIK_UP → VK_UP
            0xD0 => (0x28, 0), // DIK_DOWN → VK_DOWN
            0xCB => (0x25, 0), // DIK_LEFT → VK_LEFT
            0xCD => (0x27, 0), // DIK_RIGHT → VK_RIGHT
            _ => return None,
        })
    }

    /// Aplica as teclas fake ativas agora (`instructions` dentro da
    /// janela) ao buffer de estado de teclado de 256 bytes do DirectInput.
    pub fn apply_fake_keys(&self, buf: &mut [u8]) {
        if self.fake_keys.is_empty() || buf.len() < 256 {
            return;
        }
        for &(a, b, dik) in &self.fake_keys {
            if self.instructions >= a && self.instructions < b {
                buf[dik as usize] = 0x80;
            }
        }
    }

    /// Poll do mouse real (host → guest): entrega o cursor do toque como
    /// mensagens de janela na fila do `PeekMessageA`/`GetMessageA`. É o
    /// caminho dos jogos que dirigem o menu por mouse (sb4.exe, Antz) —
    /// o WndProc guarda a posição do `WM_MOUSEMOVE` e o clique lê o
    /// `wParam`/`lParam`. Chamado do throttle de 65536 instruções junto
    /// com o poll do DirectInput buffered.
    ///
    /// Três fontes, na ordem:
    /// 1. Movimento: `mouse_pos()` mudou desde o último poll →
    ///    `WM_MOUSEMOVE` (`wParam` = MK_* dos botões/modificadores,
    ///    `lParam` = `(y<<16)|x` cliente).
    /// 2. Fila de bordas (`emu_input::drain_mouse_edges`): down/up de
    ///    botão e roda, NA ORDEM — um toque rápido (down+up entre dois
    ///    polls) não deixa rastro no estado, e sem a fila o clique
    ///    desapareceria. Duplo clique: dois `ButtonDown(0)` dentro de
    ///    500 ms (`GetDoubleClickTime` padrão) e de 2 px de distância
    ///    (`SM_CXDOUBLECLK`=4, retângulo centrado) → `WM_LBUTTONDBLCLK`
    ///    no lugar do segundo down (sequência real: DOWN, UP, DBLCLK, UP).
    /// 3. Limites: o cursor é preso ao retângulo de `ClipCursor` e aos
    ///    limites do display antes de qualquer entrega (o estado converge
    ///    aqui; o `emu-input` já prende aos limites da tela ao escrever).
    pub fn poll_mouse_messages(&mut self) {
        let (dw, dh) = self.display;
        emu_input::set_display_size(dw, dh);
        emu_input::sync_env_mouse_edges();
        // Clip (`ClipCursor` do guest) — o retângulo vive no user32 HLE.
        if let Some((l, t, r, b)) = emu_win32_ui::clip_rect() {
            if let Some((x, y)) = emu_input::mouse_pos() {
                let nx = x.clamp(l, r.saturating_sub(1).max(l));
                let ny = y.clamp(t, b.saturating_sub(1).max(t));
                if nx != x || ny != y {
                    emu_input::set_cursor_pos_guest(nx, ny);
                }
            }
        }
        let Some(hwnd) = (self.main_hwnd != 0).then_some(self.main_hwnd) else {
            emu_input::drain_mouse_edges(); // sem janela: não acumula
            return;
        };
        let trace = mouse_trace_enabled();
        // Movimento (estado): só quando a posição mudou desde o último
        // poll — múltiplos polls dentro do mesmo quadro não inundam a fila.
        if let Some((x, y)) = emu_input::mouse_pos() {
            if self.mouse_prev_pos != Some((x, y)) {
                self.mouse_prev_pos = Some((x, y));
                let wp = Self::mouse_mk_flags();
                let lp = (y as u32 & 0xFFFF) << 16 | (x as u32 & 0xFFFF);
                self.mouse_post(trace, 0x0200, wp, lp); // WM_MOUSEMOVE
            }
        }
        // Bordas (eventos): botões e roda, na ordem em que aconteceram.
        for edge in emu_input::drain_mouse_edges() {
            let pos = emu_input::mouse_pos().unwrap_or((0, 0));
            let (px, py) = pos;
            let lp = (py as u32 & 0xFFFF) << 16 | (px as u32 & 0xFFFF);
            match edge {
                MouseEdge::ButtonDown(i) => {
                    // Duplo clique só no botão esquerdo (e dentro da janela
                    // de tempo/área); o segundo down vira DBLCLK.
                    let (msg, wp) = match i {
                        0 => {
                            let tick = self.tick_count();
                            let dbl = match self.mouse_last_down {
                                Some((t0, x0, y0)) => {
                                    let dt = tick.wrapping_sub(t0);
                                    dt <= MOUSE_DBLCLICK_TIME_MS
                                        && (px - x0).abs() * 2 <= MOUSE_DBLCLICK_PX
                                        && (py - y0).abs() * 2 <= MOUSE_DBLCLICK_PX
                                }
                                None => false,
                            };
                            self.mouse_last_down = if dbl { None } else { Some((tick, px, py)) };
                            if dbl {
                                (0x0203, 0x0001) // WM_LBUTTONDBLCLK, MK_LBUTTON
                            } else {
                                (0x0201, 0x0001) // WM_LBUTTONDOWN
                            }
                        }
                        1 => (0x0204, 0x0002), // WM_RBUTTONDOWN, MK_RBUTTON
                        2 => (0x0207, 0x0010), // WM_MBUTTONDOWN, MK_MBUTTON
                        3 | 4 => (
                            0x020B,                                       // WM_XBUTTONDOWN
                            (if i == 3 { 0x0001 } else { 0x0002 }) << 16, // XBUTTON1/2
                        ),
                        _ => continue,
                    };
                    let wp = wp | Self::mouse_mk_flags();
                    self.mouse_post(trace, msg, wp, lp);
                }
                MouseEdge::ButtonUp(i) => {
                    let msg = match i {
                        0 => 0x0202,     // WM_LBUTTONUP
                        1 => 0x0205,     // WM_RBUTTONUP
                        2 => 0x0208,     // WM_MBUTTONUP
                        3 | 4 => 0x020C, // WM_XBUTTONUP
                        _ => continue,
                    };
                    let wp = if i >= 3 {
                        (if i == 3 { 0x0001 } else { 0x0002 }) << 16
                    } else {
                        0
                    };
                    self.mouse_post(trace, msg, wp, lp);
                }
                MouseEdge::Wheel(notches) => {
                    // WM_MOUSEWHEEL: delta em 120 (WHEEL_DELTA) nos bits
                    // altos do wParam, MK_* nos baixos; coords de TELA no
                    // lParam (diferente dos demais, que são cliente — no
                    // nosso HLE tela e cliente coincidem na janela cheia).
                    let delta = notches.wrapping_mul(emu_input::WHEEL_DELTA) as u32;
                    let wp = delta << 16 | Self::mouse_mk_flags();
                    self.mouse_post(trace, 0x020A, wp, lp);
                }
            }
        }
    }

    /// Posta uma mensagem de mouse na fila; com o rastreio
    /// (`EMU_MOUSE_TRACE`), loga o que o guest vai receber — é a prova
    /// nos logs do que o jogo leu, sem depender de telefone.
    fn mouse_post(&mut self, trace: bool, msg: u32, wp: u32, lp: u32) {
        if trace {
            eprintln!(
                "[mouse] insn={} msg={msg:#06x} wParam={wp:#010x} lParam={lp:#010x}",
                self.instructions
            );
        }
        let hwnd = self.main_hwnd;
        self.msg_queue.push_back((hwnd, msg, wp, lp));
    }

    /// Flags `MK_*` do `wParam` das mensagens de mouse: botões pressionados
    /// agora + Shift/Ctrl do teclado virtual (`MK_SHIFT`/`MK_CONTROL`).
    fn mouse_mk_flags() -> u32 {
        let mut wp = 0u32;
        if emu_input::mouse_button_pressed(0) {
            wp |= 0x0001; // MK_LBUTTON
        }
        if emu_input::mouse_button_pressed(1) {
            wp |= 0x0002; // MK_RBUTTON
        }
        if emu_input::mouse_button_pressed(2) {
            wp |= 0x0010; // MK_MBUTTON
        }
        if emu_input::mouse_button_pressed(3) {
            wp |= 0x0020; // MK_XBUTTON1
        }
        if emu_input::mouse_button_pressed(4) {
            wp |= 0x0040; // MK_XBUTTON2
        }
        if emu_input::key(0x2A) || emu_input::key(0x36) {
            wp |= 0x0004; // MK_SHIFT (DIK_LSHIFT/DIK_RSHIFT)
        }
        if emu_input::key(0x1D) || emu_input::key(0x9D) {
            wp |= 0x0008; // MK_CONTROL (DIK_LCONTROL/DIK_RCONTROL)
        }
        wp
    }

    pub fn new() -> EmuResult<Self> {
        // Áudio: instala o sink de `EMU_AUDIO_WAV` (WavFileSink) quando
        // pedido — idempotente e sem efeito sem a env/sem sink anterior
        // (no Android quem instala é o `nativeStart`, via AAudio).
        let _ = emu_audio::install_from_env();
        // Pacing (item 7.4): relógio de parede opcional no CLI/headless
        // para medir; no Android o JNI liga via `set_wallclock(true)`.
        let wallclock = std::env::var("EMU_WALLCLOCK").map_or(false, |v| v != "0");
        // Ritmo de Present desligado por padrão: com o relógio de
        // parede, jogo delta-time já fica em tempo real sem ele, e
        // segurar presents empurrou o Antz para um equilíbrio ruim de
        // substeps neste host (45,8 -> 10,5 FPS, guest/parede 1,00x nos
        // dois casos). `EMU_PRESENT_HZ=120` liga para jogo de passo
        // fixo por frame confirmado.
        let present_hz: u64 = std::env::var("EMU_PRESENT_HZ")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let clock_div: u64 = std::env::var("EMU_CLOCK_DIV")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|&d| d > 0)
            .unwrap_or(3);
        let antispiral_cap_env: Option<u64> = std::env::var("EMU_ANTISPIRAL_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .map(|ms| ms.saturating_mul(1000));
        let mut machine = Self {
            mem: GuestArena::reserve()?,
            regs: Registers::default(),
            hle: {
                let mut r = HleRegistry::new();
                r.add_module(emu_win32_core::module());
                r.add_module(emu_win32_core::kernel32_extra_module());
                r.add_module(emu_win32_core::advapi_module());
                r.add_module(emu_win32_core::msvcrt_module());
                r.add_module(emu_win32_ui::module());
                r.add_module(emu_win32_ui::gdi_module());
                r.add_module(d3d8_module());
                r.add_module(d3d8d_module());
                // D3DX8 (lote 6, round 3): as 7 funções de matemática pura
                // vivem em `crate::d3d8` (`d3dx8_module()`); o registro
                // esperou o TEMP-DIAG-MENU4 do Madagascar sair do lib.rs.
                r.add_module(crate::d3d8::d3dx8_module());
                r.add_module(dsound_module());
                r.add_module(ole32_module());
                r.add_module(msi_module());
                r.add_module(winmm_module());
                r.add_module(dinput_module());
                r.add_module(dinput8_module());
                r.add_module(opengl32_module());
                r.add_module(shell32_module());
                r.add_module(version_module());
                r.add_module(wsock32_module());
                r.add_module(oleaut32_module());
                r.add_module(comctl32_module());
                r.add_module(ddraw_module());
                r.add_module(crate::dmusic::dmusic_module());
                r
            },
            thunks: ThunkTable::new(),
            interp: Interpreter::new(),
            stdout: Vec::new(),
            exit_code: None,
            main_base: 0,
            echo_stdout: true,
            force_active: std::env::var("EMU_FORCE_ACTIVE").is_ok(),
            opstats_enabled: std::env::var("EMU_OPSTATS").is_ok(),
            seh_trace: std::env::var("EMU_SEH_TRACE").is_ok(),
            prof_enabled: std::env::var("EMU_PROF").is_ok(),
            prof_wall0: std::time::Instant::now(),
            prof_jit_ns: 0,
            dbg_iters: 0,
            dbg_thunk_hit: 0,
            dbg_watch_iters: 0,
            dbg_recent_writes: 0,
            dbg_timer_calls: 0,
            prof_loop_pre_ns: 0,
            prof_pre_sched_ns: 0,
            prof_pre_schedcall_ns: 0,
            prof_pre_thunk_ns: 0,
            prof_emit_resolve_ns: 0,
            prof_emit_enqueue_ns: 0,
            prof_draw_state_ns: 0,
            prof_draw_state_calls: 0,
            prof_post_ns_raw: 0,
            prof_post_samples: 0,
            prof_interp_glue_ns_raw: 0,
            prof_interp_glue_samples: 0,
            prof_interp_ns: 0,
            prof_hle_ns: 0,
            prof_hle_by_func: std::collections::HashMap::new(),
            thunk_cache_eip: 0,
            thunk_cache_val: None,
            teb_base: 0x7FFD_0000,
            handles: vec![
                (0xF000_0010, HandleTag::StdIn),
                (0xF000_0011, HandleTag::StdOut),
                (0xF000_0012, HandleTag::StdErr),
            ],
            next_handle: 0x100,
            last_error: 0,
            trace: false,
            hle_trace: false,
            trace_count: 0,
            heap_cursor: 0x2000_0000,
            heap_limit: 0x4000_0000,
            tls: Vec::new(),
            clock_micros: 0,
            wallclock,
            wall_paused_at: None,
            wall_anchor: if wallclock {
                Some((std::time::Instant::now(), 0))
            } else {
                None
            },
            run_wall_budget_ms: 0,
            present_interval_micros: if present_hz == 0 {
                0
            } else {
                1_000_000 / present_hz
            },
            present_next: None,
            present_work_ema_micros: 0,
            present_last_end: None,
            clock_div,
            antispiral_cap_env,
            antispiral_anchor_micros: None,
            antispiral_lag_micros: 0,
            antispiral_clamps: 0,
            module_path: "C:\\game\\game.exe".to_string(),
            loaded_libs: std::collections::HashMap::new(),
            fault_eip: 0,
            recent_eips: vec![(0, 0); 8192],
            recent_pos: 0,
            watch_addrs: Vec::new(),
            poke_at: Vec::new(),
            trap_entry: None,
            trap_start_insn: 0,
            pump: None,
            pump_last_insn: 0,
            trap_points: Vec::new(),
            eip_trace_window: None,
            eip_trace: Vec::new(),
            trap_hits: 0,
            trap_last_esp: 0,
            status_every: 0,
            diag_next_mark: 1_000_000,
            diag_last_hle: String::new(),
            state_hash_every: 0,
            state_hash_last: 0,
            state_hash_cache: std::collections::HashMap::new(),
            mem_dump_at: Vec::new(),
            mem_dump_eip: None,
            x87_dump_eip: Vec::new(),
            x87_dump_count: 0,
            drop_log: false,
            render_hints: std::collections::HashSet::new(),
            counters: RenderCounters::default(),
            op_stats: std::collections::HashMap::new(),
            eip_hist: std::collections::HashMap::new(),
            eip_sample_every: 0,
            ret_hist: std::collections::HashMap::new(),
            frame_hist: std::collections::HashMap::new(),
            present_ret_hist: std::collections::HashMap::new(),
            verify_jit: false,
            verify_noskip: false,
            verify_noskip_snap: false,
            verify_noskip_lite: false,
            verify_noskip_only_eip: None,
            verify_noskip_skip_eips: Vec::new(),
            verify_collect: false,
            verify_collected: 0,
            verify_snap_pages: Vec::new(),
            verify_snap_buf: Vec::new(),
            verify_post_buf: Vec::new(),
            verify_skipped: 0,
            verify_noskip_snaps: 0,
            verify_noskip_gap: 0,
            verify_lite_cmps: 0,
            cmd_line_ptr: 0,
            cmdline_args: String::new(),
            main_hwnd: 0,
            wndproc: 0,
            dialog_result: None,
            msg_queue: std::collections::VecDeque::new(),
            pending_activate_hwnd: None,
            pending_activate_done: false,
            fault_count: 0,
            display: (1024, 768),
            files: FileTable::new(),
            winmm: emu_api::hle::WinmmState::default(),
            dshow: crate::directshow::Timeline::default(),
            file_mappings: std::collections::HashMap::new(),
            file_views: Vec::new(),
            anon_mappings: std::collections::HashMap::new(),
            mapping_sizes: std::collections::HashMap::new(),
            mapping_protect: std::collections::HashMap::new(),
            closed_mappings: std::collections::HashSet::new(),
            closed_file_handles: std::collections::HashSet::new(),
            open_file_shares: Vec::new(),
            next_mapping: 0x6000_0000, // faixa própria: não colide com handles de arquivo
            registry: seed_registry(),
            registry_handles: Vec::new(),
            registry_keys: std::collections::HashSet::new(),
            registry_key_case: std::collections::HashMap::new(),
            registry_value_case: std::collections::HashMap::new(),
            registry_path: std::env::var("EMU_REGISTRY_FILE")
                .ok()
                .filter(|v| !v.is_empty())
                .map(std::path::PathBuf::from),
            next_reg_handle: 0x7000_0000, // fora da faixa HKEY predefinida
            alloc_sizes: std::collections::HashMap::new(),
            free_blocks: std::collections::BTreeMap::new(),
            guest_call_depth: 0,
            data_imports: std::collections::HashMap::new(),
            guest_modules: Vec::new(),
            loading_modules: std::collections::HashSet::new(),
            named_objects: Vec::new(),
            named_sync: std::collections::HashMap::new(),
            sync_objects: Vec::new(),
            thread_stack_cursor: 0x0100_0000,
            thread_teb_cursor: 0x7F00_0000,
            next_sync_handle: 0x0001_0000,
            load_depth: 0,
            com: crate::com::ComRegistry::new(),
            threads: Vec::new(),
            cur_thread: 0,
            thread_yield: false,
            sched_switches: 0,
            next_thread_handle: 0x1000,
            next_tid: 0x123C,
            critical_sections: std::collections::HashMap::new(),
            user_timers: Vec::new(),
            next_user_timer_id: 1,
            hwnd_owners: std::collections::HashMap::new(),
            anti_deadlock_wakes: 0,
            unhandled_filter: 0,
            seh_redispatch: (0, 0, 0),
            next_sleep_alertable: false,
            timers: Vec::new(),
            next_timer_id: 1,
            dsound_notify_last_poll: 0,
            audio_frames_pushed: 0,
            audio_pushes: 0,
            instructions: 0,
            guest_insn: 0,
            fake_keys: Self::parse_fake_keys(),
            mouse_prev_pos: None,
            real_keys_prev: [false; 256],
            last_keyboard_gen: u64::MAX,
            mouse_last_down: None,
            frames: 0,
            jit: None,
            gpu: None,
            render_target: None,
            last_clear: None,
            present_pending: false,
            d3d8_lockrect_buffer: 0,
            d3d8_lockrect_capacity: 0,
            d3d8_audio_buffer: 0,
            d3d8_audio_capacity: 0,
            stream_source: None,
            index_buffer: None,
            bound_textures: [None; 8],
            blend_enable: false,
            blend_src: emu_api::gpu::Blend::One,
            blend_dst: emu_api::gpu::Blend::Zero,
            tex_lock: None,
            current_fvf: 0,
            transform_world: MAT4_IDENTITY,
            transform_view: MAT4_IDENTITY,
            transform_projection: MAT4_IDENTITY,
            xform_cache_key: ([0; 16], [0; 16], [0; 16], 0, 0),
            xform_cache_val: MAT4_IDENTITY,
            xform_cache_valid: false,
            wv_cache_key: ([0; 16], [0; 16]),
            wv_cache_val: MAT4_IDENTITY,
            wv_cache_valid: false,
            transform_logged: [None; 3],
            transform_log_lines: 0,
            viewport: (0, 0, 1024, 768, 0.0, 1.0),
            viewport_explicit: false,
            up_vb_ring: [(None, 0); 4],
            up_vb_next: 0,
            up_ib_ring: [(None, 0); 2],
            up_ib_next: 0,
            savestate_gpu_ids: Vec::new(),
            upload_scratch: Vec::new(),
        };
        machine.init_registry();
        Ok(machine)
    }

    /// Informa se um nome de módulo é uma DLL do sistema (HLE) conhecida.
    pub fn is_hle_module(&self, dll: &str) -> bool {
        self.hle.resolve(dll, "\u{0}notfound").is_some()
            || self.hle.modules.iter().any(|m| {
                m.dll
                    .trim_end_matches(".dll")
                    .eq_ignore_ascii_case(dll.trim_end_matches(".dll"))
            })
    }

    /// Carrega uma DLL do guest (do diretório do jogo) no espaço do jogo.
    ///
    /// Resolve recursivamente os imports dela e registra as exportações.
    pub fn load_guest_dll(&mut self, win_name: &str) -> EmuResult<Address> {
        // Nome curto (basename): divide por '/' E '\\'. ATENÇÃO: no host
        // Linux, '\\' NÃO é separador de caminho — `Path::file_name` depois
        // de `replace('/', "\\")` devolvia o caminho INTEIRO ("dll\cinDLL_vf.dll")
        // como se fosse o nome, e `read_guest_dll_bytes` nunca achava a DLL.
        let short = win_name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(win_name)
            .to_string();
        let key = short.to_ascii_lowercase();
        if std::env::var("EMU_TRACE").is_ok() || std::env::var("EMU_DLL_TRACE").is_ok() {
            eprintln!("[dll] carregando {short} (depth {})", self.load_depth);
        }
        if let Some(m) = self.guest_modules.iter().find(|m| m.name == key) {
            return Ok(m.base);
        }
        // Proteção contra ciclos / profundidade excessiva de imports.
        if self.load_depth > 64 || self.loading_modules.contains(&key) {
            return Err(EmuError::Pe(format!(
                "ciclo/profundidade ao carregar {short}"
            )));
        }
        // Localiza o arquivo (na raiz do jogo ou em subpastas comuns).
        let bytes = self
            .read_guest_dll_bytes(&short)
            .ok_or_else(|| EmuError::Pe(format!("DLL do guest não encontrada: {win_name}")))?;
        let pe = emu_pe::parse(&bytes).map_err(|e| EmuError::Pe(e.to_string()))?;
        let loader = emu_pe::PeLoader::new();
        // Escolhe base livre (usa a preferida, senão uma alta).
        let base = if pe.has_relocations {
            self.pick_free_base(pe.size_of_image)
        } else {
            pe.image_base
        };
        let img = loader.map(&pe, base)?;
        let total = pe.size_of_image as usize;
        if std::env::var("EMU_TRACE").is_ok() || std::env::var("EMU_DLL_TRACE").is_ok() {
            eprintln!(
                "[dll] {short}: base={base:#x} size={total} exports={}",
                pe.exports.len()
            );
        }
        self.mem.map_region(
            base,
            total,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )?;
        let copy_len = img.data.len().min(total);
        self.mem.write(base, &img.data[..copy_len])?;
        // Exportações.
        let mut exports = std::collections::HashMap::new();
        for (name, rva) in &pe.exports {
            exports.insert(name.clone(), base.wrapping_add(*rva));
        }
        self.guest_modules.push(GuestModule {
            name: key.clone(),
            base,
            size_of_image: pe.size_of_image,
            entry_point: img.entry_point,
            exports,
        });
        // Resolve os imports da DLL (recursivo) ANTES de restringir permissões,
        // pois o patch escreve na IAT (que pode estar em seção só-leitura).
        self.loading_modules.insert(key.clone());
        self.load_depth += 1;
        let res = self.patch_imports(&pe, base);
        self.load_depth -= 1;
        self.loading_modules.remove(&key);
        res?;
        // Só agora aplica as permissões reais por seção.
        for (rva, size, perm) in &img.sections {
            let addr = base.wrapping_add(*rva);
            if *size > 0 {
                self.mem.map_region(addr, *size as usize, *perm)?;
            }
        }
        // Registra base -> nome para o GetProcAddress: sem isso,
        // `library_name(base)` devolvia None e o GetProcAddress caía no
        // default "kernel32.dll", criando um thunk inexistente
        // (o Batman morria com `kernel32.dll!DLG_SetDicoPathname`).
        // Aqui (e não só no LoadLibraryA) porque DLLs de import estático
        // também chegam por `load_guest_dll` e o jogo pode fazer
        // GetProcAddress com a base delas.
        self.loaded_libs.insert(base, key.clone());
        // Chama o DllMain (DLL_PROCESS_ATTACH) para o CRT da DLL rodar os
        // construtores estáticos (_initterm). Sem isso, objetos globais C++
        // ficam com a vtable zerada: o Batman falhava em
        // osr_opengl_vf.dll!0x234ed (`call *(%eax)`, eax=0) porque
        // `theTexManager` (TextureLib_vf.dll) nunca foi construído.
        // Só quando a máquina já está rodando (esp != 0); as DLLs do boot
        // têm o DllMain chamado em `start()`, depois que a pilha existe.
        if self.regs.esp != 0 {
            self.call_dllmain(base, img.entry_point);
        }
        Ok(base)
    }

    /// Chama `DllMain(hinst, DLL_PROCESS_ATTACH=1, NULL)` de uma DLL do guest.
    /// Ignora o resultado (o Windows falharia o load, mas aqui a leniência
    /// evita que um DllMain problemático trave o jogo inteiro).
    fn call_dllmain(&mut self, base: Address, entry: Address) {
        if entry == 0 {
            return;
        }
        if std::env::var("EMU_TRACE").is_ok() || std::env::var("EMU_DLL_TRACE").is_ok() {
            eprintln!("[dll] DllMain {base:#010x} entry={entry:#010x}");
        }
        if let Err(e) = self.call_guest(entry, &[base, 1, 0]) {
            if std::env::var("EMU_TRACE").is_ok() || std::env::var("EMU_DLL_TRACE").is_ok() {
                eprintln!("[dll] DllMain {base:#010x} falhou: {e}");
            }
        }
    }

    fn read_guest_dll_bytes(&mut self, short: &str) -> Option<Vec<u8>> {
        // Procura na raiz do jogo (o diretório do exe), em `dll/`, em
        // `Data/` e em `Data/dll/`/`Data/bin/`.
        //
        // ATENÇÃO: a raiz é o diretório do EXE (para o Batman,
        // `.../Data/`), não a raiz do jogo. As DLLs do jogo ficam em
        // `Data/` (direto) e em `Data/dll/` — e o jogo carrega as de
        // `dll/` com o caminho relativo (`LoadLibraryA("dll/cinDLL_vf.dll")`).
        // Antes só existia `root/Data/dll/` (= `Data/Data/dll/`, inexistente),
        // então `cinDLL_vf.dll` nunca era encontrada: o LoadLibraryA caía no
        // handle sintético e todo GetProcAddress dela virava thunk.
        //
        // Usa `FileTable::read_file_bytes_exe_dir` (não `std::fs` direto):
        // funciona tanto para raiz de diretório quanto para ISO montado, e
        // no ISO NÃO cai para a raiz do disco — a raiz traz redist de
        // sistema (`msvcrt.dll`, `dsetup.dll`) que o HLE já fornece e que
        // não pode ser carregada (a `msvcrt.dll` do disco importa
        // `GetCommandLineW`, que o HLE não implementa).
        for cand in [
            short.to_string(),
            format!("dll\\{short}"),
            format!("Data\\{short}"),
            format!("Data\\dll\\{short}"),
            format!("Data\\bin\\{short}"),
        ] {
            if let Some(b) = self.files.read_file_bytes_exe_dir(&cand) {
                return Some(b);
            }
        }
        None
    }

    /// Cria um objeto COM no guest com uma vtable de thunks.
    ///
    /// Devolve o ponteiro `this`. Cada método vira um thunk `com:<kind>:<i>`.
    pub fn create_com_object(
        &mut self,
        kind: &'static str,
        methods: &[&'static str],
        data: Vec<u32>,
    ) -> EmuResult<Address> {
        let n = methods.len();
        let vtable = self.guest_alloc((n as u32 + 1) * 4, 4);
        let this = self.guest_alloc(8, 8);
        if vtable == 0 || this == 0 {
            return Err(EmuError::Internal("sem memória para objeto COM".into()));
        }
        for (i, _m) in methods.iter().enumerate() {
            let key = format!("{kind}:{i}");
            let thunk = self.thunks.register("com", &key);
            self.mem.write_u32(vtable + i as u32 * 4, thunk)?;
        }
        self.mem.write_u32(vtable + n as u32 * 4, 0)?;
        self.mem.write_u32(this, vtable)?;
        let id = self.com.alloc_id();
        self.mem.write_u32(this + 4, id)?;
        self.com.register(crate::com::ComObject {
            id,
            kind,
            this,
            // Nasce em 1; AddRef incrementa, Release decrementa (ver o
            // intercept em d3d8.rs `dispatch`). O objeto NÃO é removido
            // do registro no Release — o refcount só decide se o recurso
            // conta como vivo para o `Reset` (`has_default_pool_resource`).
            refcount: 1,
            methods: methods.to_vec(),
            data,
        });
        Ok(this)
    }

    /// Endereço de uma exportação de uma DLL do guest (carrega se preciso).
    pub fn export_address(&mut self, dll: &str, func: &str) -> EmuResult<Address> {
        // (basename por '/' e '\\' — ver `load_guest_dll`.)
        let key = dll
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(dll)
            .to_ascii_lowercase();
        self.load_guest_dll(&key)?;
        let m = self
            .guest_modules
            .iter()
            .find(|m| m.name == key)
            .ok_or_else(|| EmuError::Pe(format!("módulo não carregado: {dll}")))?;
        m.exports
            .get(func)
            .copied()
            .ok_or_else(|| EmuError::Pe(format!("exportação ausente: {dll}!{func}")))
    }

    fn pick_free_base(&mut self, size: u32) -> Address {
        // Usa a faixa de DLLs (0x10000000+) e sobe até achar espaço livre.
        // ATENÇÃO: `is_mapped(base, size)` retorna true só se TODAS as páginas
        // da faixa estão mapeadas — NÃO serve para detectar sobreposição
        // parcial. Com ele, uma DLL grande (enginecore, 0x80000) fazia a
        // próxima DLL cair DENTRO dela: base_vf em 0x10050000 e
        // SNDDsoundDLL_VBR.dll em 0x10060000, ambas dentro do enginecore.
        // A última carregada sobrescrevia o código das outras, e o Batman
        // chamava 0x1006fed0 (um `ret` do Base_vf.dll) mas executava o
        // epílogo do SND (`mov eax,0x10000; mov esp,ebp; pop ebp; ret`),
        // que desenrolhava a pilha até o WinMain e saía com código 0x10000.
        // Por isso verifica página a página: basta UMA página mapeada para
        // haver sobreposição.
        let mut base = 0x1000_0000u32;
        let pages = ((size as usize) + 0xFFF) / 0x1000;
        loop {
            let mut overlap = false;
            for i in 0..pages {
                if self
                    .mem
                    .is_mapped(base.wrapping_add((i * 0x1000) as u32), 1)
                {
                    overlap = true;
                    break;
                }
            }
            if !overlap {
                return base;
            }
            base = base.wrapping_add((size + 0xFFFF) & !0xFFFF);
            if base >= 0x6000_0000 {
                return 0x6000_0000;
            }
        }
    }
    pub fn load_pe(&mut self, bytes: &[u8]) -> EmuResult<emu_pe::LoadedImage> {
        let pe = emu_pe::parse(bytes).map_err(|e| EmuError::Pe(e.to_string()))?;
        let loader = emu_pe::PeLoader::new();
        let base = if self.mem.is_mapped(pe.image_base, pe.size_of_image as usize) {
            loader.fallback_base
        } else {
            pe.image_base
        };
        let img = loader.map(&pe, base)?;

        // Mapeia tudo como leitura/escrita primeiro (para copiar e corrigir a
        // IAT), e aplica as permissões finais no fim.
        let total = pe.size_of_image as usize;
        self.mem.map_region(
            base,
            total,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )?;
        let copy_len = img.data.len().min(total);
        self.mem.write(base, &img.data[..copy_len])?;

        self.main_base = base;
        self.patch_imports(&pe, base)?;
        self.setup_static_tls(&pe, base);

        // Agora aplica as permissões reais por seção (exec/leitura).
        for (rva, size, perm) in &img.sections {
            let addr = base.wrapping_add(*rva);
            if *size > 0 {
                self.mem.map_region(addr, *size as usize, *perm)?;
            }
        }

        Ok(emu_pe::LoadedImage {
            base,
            entry_point: img.entry_point,
            size_of_image: pe.size_of_image,
            original_base: pe.image_base,
        })
    }

    /// TLS estático do PE principal (como o loader do Windows): copia
    /// o template para um bloco novo, grava o índice do slot no
    /// `AddressOfIndex` e registra o bloco no espaço TLS do HLE
    /// (slot 0; `TlsAlloc` dinâmicos vêm depois). O espelho para
    /// `[TEB+0x2C]` acontece no `start`/`alloc_thread_teb`. Sem isto,
    /// código que lê TLS direto de `fs:[2Ch]` (o runtime Delphi do
    /// instalador Inno do ATV) lia `[0+idx*4]` e faultava em 0x0.
    ///
    /// Callbacks TLS NÃO são chamados (gap conhecido): rodam antes do
    /// entry point com TEB/pilha ainda não montados aqui; o setup do
    /// ATV tem o array zerado. Se um PE tiver callbacks, logamos.
    fn setup_static_tls(&mut self, pe: &emu_pe::PeFile, base: Address) {
        let Some(tls) = pe.tls_dir else { return };
        let delta = base.wrapping_sub(pe.image_base);
        let adj = |va: u32| va.wrapping_add(delta);
        if tls.end_raw < tls.start_raw || tls.start_raw < pe.image_base {
            return;
        }
        let raw_len = tls.end_raw - tls.start_raw;
        let total = raw_len.saturating_add(tls.zero_fill).max(4);
        // Template já copiado para a imagem mapeada: lê dali.
        let src = adj(tls.start_raw);
        let mut template = vec![0u8; raw_len as usize];
        if raw_len > 0 && self.mem.read(src, &mut template).is_err() {
            eprintln!("[tls] template ilegível (VA {src:#010x}); TLS estático ignorado");
            return;
        }
        let block = self.guest_alloc(total, 8);
        if block == 0 {
            return;
        }
        if raw_len > 0 {
            let _ = self.mem.write(block, &template);
        }
        let idx = self.tls.len() as u32;
        self.tls.push(block);
        if tls.address_of_index >= pe.image_base {
            let _ = self.mem.write_u32(adj(tls.address_of_index), idx);
        }
        // Callbacks presentes? (só log — ver nota no doc acima)
        if tls.address_of_callbacks >= pe.image_base {
            let cb_addr = adj(tls.address_of_callbacks);
            if let Ok(first) = self.mem.read_u32(cb_addr) {
                if first != 0 {
                    eprintln!(
                        "[tls] callbacks TLS presentes (primeiro {first:#010x}) — NÃO chamados (gap)"
                    );
                }
            }
        }
    }

    /// Reescreve a IAT: imports de sistema → thunks HLE.
    fn patch_imports(&mut self, pe: &emu_pe::PeFile, base: Address) -> EmuResult<()> {
        let e_lfanew = self.mem.read_u32(base + 0x3c)? as usize;
        let _ = e_lfanew;
        // Percorre os descritores de importação no arquivo (offsets do arquivo).
        let imp_rva = read_u32(&pe.bytes, optional_dir(pe)? + 8)?;
        if imp_rva == 0 {
            return Ok(());
        }
        let mut off =
            pe.rva_to_offset(imp_rva)
                .ok_or_else(|| EmuError::Pe("import dir inválido".into()))? as usize;
        let mut desc_count = 0usize;
        loop {
            desc_count += 1;
            if desc_count > 4096 {
                break;
            }
            let oft = read_u32(&pe.bytes, off)?;
            let ft = read_u32(&pe.bytes, off + 16)?;
            let name_rva = read_u32(&pe.bytes, off + 12)?;
            if oft == 0 && ft == 0 && name_rva == 0 {
                break;
            }
            off += 20;
            let name_off = pe
                .rva_to_offset(name_rva)
                .ok_or_else(|| EmuError::Pe("nome de DLL inválido".into()))?
                as usize;
            let dll = read_cstr(&pe.bytes, name_off);
            let thunk_rva = if oft != 0 { oft } else { ft };
            let mut t =
                pe.rva_to_offset(thunk_rva)
                    .ok_or_else(|| EmuError::Pe("thunk inválido".into()))? as usize;
            // A IAT real (para escrita) é `ft`.
            if ft == 0 || ft >= pe.size_of_image {
                continue;
            }
            let mut iat_rva = ft;
            let mut thunk_count = 0usize;
            loop {
                thunk_count += 1;
                if thunk_count > 8192 || iat_rva >= pe.size_of_image {
                    break;
                }
                let val = read_u32(&pe.bytes, t).ok().unwrap_or(0);
                if val == 0 {
                    break;
                }
                let func = if val & 0x8000_0000 != 0 {
                    format!("ord#{}", val & 0xFFFF)
                } else {
                    let no = pe
                        .rva_to_offset(val)
                        .ok_or_else(|| EmuError::Pe("nome de import inválido".into()))?
                        as usize;
                    read_cstr(&pe.bytes, no + 2)
                };
                if self.thunks.lookup_by_name(&dll, &func).is_none() {
                    self.thunks.register(&dll, &func);
                }
                // Imports de dados (globais): o slot da IAT aponta para a
                // própria variável, não para um thunk de código.
                let data_key = format!("{}!{}", dll.to_ascii_lowercase(), func);
                let slot_value = if let Some(init) = crate::data_import(&dll, &func) {
                    let val = self.guest_alloc(4, 4);
                    self.mem.write_u32(val, init)?;
                    self.data_imports.insert(data_key, val);
                    val
                } else if self.hle.resolve(&dll, &func).is_some() {
                    // Função HLE.
                    self.thunks.register(&dll, &func)
                } else {
                    // DLL do guest: carrega e resolve a exportação.
                    match self.export_address(&dll, &func) {
                        Ok(addr) => addr,
                        Err(_) => self.thunks.register(&dll, &func),
                    }
                };
                let iat_addr = base.wrapping_add(iat_rva);
                if self.mem.is_mapped(iat_addr, 4) {
                    // Garante que a página da IAT seja gravável (pode ter sido
                    // deixada read-only por um mprotect anterior).
                    let page = iat_addr & !0xFFF;
                    let _ = self.mem.map_region(
                        page,
                        0x1000,
                        emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
                    );
                    self.mem.write_u32(iat_addr, slot_value)?;
                }
                t += 4;
                iat_rva += 4;
            }
        }
        Ok(())
    }

    /// Reserva uma pilha de thread numa região dedicada (0x0100_0000+).
    fn alloc_thread_stack_sized(&mut self, size: u32) -> Address {
        let stack = self.thread_stack_cursor;
        // Mapeia com folga acima do topo (o sentinela/arg ficam no topo exato).
        let _ = self.mem.map_region(
            stack,
            (size + 0x1000) as usize,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        );
        self.thread_stack_cursor = stack.wrapping_add(size + 0x2000);
        stack
    }

    /// Espelha um slot TLS no array do guest (`[TEB+0x2C]`, em
    /// `TEB+0x1000`): código que lê TLS direto de `fs:[2Ch]` (o
    /// `TlsGetValue` inline do Delphi) enxerga o mesmo valor que o
    /// `TlsSetValue` do HLE gravou. Sem isto ele lia `[0+idx*4]` e
    /// tomava fault de leitura em 0x0. Espelha no TEB principal e no
    /// `fs_base` corrente (threads do guest têm TEB próprio).
    fn tls_mirror(&mut self, index: u32, value: u32) {
        if index >= 1024 {
            return;
        }
        let off = 0x1000 + index * 4;
        let _ = self.mem.write_u32(self.teb_base + off, value);
        let fs_base = self.regs.fs_base;
        if fs_base != 0 && fs_base != self.teb_base {
            let _ = self.mem.write_u32(fs_base + off, value);
        }
    }

    /// Reserva um TEB (Thread Environment Block) próprio para uma thread.
    fn alloc_thread_teb(&mut self) -> Address {
        let teb = self.thread_teb_cursor;
        self.thread_teb_cursor = self.thread_teb_cursor.wrapping_add(0x2000);
        let _ = self.mem.map_region(
            teb,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        );
        // Cadeia SEH vazia (-1) e campos básicos.
        let _ = self.mem.write_u32(teb, 0xFFFF_FFFF);
        let _ = self.mem.write_u32(teb + 0x18, teb);
        let _ = self.mem.write_u32(teb + 0x24, 0x1238);
        // Array TLS em TEB+0x1000 (2ª página do mapeamento de 0x2000),
        // apontado por [TEB+0x2C] — código do guest lê os slots direto
        // daí (o Delphi faz `mov eax,[fs:2Ch]` + indexação).
        let _ = self.mem.write_u32(teb + 0x2C, teb + 0x1000);
        for (i, v) in self.tls.iter().enumerate().take(1024) {
            let _ = self.mem.write_u32(teb + 0x1000 + (i as u32) * 4, *v);
        }
        teb
    }

    /// Prepara a pilha e posiciona `eip` no ponto de entrada.
    pub fn start(&mut self, entry: Address, stack_top: Address) {
        self.regs = Registers::default();
        self.regs.esp = stack_top;
        self.regs.ebp = stack_top;
        self.regs.eip = entry;
        self.regs.cs = 0x1B;
        self.regs.fs = 0x3B;
        // TEB mínimo: o CRT do MSVC lê a cadeia SEH em fs:[0] já no `_start`.
        self.mem
            .map_region(
                self.teb_base,
                0x2000,
                emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
            )
            .ok();
        self.regs.fs_base = self.teb_base;
        let _ = self.mem.write_u32(self.teb_base, 0xFFFF_FFFF);
        let _ = self.mem.write_u32(self.teb_base + 0x04, stack_top);
        let _ = self
            .mem
            .write_u32(self.teb_base + 0x08, stack_top.wrapping_sub(0x1000));
        let _ = self.mem.write_u32(self.teb_base + 0x18, self.teb_base);
        // Array TLS na 2ª página do TEB ([TEB+0x2C]); `tls_set` espelha
        // os valores ali para leituras diretas `fs:[2Ch]` do guest.
        let _ = self
            .mem
            .write_u32(self.teb_base + 0x2C, self.teb_base + 0x1000);
        for (i, v) in self.tls.iter().enumerate().take(1024) {
            let _ = self
                .mem
                .write_u32(self.teb_base + 0x1000 + (i as u32) * 4, *v);
        }
        // Endereço de retorno sentinela: se o guest der `ret` no topo, encerra.
        self.mem
            .map_region(
                stack_top - 0x10000,
                0x10000,
                emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
            )
            .ok();
        let _ = self.mem.write_u32(stack_top, 0);
        // Linha de comando real em memória do guest.
        let cmd = if self.cmdline_args.is_empty() {
            format!("\"{}\"", self.module_path)
        } else {
            format!("\"{}\" {}", self.module_path, self.cmdline_args)
        };
        let bytes = cmd.as_bytes();
        let cmd_addr = self.heap_cursor;
        let page_start = cmd_addr & !0xFFF;
        let page_end = (cmd_addr + bytes.len() as u32 + 1 + 0xFFF) & !0xFFF;
        let _ = self.mem.map_region(
            page_start,
            (page_end - page_start) as usize,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        );
        let _ = self.mem.write(cmd_addr, bytes);
        let _ = self.mem.write(cmd_addr + bytes.len() as u32, &[0]);
        self.heap_cursor = page_end;
        self.cmd_line_ptr = cmd_addr;
        // Se `_acmdln` foi importado como dado, aponta para a linha de comando.
        if let Some(slot) = self
            .data_imports
            .get("msvcrt.dll!_acmdln")
            .or_else(|| self.data_imports.get("msvcrt!_acmdln"))
            .copied()
        {
            let _ = self.mem.write_u32(slot, cmd_addr);
        }
        // Registra a thread principal no escalonador.
        self.threads.clear();
        let mut main_thread = ThreadCtx::new(0, 0x1238, self.regs, self.teb_base);
        main_thread.sentinel = 0xDEAD_0000;
        main_thread.fpu = self.interp.fpu.clone();
        self.threads.push(main_thread);
        self.cur_thread = 0;
        self.thread_yield = false;
        // DllMain das DLLs do boot (DLL_PROCESS_ATTACH): as DLLs carregadas
        // antes de `start()` não tiveram o DllMain chamado em
        // `load_guest_dll` (esp == 0 na época). Sem isso, o enginecore nunca
        // roda o dispatcher que resolve as funções osr* (osrMTL*), e o
        // ponteiro 0x101d0c74 fica 0 -> `call *0x67cd0c74` pula para 0.
        // (A remoção anterior deste loop — fix25 — foi por suspeita de
        // corromper o CGameApplication; a corrupção era na verdade o
        // `call_guest` destruindo o `ebp` (fix27), já corrigido.)
        let boot_modules: Vec<(Address, Address)> = self
            .guest_modules
            .iter()
            .filter(|m| m.entry_point != 0)
            .map(|m| (m.base, m.entry_point))
            .collect();
        for (base, entry) in boot_modules {
            self.call_dllmain(base, entry);
        }
    }

    /// Handle sentinela de quem bloqueou via `Sleep`/`select` no modo
    /// parede: nenhum objeto de sincronização real o usa (handles reais
    /// sobem de 0x100 de 4 em 4; std handles são 0xF000_0010+), então
    /// nada o sinaliza — só a deadline acorda a thread.
    const SLEEP_WAIT_HANDLE: u32 = 0xF000_00F0;

    /// Liga/desliga o relógio de parede mantendo continuidade: ao ligar,
    /// ancora no `now_micros` atual; ao desligar, dobra o tempo real
    /// decorrido no relógio virtual. O guest nunca vê o tempo saltar.
    pub fn set_wallclock(&mut self, on: bool) {
        if on == self.wallclock {
            return;
        }
        let now = self.now_micros();
        // A dilatação reancora no próximo Present do novo modo; sem
        // isto um lag/âncora velhos prenderiam o relógio trocado.
        self.antispiral_anchor_micros = None;
        self.antispiral_lag_micros = 0;
        if on {
            self.wall_anchor = Some((std::time::Instant::now(), now));
            self.wallclock = true;
        } else {
            self.clock_micros = self.clock_micros.max(now);
            self.wall_anchor = None;
            self.wall_paused_at = None;
            self.wallclock = false;
            self.present_next = None;
            self.present_work_ema_micros = 0;
            self.present_last_end = None;
        }
    }

    /// O relógio está ancorado no relógio de parede?
    pub fn wallclock(&self) -> bool {
        self.wallclock
    }

    /// Arma o teto de parede de `run()` (0 desliga). Quem chama em
    /// fatias (JNI/Android) usa isto para pause/stop responderem em
    /// <1 s mesmo quando o guest dorme em loop; headless não arma e
    /// os controles determinísticos não mudam.
    pub fn set_run_wall_budget_ms(&mut self, ms: u64) {
        self.run_wall_budget_ms = ms;
    }

    /// Relógio bruto (sem a dilatação anti-espiral): parede ou
    /// determinístico por instrução.
    fn raw_now_micros(&self) -> u64 {
        // Pausado (drawer/background): o instante guest está
        // congelado. Sem isto o relógio seguia avançando durante a
        // pausa e um save feito no drawer gravava o tempo de pausa
        // (e um load pausado retomava o avanço) — o salto que a
        // rodada 2 da Fase 5 corrigiu. `+ lag` p/ `now_micros`
        // (raw − lag) devolver exatamente o instante congelado.
        if let Some(paused_at) = self.wall_paused_at {
            return paused_at.saturating_add(self.antispiral_lag_micros);
        }
        // Modo parede (Android/tempo-real): tempo real decorrido desde a
        // âncora. GetTickCount, timeGetTime e QueryPerformanceCounter
        // leem daqui, e o `rdtsc` já era de parede (3 GHz) — os quatro
        // ficam consistentes entre si, como no hardware real.
        if let Some((anchor, base)) = self.wall_anchor {
            return base + anchor.elapsed().as_micros() as u64;
        }
        // Modo determinístico (headless): o relógio virtual avança com as
        // instruções executadas (`instructions / clock_div` micros;
        // padrão /3). Isso destrava waits por timeout (`Sleep`,
        // `timeGetTime`) sem depender do relógio real.
        self.clock_micros.max(self.instructions / self.clock_div)
    }

    /// Teto anti-espiral efetivo (micros; 0 = desligado): env força,
    /// senão 100 ms no modo parede e desligado no determinístico
    /// (controles headless exatos não mudam sem opt-in). 100 ms é o
    /// clamp de delta usual (Unity `maximumDeltaTime`): ~6 passos de
    /// 60 Hz de dívida máxima por frame — o acumulador drena em
    /// poucos updates e o render volta, ao preço de câmera lenta
    /// proporcional ao atraso (nunca dívida crescente).
    fn antispiral_cap_micros(&self) -> u64 {
        match self.antispiral_cap_env {
            Some(cap) => cap,
            None if self.wallclock => 100_000,
            None => 0,
        }
    }

    /// Registra um Present para a política anti-espiral: o excesso de
    /// relógio além do teto vira lag perdoado e a âncora avança para
    /// o instante do guest neste frame. Chamado de todo Present
    /// (device e swapchain), em qualquer modo.
    pub fn note_present(&mut self) {
        let cap = self.antispiral_cap_micros();
        if cap == 0 {
            return;
        }
        let raw = self.raw_now_micros();
        let guest = self.now_micros();
        if raw.saturating_sub(self.antispiral_lag_micros) > guest {
            self.antispiral_clamps += 1;
        }
        self.antispiral_lag_micros = raw.saturating_sub(guest);
        self.antispiral_anchor_micros = Some(guest);
    }

    /// Ritma o Present no modo parede, só para quem apresenta mais
    /// rápido que o refresh: segura a apresentação até a próxima
    /// deadline do grid (padrão 120 Hz), sem rajada de catch-up se o
    /// frame atrasou. No modo determinístico é no-op — os contadores
    /// headless não mudam.
    ///
    /// O ritmo é adaptativo pela média móvel do trabalho entre
    /// presents: jogo de passo fixo apresentando acima do refresh
    /// (Bob Esponja a 146–174 FPS no vídeo) é segurado no refresh,
    /// como num Windows com vsync; jogo mais lento que o refresh
    /// nunca espera — segurar inflaria o delta que ele lê do relógio
    /// e ele faria mais substeps por frame (Antz medido: pace fixo
    /// derrubou 45,8 para 10,8 FPS neste host, mesmo insn/s; com o
    /// adaptativo ele fica nos 45,8, guest/parede = 1,00x).
    pub fn pace_present(&mut self) {
        if !self.wallclock || self.present_interval_micros == 0 {
            return;
        }
        let now = std::time::Instant::now();
        if let Some(last_end) = self.present_last_end {
            let work = (now.duration_since(last_end).as_micros() as u64).max(1);
            self.present_work_ema_micros = if self.present_work_ema_micros == 0 {
                work
            } else {
                (self.present_work_ema_micros * 7 + work) / 8
            };
        }
        let faster_than_refresh = self.present_work_ema_micros > 0
            && self.present_work_ema_micros < self.present_interval_micros;
        if !faster_than_refresh {
            // Mais lento que o refresh (ou ainda sem amostra): não
            // segurar; o grid reancora quando ele acelerar.
            self.present_next = None;
            self.present_last_end = Some(now);
            return;
        }
        let interval = std::time::Duration::from_micros(self.present_interval_micros);
        if let Some(next) = self.present_next {
            if now < next {
                std::thread::sleep(next - now);
            }
        }
        let after = std::time::Instant::now();
        self.present_next = Some(match self.present_next {
            Some(next) if next + interval > after => next + interval,
            _ => after + interval,
        });
        self.present_last_end = Some(after);
    }

    /// TID da thread corrente (0x1238 se ainda não há threads).
    fn cur_tid(&self) -> u32 {
        self.threads
            .get(self.cur_thread)
            .map(|t| t.tid)
            .unwrap_or(0x1238)
    }

    /// Salva regs + FPU x87 da thread corrente no seu `ThreadCtx`
    /// (ACHADO-020: a FPU é por thread, como no Windows).
    fn save_cur_ctx(&mut self) {
        if self.cur_thread < self.threads.len() {
            self.threads[self.cur_thread].regs = self.regs;
            self.threads[self.cur_thread].fpu = self.interp.fpu.clone();
        }
    }

    /// Troca para a thread `idx` (regs + FPU restaurados).
    fn switch_to(&mut self, idx: usize) {
        // Salva o contexto vivo da atual ANTES de trocar: é o único
        // momento em que ele precisa estar fresco nas threads[] (o
        // `schedule_threads` não salva mais por iteração — ver lá).
        // `idx == cur` é no-op: recarregar o salvo (potencialmente
        // defasado) por cima do vivo reverteria a execução.
        if idx == self.cur_thread {
            return;
        }
        self.save_cur_ctx();
        self.cur_thread = idx;
        self.regs = self.threads[idx].regs;
        self.interp.fpu = self.threads[idx].fpu.clone();
        self.sched_switches += 1;
        self.threads[idx].last_ran_at_switch = self.sched_switches;
    }

    /// Próxima thread pronta: round-robin entre prioridades iguais
    /// (comportamento histórico exato); com prioridades distintas a
    /// maior vence, com guarda anti-starvation (1 em cada 8 trocas é
    /// round-robin puro, então uma IDLE nunca morre de fome).
    fn pick_next_ready(&self) -> Option<usize> {
        let n = self.threads.len();
        let ready: Vec<usize> = (1..=n)
            .map(|step| (self.cur_thread + step) % n)
            .filter(|&idx| self.threads[idx].state == 0 && self.threads[idx].suspend_count == 0)
            .collect();
        let first = *ready.first()?;
        let max_prio = ready
            .iter()
            .map(|&idx| self.threads[idx].priority)
            .max()
            .unwrap_or(0);
        let min_prio = ready
            .iter()
            .map(|&idx| self.threads[idx].priority)
            .min()
            .unwrap_or(0);
        if max_prio == min_prio || self.sched_switches % 8 == 7 {
            return Some(first);
        }
        ready
            .into_iter()
            .find(|&idx| self.threads[idx].priority == max_prio)
    }

    /// Limpa o estado de espera de uma thread acordada.
    fn clear_wait(t: &mut ThreadCtx) {
        t.state = 0;
        t.wait_handle = 0;
        t.wait_handles.clear();
        t.wait_all = false;
        t.wait_alertable = false;
        t.wait_msg_mask = None;
        t.wait_msg_input_available = false;
        t.wait_msg_snapshot.clear();
        t.wait_preserve_eax = false;
        t.wait_deadline_micros = 0;
        t.cs_wait = None;
        t.pending_get_msg = None;
    }

    /// Acorda a thread `idx` com o resultado de wait `result` em eax
    /// (nos regs salvos; se ela é a corrente e única, nos vivos).
    fn wake_thread_with(&mut self, idx: usize, result: u32) {
        if idx >= self.threads.len() {
            return;
        }
        // Wait interno de handler (`GetOverlappedResult` bWait): o
        // retorno do handler já é o valor final em eax — o resultado
        // do wait (WAIT_OBJECT_0=0) NÃO pode sobrescrevê-lo, senão a
        // função devolve FALSE justamente no sucesso.
        let preserve = self.threads[idx].wait_preserve_eax;
        Self::clear_wait(&mut self.threads[idx]);
        if preserve {
            return;
        }
        self.threads[idx].regs.eax = result;
        if idx == self.cur_thread {
            // O contexto vivo é o dela: sem isto o save_cur_ctx do
            // próximo switch sobrescreveria o resultado com o preset.
            self.regs.eax = result;
        }
    }

    /// Adianta o relógio virtual até `deadline` (modo determinístico,
    /// ninguém pronta): o tempo ocioso não dilata — a âncora do
    /// anti-espiral acompanha para o teto não prender o wake.
    fn advance_clock_to(&mut self, deadline: u64) {
        self.clock_micros = self
            .clock_micros
            .max(deadline.saturating_add(self.antispiral_lag_micros));
        if let Some(anchor) = self.antispiral_anchor_micros {
            let cap = self.antispiral_cap_micros();
            if cap > 0 && deadline > anchor.saturating_add(cap) {
                self.antispiral_anchor_micros = Some(deadline.saturating_sub(cap));
            }
        }
    }

    /// Ninguém pronta, mas há `SetTimer` pendente e uma thread
    /// bloqueada esperando mensagem: o WM_TIMER é o próximo evento —
    /// adianta o relógio até o deadline do timer (determinístico) ou
    /// dorme o host (parede, teto de 250 ms) e dispara. Devolve
    /// `true` se alguma thread ficou pronta. Sem isto o MsgWait/
    /// GetMessage infinito caía no anti-deadlock (WAIT_FAILED) mesmo
    /// com um timer a caminho.
    fn fire_user_timer_to_wake(&mut self) -> bool {
        if self.user_timers.is_empty() {
            return false;
        }
        let msg_waiter = self.threads.iter().any(|t| {
            t.state == 1
                && (t.pending_get_msg.is_some()
                    || t.wait_msg_mask
                        .map(|mask| Self::msg_matches_qs(0x0113, mask))
                        .unwrap_or(false))
        });
        if !msg_waiter {
            return false;
        }
        let Some(deadline) = self
            .user_timers
            .iter()
            .map(|t| t.next_deadline_micros)
            .min()
        else {
            return false;
        };
        let now = self.now_micros();
        if deadline > now {
            if self.wallclock {
                std::thread::sleep(std::time::Duration::from_micros(
                    (deadline - now).min(250_000),
                ));
                if self.now_micros() < deadline {
                    return false; // teto de espera; anti-deadlock decide
                }
            } else {
                self.advance_clock_to(deadline);
            }
        }
        self.fire_user_timers();
        self.threads
            .iter()
            .any(|t| t.state == 0 && t.suspend_count == 0)
    }

    /// Escape do deadlock de CriticalSection SEM quebrar a exclusão:
    /// a thread corrente está bloqueada numa CS cuja dona não pode
    /// rodar (bloqueada/suspensa). Em vez de deixar a waiter entrar
    /// sem possuir (dois donos de fato), acorda/troca para a DONA —
    /// ela roda, dá Leave e a posse passa à waiter pelo caminho
    /// normal. Dona inexistente/morta: a posse transfere à waiter.
    /// Devolve `true` se tratou (o chamador não anti-deadlocka).
    fn cs_deadlock_escape(&mut self, cur: usize) -> bool {
        let Some(addr) = self.threads.get(cur).and_then(|t| t.cs_wait) else {
            return false;
        };
        let owner_tid = self.critical_sections.get(&addr).and_then(|cs| cs.owner);
        let Some(owner_tid) = owner_tid else {
            // CS livre mas waiter bloqueada: transfere a posse.
            self.cs_wake_next(addr);
            return self.threads[cur].state == 0;
        };
        let owner_idx = self.threads.iter().position(|t| t.tid == owner_tid);
        match owner_idx {
            Some(idx) if idx != cur && self.threads[idx].state == 1 => {
                // Dona bloqueada noutro wait: o escape honesto cai
                // nela (WAIT_FAILED no wait dela), não na waiter.
                self.anti_deadlock_wakes += 1;
                if self.threads[idx].pending_get_msg.is_some()
                    || self.threads[idx].cs_wait.is_some()
                    || self.threads[idx].wait_handle == Self::SLEEP_WAIT_HANDLE
                {
                    self.anti_deadlock_wake(idx);
                } else {
                    self.last_error = 6;
                    self.wake_thread_with(idx, 0xFFFF_FFFF);
                }
                if self.threads[idx].state == 0 {
                    self.switch_to(idx);
                    return true;
                }
                false
            }
            Some(idx) if idx != cur && self.threads[idx].state == 0 => {
                // Dona suspensa (pronta mas suspend_count > 0, senão
                // o pick_next_ready a teria escolhido): roda ela
                // mesmo suspensa até o Leave — exclusão preservada.
                self.switch_to(idx);
                true
            }
            _ => {
                // Dona morta/inexistente sem liberar: transfere.
                if let Some(cs) = self.critical_sections.get_mut(&addr) {
                    cs.owner = None;
                    cs.recursion = 0;
                }
                self.cs_wake_next(addr);
                self.threads[cur].state == 0
            }
        }
    }

    /// Alterna entre threads quando uma delas pede a vez (ou terminou).
    fn schedule_threads(&mut self) {
        // Caminho rápido (thread única, sem deadline, sem sentinela, sem
        // yield): nada a expirar nem salvar — o loop principal chama isto a
        // cada iteração e o `now_micros` (divisão u64) custava por despacho.
        if self.threads.len() <= 1 && !self.thread_yield {
            let idle = self.threads.first().map_or(true, |t| {
                t.state == 0
                    && t.wait_deadline_micros == 0
                    && (t.sentinel == 0 || self.regs.eip != t.sentinel)
            });
            if idle {
                return;
            }
        }
        // Wake por timeout finito: expira deadlines vencidas — mas só as
        // que já "cederam a vez" (ver `deadline_may_expire`). Roda aqui,
        // antes do early return de `thread_yield`, para o timeout expirar
        // perto da deadline (e não só no fim da fatia de 20k instruções).
        self.expire_due_deadlines();
        // Mensagens injetadas direto na fila (teclado/mouse/ativação)
        // também acordam GetMessage/MsgWait bloqueados.
        for idx in 0..self.threads.len() {
            if self.threads[idx].state == 1
                && (self.threads[idx].pending_get_msg.is_some()
                    || self.threads[idx].wait_msg_mask.is_some())
            {
                self.wake_msg_waiters(idx);
            }
        }
        // Modo parede: ninguém pronta mas há deadline futura — espera o
        // tempo real chegar nela dormindo o host (fatias com teto total
        // de 250 ms por chamada, para o pause responder), em vez de
        // acordar a thread à força antes da hora. Sem deadline (espera
        // infinita de verdade) não espera: o anti-deadlock abaixo segue
        // valendo, como no modo determinístico.
        if self.wallclock {
            let wait_start = std::time::Instant::now();
            loop {
                let any_ready = self
                    .threads
                    .iter()
                    .any(|t| t.state == 0 && t.suspend_count == 0);
                if any_ready {
                    break;
                }
                let now = self.now_micros();
                let wait_deadline = self
                    .threads
                    .iter()
                    .filter(|t| t.state == 1 && t.wait_deadline_micros > now)
                    .map(|t| t.wait_deadline_micros)
                    .min();
                // WM_TIMER pendente com waiter de mensagem também é
                // próximo evento (senão o timeout do MsgWait venceria
                // antes do timer que o acordaria).
                let timer_deadline = if self.threads.iter().any(|t| {
                    t.state == 1 && (t.pending_get_msg.is_some() || t.wait_msg_mask.is_some())
                }) {
                    self.user_timers
                        .iter()
                        .map(|t| t.next_deadline_micros)
                        .filter(|&d| d > now)
                        .min()
                } else {
                    None
                };
                let earliest = [wait_deadline, timer_deadline].into_iter().flatten().min();
                let Some(deadline) = earliest else { break };
                let budget_left =
                    250_000u64.saturating_sub(wait_start.elapsed().as_micros() as u64);
                if budget_left == 0 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_micros(
                    (deadline - now).min(budget_left),
                ));
                self.expire_due_deadlines();
                if !self.user_timers.is_empty() {
                    self.fire_user_timers();
                }
            }
        }
        // Salva o contexto da thread atual — só quando ele pode ser lido:
        // havendo mais de uma thread (troca de contexto/contextos de outras
        // threads) ou ao terminar (retorno ao sentinela). Com uma thread só,
        // copiar o `Registers` inteiro a cada iteração do loop principal era
        // custo puro (o estado vivo já está em `self.regs`).
        if self.cur_thread < self.threads.len() {
            // Se a thread atual retornou ao sentinela, marque como terminada.
            let sent = self.threads[self.cur_thread].sentinel;
            if sent != 0 && self.regs.eip == sent && self.cur_thread != 0 {
                self.save_cur_ctx();
                // Retorno normal da worker: exit code = eax (convenção
                // do ThreadProc), se ainda não houver um explícito.
                if self.threads[self.cur_thread].exit_code.is_none() {
                    self.threads[self.cur_thread].exit_code = Some(self.regs.eax);
                }
                let h = self.threads[self.cur_thread].handle;
                self.thread_terminated(h);
                // Força a troca imediata: sem isto o laço principal dá o
                // próximo passo na thread morta (eip = sentinela
                // 0xDEAD1000) e falha com `falha de memória em
                // 0xdead1000` — a thread só trocaria no fim da fatia de
                // 20k instruções, se o retorno caísse nela. O Bob Esponja
                // cria uma worker que retorna logo após o update por frame
                // começar a rodar e morria aí (9 frames).
                self.thread_yield = true;
            }
            // Sem save por iteração com >1 threads (deferido): o contexto
            // vivo só precisa estar em threads[cur] na TROCA de thread
            // (`switch_to` salva antes de trocar), na saída pelo
            // sentinela (acima), no savestate (`save_state` salva antes
            // de serializar) e nos dumps de status/fim de orçamento
            // (salvam antes de ler threads[cur]). Salvar a cada despacho
            // copiava Registers+Fpu (~300 B) por iteração à toa — sob
            // JIT são milhões de cópias p/ contextos que ninguém lê
            // até a próxima fatia.
        }
        if !self.thread_yield {
            return;
        }
        self.thread_yield = false;
        let n = self.threads.len();
        if n <= 1 {
            // Thread única bloqueada: ninguém pode satisfazer o wait —
            // exceto um WM_TIMER pendente (adianta o relógio e dispara)
            // ou uma CS de dona morta (posse transfere). Fora isso,
            // anti-deadlock honesto (ACHADO-033): acorda com
            // WAIT_FAILED (não o WAIT_OBJECT_0 falso de antes), exceto
            // Sleep/GetMessage/CS, que têm retorno próprio.
            if n == 1 && self.threads[0].state == 1 {
                if self.fire_user_timer_to_wake() {
                    return;
                }
                if self.cs_deadlock_escape(0) {
                    return;
                }
                self.anti_deadlock_wake(0);
            }
            return;
        }
        if let Some(idx) = self.pick_next_ready() {
            if idx != self.cur_thread || self.threads[idx].state == 0 {
                // Se a escolhida é a própria atual e ela está pronta,
                // continua nela sem custo de troca.
                if idx != self.cur_thread {
                    self.switch_to(idx);
                }
                return;
            }
        }
        // Ninguém pronta no momento. Se a atual ainda pode rodar, continua nela.
        if self.threads[self.cur_thread].state == 0 {
            return;
        }
        // Determinístico: ninguém pronta mas há deadline futura (Sleep
        // bloqueante) — adianta o relógio virtual até a mais cedo e
        // expira, em vez de acordar a atual antes da hora.
        if !self.wallclock {
            let now = self.now_micros();
            if let Some(deadline) = self
                .threads
                .iter()
                .filter(|t| t.state == 1 && t.wait_deadline_micros > now)
                .map(|t| t.wait_deadline_micros)
                .min()
            {
                self.advance_clock_to(deadline);
                self.expire_due_deadlines();
                if let Some(idx) = self.pick_next_ready() {
                    if idx != self.cur_thread {
                        self.switch_to(idx);
                    }
                    return;
                }
            }
        }
        // WM_TIMER pendente é o próximo evento: dispara antes de
        // declarar deadlock (MsgWait/GetMessage infinito + SetTimer).
        if self.fire_user_timer_to_wake() {
            if let Some(idx) = self.pick_next_ready() {
                if idx != self.cur_thread {
                    self.switch_to(idx);
                }
            }
            return;
        }
        let cur = self.cur_thread;
        // CS cuja dona não roda: acorda a dona, não a waiter
        // (exclusão preservada).
        if self.threads[cur].state == 1 && self.cs_deadlock_escape(cur) {
            return;
        }
        // Atual morta (ExitThread/TerminateThread em si mesma) com as
        // outras bloqueadas/suspensas: nunca executar a morta. Acorda
        // uma bloqueada (anti-deadlock nela) ou roda uma suspensa;
        // se todas morreram, o processo encerra.
        if self.threads[cur].state == 2 {
            if let Some(idx) = self.threads.iter().position(|t| t.state == 1) {
                if self.cs_deadlock_escape(idx) {
                    return;
                }
                self.anti_deadlock_wake(idx);
                self.switch_to(idx);
                return;
            }
            if let Some(idx) = self.threads.iter().position(|t| t.state == 0) {
                self.switch_to(idx);
                return;
            }
            if self.exit_code.is_none() {
                self.exit_code = Some(self.threads[cur].exit_code.unwrap_or(0));
            }
            return;
        }
        // A atual está bloqueada e ninguém a pode satisfazer agora:
        // anti-deadlock (ACHADO-033) — acorda com WAIT_FAILED +
        // telemetria, nunca com um WAIT_OBJECT_0 residual falso.
        self.anti_deadlock_wake(cur);
    }

    /// Anti-deadlock observável: acorda a thread bloqueada sem
    /// satisfazer o objeto, mas com retorno honesto por tipo de espera:
    /// wait de objeto → `WAIT_FAILED` (eax) + last_error; `GetMessage`
    /// → WM_NULL sintético (retorno 1, struct preenchida); CS → segue
    /// sem possuir (o Leave seguinte é ignorado); Sleep → segue.
    fn anti_deadlock_wake(&mut self, idx: usize) {
        if idx >= self.threads.len() || self.threads[idx].state != 1 {
            return;
        }
        self.anti_deadlock_wakes += 1;
        if std::env::var("EMU_TRACE").is_ok() {
            eprintln!(
                "[sched] anti-deadlock wake #{} thread={} wait={:#x} handles={:?}",
                self.anti_deadlock_wakes,
                self.threads[idx].tid,
                self.threads[idx].wait_handle,
                self.threads[idx].wait_handles
            );
        }
        if let Some((msg_ptr, _hwnd, _min, _max)) = self.threads[idx].pending_get_msg {
            let hwnd = self.main_hwnd;
            if msg_ptr != 0 {
                let _ = self.mem.write_u32(msg_ptr, hwnd);
                let _ = self.mem.write_u32(msg_ptr + 4, 0); // WM_NULL
                let _ = self.mem.write_u32(msg_ptr + 8, 0);
                let _ = self.mem.write_u32(msg_ptr + 12, 0);
                let _ = self.mem.write_u32(msg_ptr + 16, 0);
                let _ = self.mem.write_u32(msg_ptr + 20, 0);
                let _ = self.mem.write_u32(msg_ptr + 24, 0);
            }
            self.wake_thread_with(idx, 1);
            return;
        }
        let sleep_wait = self.threads[idx].wait_handle == Self::SLEEP_WAIT_HANDLE;
        if sleep_wait {
            Self::clear_wait(&mut self.threads[idx]);
            return;
        }
        if let Some(addr) = self.threads[idx].cs_wait {
            // Último recurso da CS: a waiter ASSUME a posse (o Leave
            // dela fecha a recursão e a exclusão segue íntegra daqui
            // em diante) — entrar sem possuir deixava dois donos.
            let tid = self.threads[idx].tid;
            let cs = self.critical_sections.entry(addr).or_insert(CsState {
                owner: None,
                recursion: 0,
                spin_count: 0,
            });
            cs.owner = Some(tid);
            cs.recursion = 1;
            Self::clear_wait(&mut self.threads[idx]);
            self.cs_sync_guest(addr);
            return;
        }
        self.last_error = 6; // ERROR_INVALID_HANDLE (wait insatisfazível)
        self.wake_thread_with(idx, 0xFFFF_FFFF); // WAIT_FAILED
    }

    /// Expira deadlines de waits com timeout finito já vencidas — mas só
    /// as que já "cederam a vez" (ver `deadline_may_expire`). A thread
    /// acordada volta com `eax = WAIT_TIMEOUT` (0x102) nos registradores
    /// salvos: é o valor de retorno do wait (o handler deixou o preset
    /// WAIT_FAILED; o timeout o sobrescreve).
    fn expire_due_deadlines(&mut self) {
        // Early-out sem relógio: ninguém bloqueado com deadline = nada
        // a expirar, e `now_micros` (divisões do relógio virtual/parede)
        // rodava a CADA despacho do loop principal à toa.
        if !self
            .threads
            .iter()
            .any(|t| t.state == 1 && t.wait_deadline_micros != 0)
        {
            return;
        }
        let now = self.now_micros();
        let mut wake: Vec<usize> = Vec::new();
        for (i, t) in self.threads.iter().enumerate() {
            if t.state == 1
                && t.wait_deadline_micros != 0
                && now >= t.wait_deadline_micros
                && self.deadline_may_expire(i)
            {
                wake.push(i);
            }
        }
        for i in wake {
            // Quem bloqueou via `Sleep`/`select` mantém o eax que o
            // handler preparou (Sleep é void, SleepEx já devolve 258,
            // select devolve 0): WAIT_TIMEOUT é só para waits.
            let sleep_wait = self.threads[i].wait_handle == Self::SLEEP_WAIT_HANDLE;
            if sleep_wait {
                Self::clear_wait(&mut self.threads[i]);
            } else {
                // Thread única: os regs vivos são `self.regs` — sem
                // isto o wait com timeout devolveria o preset mesmo
                // tendo esperado o tempo todo (vale nos dois modos;
                // o preset agora é WAIT_FAILED, não mais 0).
                // wake_thread_with grava nos regs vivos se ela é a
                // corrente (e respeita wait_preserve_eax).
                self.wake_thread_with(i, 0x102); // WAIT_TIMEOUT
            }
        }
    }

    /// Uma deadline vencida só expira depois que as outras threads prontas
    /// tiveram sua vez desde o bloqueio: toda thread pronta (state==0,
    /// suspend_count==0) precisa ter começado a rodar depois do bloqueio
    /// (`last_ran_at_switch > wait_blocked_at_switch`). Threads bloqueadas,
    /// suspensas ou terminadas não contam — elas não podem rodar agora (e,
    /// se todas as outras estiverem bloqueadas, a condição é vacuamente
    /// verdadeira: o timeout é a única saída do deadlock).
    /// Sem isso (o erro do fix58), o relógio virtual (`now_micros =
    /// instructions/3`) faz timeouts curtos expirarem dentro de uma única
    /// fatia da thread corrente, antes de a thread sinalizadora rodar — e
    /// o jogo prossegue com dados não inicializados (o Batman crashava no
    /// boot, frames=2). Com a regra, a sinalizadora sempre roda pelo menos
    /// uma fatia antes de qualquer timeout vencer: a ordem causal é
    /// preservada. O preço é um atraso de até um ciclo do round-robin no
    /// vencimento de timeouts curtíssimos.
    fn deadline_may_expire(&self, waiter: usize) -> bool {
        let blocked_at = self.threads[waiter].wait_blocked_at_switch;
        self.threads.iter().enumerate().all(|(i, t)| {
            i == waiter || t.state != 0 || t.suspend_count != 0 || t.last_ran_at_switch > blocked_at
        })
    }

    /// Dispara os timers multimídia vencidos (`timeSetEvent`).
    ///
    /// Chamado do loop principal (`run`), num limite de instrução (não
    /// dentro de um handler HLE): o callback roda via `call_guest` na
    /// thread atual — o equivalente cooperativo do Windows, onde o
    /// callback roda numa thread própria do sistema. O callback é curto
    /// (o SND do Batman só agenda áudio); se ele bloquear, o escalonador
    /// trata como qualquer outra espera. `TIME_ONESHOT` dispara 1× e é
    /// removido; `TIME_PERIODIC` reagenda a partir do instante do disparo.
    /// `TIME_CALLBACK_EVENT_SET/PULSE` sinaliza/pulsa o evento em vez de
    /// chamar uma função.
    fn fire_due_timers(&mut self) {
        if self.timers.is_empty() {
            return;
        }
        if self.prof_enabled {
            self.dbg_timer_calls += 1;
        }
        let now = self.now_micros();
        // Coleta os vencidos antes de chamar o guest (o callback pode
        // criar/cancelar timers).
        let mut due = Vec::new();
        let mut i = 0;
        while i < self.timers.len() {
            // Gate por frames (perfil de compatibilidade do Batman,
            // ACHADO-042): sem ele o relógio virtual dispara um timer
            // de 10 ms após ~30 mil instruções, no meio do SND init
            // (SND sem estado → NULL+3). Para os demais jogos o timer
            // dispara no prazo. Como `frames` só cresce, depois do
            // 1º disparo o gate nunca mais bloqueia.
            let frame_gate_ok = !compat_timer_frame_gate(&self.module_path)
                || self.frames >= self.timers[i].created_frame + TIMER_MIN_FRAMES_AFTER_CREATION;
            if self.timers[i].next_fire <= now && frame_gate_ok {
                let t = self.timers[i].clone();
                if t.periodic {
                    self.timers[i].next_fire = now + t.delay_ms as u64 * 1000;
                    i += 1;
                } else {
                    self.timers.remove(i);
                }
                due.push(t);
            } else {
                i += 1;
            }
        }
        for t in due {
            match t.kind {
                TimerKind::Function => {
                    // TimeProc(uTimerID, uMsg=0, dwUser, dw1=0, dw2=0).
                    let _ = self.call_guest(t.callback, &[t.id, 0, t.user, 0, 0]);
                }
                TimerKind::EventSet => {
                    let _ = self.release_sync(t.callback, 1);
                }
                TimerKind::EventPulse => {
                    let _ = self.release_sync(t.callback, 1);
                    let _ = self.reset_sync(t.callback);
                }
            }
        }
    }

    /// Liga/desliga o JIT x86→AArch64. Faz a sondagem do dispositivo; se não
    /// for possível executar memória gerada, o JIT fica desligado (interpretador).
    /// Status do Present com superfície (ver `GpuBackend::present_status`):
    /// contadores de presents ok/erros por estágio e o último erro. `None`
    /// sem GPU ou sem superfície. O JNI lê isto a cada fatia e expõe ao
    /// app (`nativePresentStatus`) — é o diagnóstico da tela branca no
    /// celular quando o Vulkan inicializa mas nada aparece.
    pub fn gpu_present_status(&self) -> Option<String> {
        self.gpu.as_ref()?.present_status()
    }

    pub fn enable_jit(&mut self, on: bool) {
        if on {
            let mut jit = emu_cpu_jit::Jit::new();
            jit.enable(true);
            if jit.is_enabled() {
                // O JIT acessa memória do guest diretamente (operandos de 32
                // bits). Um ponteiro inválido deve voltar ao interpretador em
                // vez de derrubar o processo — instala o handler de SIGSEGV.
                emu_cpu_jit::Jit::install_fault_handler();
                // O resolvedor de encadeamento valida a época da página do
                // bloco-alvo direto na tabela do `GuestArena` (auto-patch).
                // Só existe em aarch64 (o JIT é um stub nas outras).
                #[cfg(target_arch = "aarch64")]
                {
                    let (table, len) = self.mem.write_epoch_table();
                    jit.set_epoch_table(table, len);
                    // Diagnóstico A/B: `EMU_NO_CHAIN=1` desliga o
                    // encadeamento (o resolvedor recusa todos os elos) para
                    // medir a linha de base de despachos sem rebuild.
                    if std::env::var("EMU_NO_CHAIN").is_ok() {
                        jit.set_chaining(false);
                    }
                    // Contagem dinâmica de acessos à memória (`EMU_MEMCNT`,
                    // diagnóstico perf3): custo zero sem a env.
                    if std::env::var("EMU_MEMCNT").is_ok() {
                        jit.set_memcnt(true);
                    }
                    // Histograma de execuções por bloco (`EMU_BLOCKHIST`,
                    // diagnóstico perf4 icache): custo zero sem a env.
                    if std::env::var("EMU_BLOCKHIST").is_ok() {
                        jit.set_blockhist(true);
                    }
                }
                self.jit = Some(Box::new(jit));
            } else {
                self.jit = None;
            }
        } else {
            self.jit = None;
        }
    }

    /// Redimensiona a tela virtual e o backend gráfico (janela X11).
    pub fn resize_display(&mut self, width: u32, height: u32) -> EmuResult<()> {
        if width > 0 && height > 0 {
            self.display = (width, height);
            // O backend gráfico nasce com o display default (1024x768);
            // sem isto, um back buffer maior (Antz Video=6, 1280x1024)
            // renderiza num alvo 1024x768 e o readback/screenshot sai com
            // o pitch errado (logo repetido, copyright "sumido").
            if let Some(gpu) = self.gpu.as_mut() {
                let _ = gpu.resize(emu_api::gpu::Extent2D { width, height });
            }
        }
        Ok(())
    }

    /// Executa até o guest encerrar ou estourar o orçamento de instruções.
    ///
    /// Faz **time-slicing cooperativo**: troca de thread a cada
    /// [`THREAD_SLICE`] instruções, simulando a concorrência do Windows (o jogo
    /// cria threads que não cede a vez explicitamente via `Wait`/`Sleep`).
    ///
    /// O contexto vivo da thread corrente é salvo em `threads[cur]`
    /// ANTES de retornar (Exit/Continue/Raise/erro): o save do
    /// escalonador é deferido p/ a troca de thread (`switch_to`), mas
    /// consumidores externos (testes, `print_status`, savestate, CLI)
    /// leem `threads[i].regs/fpu` depois de `run()` voltar e precisam
    /// vê-los frescos.
    pub fn run(&mut self, budget: u64) -> EmuResult<StepResult> {
        let r = self.run_inner(budget);
        self.save_cur_ctx();
        r
    }

    fn run_inner(&mut self, budget: u64) -> EmuResult<StepResult> {
        let mut executed = 0u64;
        // Teto de parede da fatia (JNI): devolve Continue ao vencer,
        // mesmo com orçamento de instruções sobrando. Checado a CADA
        // iteração quando armado — raciocínio ciente de JIT: uma
        // iteração de despacho não é uma instrução, é uma cadeia JIT
        // inteira (ou um thunk HLE). Num loop guest Sleep(100)+poll
        // cada iteração pode conter um Sleep de 100 ms de parede;
        // checar a cada N iterações deixaria passar ~N sleeps entre
        // checagens (N=64 ≈ 2 s medidos pelo crítico — pause/stop
        // mortos). Por iteração, o excesso além do teto é no máximo
        // UMA iteração: teto de 250 ms + um Sleep(100) ≈ 350 ms,
        // sempre <1 s. Custo: 1 Instant::now() por iteração de
        // despacho só quando armado (Android/JNI; headless não arma
        // e não paga nada) — sob JIT a cadeia amortiza, e é o preço
        // de pause/stop responderem.
        let wall_deadline = if self.run_wall_budget_ms > 0 {
            Some(
                std::time::Instant::now()
                    + std::time::Duration::from_millis(self.run_wall_budget_ms),
            )
        } else {
            None
        };
        // Fatia do escalonador em INSTRUÇÕES guest executadas (não
        // iterações de despacho — sob JIT uma iteração é uma cadeia
        // inteira; ACHADO-020 THR-2).
        let mut slice_start = 0u64;
        let mut last_status = 0u64;
        let mut last_di_poll = 0u64;
        let mut last_mouse_poll = 0u64;
        let mut fake_prev: Vec<u8> = Vec::new();
        while executed < budget {
            // Dreno das instruções executadas dentro de `call_guest` (F8):
            // sem isto o orçamento nunca via as instruções de chamadas
            // longas ao guest e o run parecia travado para sempre.
            if self.guest_insn != 0 {
                executed += self.guest_insn;
                self.guest_insn = 0;
            }
            if self.prof_enabled {
                self.dbg_iters += 1;
            }
            let seg_t0 = if self.prof_enabled && (self.dbg_iters & 1023) == 0 {
                Some(std::time::Instant::now())
            } else {
                None
            };
            if let Some(code) = self.exit_code {
                return Ok(StepResult::Exit(code));
            }
            if let Some(deadline) = wall_deadline {
                if std::time::Instant::now() >= deadline {
                    return Ok(StepResult::Continue);
                }
            }
            if self.status_every != 0 && executed - last_status >= self.status_every {
                last_status = executed;
                self.print_status(executed);
            }
            // Marca diagnóstica a cada 1M instruções (até 400M): EIP de
            // despacho + último marco HLE. Se o guest travar dentro de
            // uma cadeia JIT ou de um handler, a última marca é o
            // ponto mais próximo do hang que o log exportado mostra.
            if self.instructions >= self.diag_next_mark && self.diag_next_mark <= 400_000_000 {
                emu_api::diag::diag_log_limited(
                    "insn_mark",
                    400,
                    format!(
                        "mark insn={} frames={} eip={:#010x} esp={:#010x} last_hle={}",
                        self.instructions,
                        self.frames,
                        self.regs.eip,
                        self.regs.esp,
                        self.diag_last_hle
                    ),
                );
                self.diag_next_mark = (self.instructions / 1_000_000 + 1) * 1_000_000;
            }
            // Hash de estado (`EMU_STATE_HASH=N`, rodada 4): amostra a
            // memória do guest a cada N instruções para bisseção do
            // resíduo de draws (divergência só-de-memória). Usa
            // `self.instructions` (total), não `executed` (que zera a
            // cada fatia no modo com janela).
            if self.state_hash_every != 0
                && self.instructions - self.state_hash_last >= self.state_hash_every
            {
                self.state_hash_last = self.instructions;
                self.log_state_hash();
            }
            // Dump de memória pontual (`EMU_MEM_DUMP_AT`): dispara cada
            // pedido uma só vez, na primeira iteração em que o contador
            // atinge `at`. (Se o orçamento acabar antes — `executed`
            // conta os thunks HLE, `instructions` não — o dump final em
            // `main.rs` cobre o resto.)
            // Rodada 5: disparo por cabeça ordenada (o parse ordena por
            // `at`): o `drain(..).partition(..)` anterior custava O(n) por
            // iteração — com 1042 pedidos, o interpretador (1 iteração por
            // instrução) ficava ~11× mais lento. Agora é O(1) por iteração.
            while let Some(&(at, _, _)) = self.mem_dump_at.first() {
                if self.instructions < at {
                    break;
                }
                let (_, addr, len) = self.mem_dump_at.remove(0);
                self.dump_mem(addr, len);
            }
            // Poke de diagnóstico com atraso (`EMU_POKE_AT=<insn>:<addr>:<valor>`):
            // escreve um u32 no guest quando o contador de instruções atinge
            // `insn` (uma vez por entrada). O contador é o desta chamada a
            // run() — no modo headless é uma única chamada com o orçamento
            // total, então `insn` é o total desde o início do processo.
            if !self.poke_at.is_empty() {
                let (due, later): (Vec<_>, Vec<_>) = self
                    .poke_at
                    .drain(..)
                    .partition(|(at, _, _)| *at <= executed);
                self.poke_at = later;
                for (_, addr, val) in due {
                    if self.mem.write_u32(addr, val).is_ok() {
                        eprintln!("POKE_AT insn={executed}: [{addr:#010x}] = {val:#010x}");
                    }
                }
            }
            // Pump de eventos injetado (`EMU_PUMP=addr:arg1:arg2:every:start`): chama
            // uma rotina guest periodicamente a partir de `start`. O Madagascar
            // bombeia seus eventos de load via mensagens do Windows que o HLE
            // não entrega; injetar o pump do engine do host destrava o drain.
            let pump_due = match &self.pump {
                Some((_, _, every, start)) => {
                    self.instructions >= *start
                        && self.pump_last_insn.saturating_add(*every) <= self.instructions
                }
                None => false,
            };
            if pump_due {
                if let Some((addr, args, every, start)) = self.pump.take() {
                    self.pump_last_insn = self.instructions;
                    let mut keep_every = every;
                    match self.call_guest(addr, &args) {
                        Ok(r) => {
                            if r != 0 {
                                eprintln!("[pump] insn={} {addr:#x} -> {r:#x}", self.instructions);
                            }
                        }
                        Err(e) => {
                            eprintln!("[pump] falhou em insn={}: {e}", self.instructions);
                            keep_every = 0; // não repete um pump que quebrou
                        }
                    }
                    if keep_every != 0 {
                        self.pump = Some((addr, args, keep_every, start));
                    }
                }
            }
            // Time-slicing: cede a vez ao fim de cada fatia de
            // instruções, ponderada pela prioridade da thread corrente
            // (ACHADO-032: TIME_CRITICAL roda fatia maior, IDLE menor).
            if self.threads.len() > 1 {
                let prio = self
                    .threads
                    .get(self.cur_thread)
                    .map(|t| t.priority)
                    .unwrap_or(0);
                let quantum = ((THREAD_SLICE as i64 * (20 + prio as i64)) / 20).max(1_000) as u64;
                if executed.saturating_sub(slice_start) >= quantum {
                    slice_start = executed;
                    self.thread_yield = true;
                }
            }
            self.schedule_threads();
            // APC entregue ao acordar de wait alertável: roda na
            // thread dona, num limite de instrução (ACHADO-033).
            if self
                .threads
                .get(self.cur_thread)
                .map(|t| t.apc_pending_delivery)
                .unwrap_or(false)
            {
                self.threads[self.cur_thread].apc_pending_delivery = false;
                self.deliver_apcs_now();
            }
            // Timers de user32 vencidos: posta WM_TIMER (coalesced)
            // na fila da thread dona (ACHADO-034).
            if !self.user_timers.is_empty() {
                self.fire_user_timers();
            }
            if let Some(t0) = seg_t0 {
                self.prof_pre_schedcall_ns += t0.elapsed().as_nanos() as u64 * 1024;
            }
            // Timers multimídia vencidos (`timeSetEvent`): o callback roda
            // aqui, num limite de instrução (não dentro de um handler HLE).
            // Só depois do 1º frame: o SND do Batman agenda o timer
            // durante o init e o callback falha se disparar antes do jogo
            // estar pronto (o relógio virtual faz o init durar segundos
            // virtuais, então o timer dispara no meio do init, com o SND
            // ainda sem estado — NULL+3 em 0x100aff6d). Depois do 1º frame
            // o SND já inicializou e o callback é seguro.
            if self.frames > 0 {
                if !self.timers.is_empty() {
                    self.fire_due_timers();
                }
                // Notificações do DirectSound (`IDirectSoundNotify8`):
                // dispara os eventos cujos offsets o cursor virtual de
                // reprodução cruzou. Mesmo gate dos timers (só depois do
                // 1º frame): o disparo só sinaliza eventos, não roda
                // código do guest, mas evita acordar threads no meio do
                // init, quando o relógio virtual já andou segundos.
                // Sem notificações armadas o custo é um teste de throttle.
                // O poll já tem throttle interno por tempo virtual; chamar
                // a cada 1024 instruções basta (o `now_micros` tem divisão).
                if self.instructions & 0x3FF == 0 {
                    crate::d3d8::dsound_poll_notifications(self);
                    // waveOut/MCI (ACHADO-054): conclui WAVEHDRs vencidos
                    // e fecha plays MCI que chegaram ao fim.
                    if !self.winmm.wave.is_empty() || !self.winmm.mci.is_empty() {
                        crate::winmm_audio::poll(self);
                    }
                }
                // Poll do DirectInput buffered: coleta eventos e sinaliza
                // o `SetEventNotification` das threads de input adormecidas
                // (o Batman digita o nome do perfil por essa via). Throttle
                // bem mais folgado que o do DSound: montar o estado vivo é
                // mais caro, e pulsos de tecla (fake/app) duram muito mais.
                // Aproveita o throttle p/ postar WM_KEYDOWN/WM_CHAR/WM_KEYUP
                // dos fake keys: telas de digitação de nome (Batman) leem
                // WM_CHAR da fila, não o estado DI.
                if executed.wrapping_sub(last_di_poll) >= 65536 {
                    last_di_poll = executed;
                    crate::d3d8::di_poll_buffered_devices(self);
                    if !self.fake_keys.is_empty() {
                        let now = self.instructions;
                        let active: Vec<u8> = self
                            .fake_keys
                            .iter()
                            .filter(|&&(a, b, _)| now >= a && now < b)
                            .map(|&(_, _, d)| d)
                            .collect();
                        if active != fake_prev {
                            let hwnd = self.main_hwnd();
                            if hwnd != 0 {
                                for &dik in &active {
                                    if !fake_prev.contains(&dik) {
                                        if let Some((vk, ch)) = Self::dik_to_vk_char(dik) {
                                            // lParam: repeat=1, scan code (DIK) nos bits 16-23.
                                            let lp = 1 | ((dik as u32) << 16);
                                            self.msg_queue
                                        .push_back((hwnd, 0x0100, vk as u32, lp));
                                            if ch != 0 {
                                                self.msg_queue
                                                    .push_back((hwnd, 0x0102, ch as u32, lp));
                                            }
                                        }
                                    }
                                }
                                for &dik in &fake_prev {
                                    if !active.contains(&dik) {
                                        if let Some((vk, _)) = Self::dik_to_vk_char(dik) {
                                            let lp = 1 | ((dik as u32) << 16) | 0xC000_0000;
                                            self.msg_queue.push_back((hwnd, 0x0101, vk as u32, lp));
                                        }
                                    }
                                }
                            }
                            fake_prev = active;
                        }
                    }
                }
            }
            // Teclado REAL (host → guest): o estado de 256 B do
            // `emu-input` (teclado virtual `nativeKey` + ponte do
            // gamepad no modo KeyboardMouse) vira WM_KEYDOWN/WM_CHAR/
            // WM_KEYUP na fila — mesmo formato das fake keys. Antes
            // disso o teclado do host só chegava por DirectInput;
            // jogos que leem por Win32 (GetKeyState/GetAsyncKeyState
            // ou a fila de mensagens, ex. Madagascar) não viam o
            // input virtual NUNCA. O diff é contra o último estado
            // postado: só transição posta, então a fila não inunda
            // com o jogo lendo o estado por frame.
            let key_gen = emu_input::keyboard_generation();
            if key_gen != self.last_keyboard_gen {
                self.last_keyboard_gen = key_gen;
                let bytes = emu_input::keyboard_state_bytes();
                let changed: Vec<usize> = (0..256)
                    .filter(|&i| (bytes[i] & 0x80 != 0) != self.real_keys_prev[i])
                    .collect();
                if !changed.is_empty() {
                    let hwnd = self.main_hwnd();
                    if hwnd != 0 {
                        for i in changed {
                            let dik = i as u8;
                            let pressed = bytes[i] & 0x80 != 0;
                            self.real_keys_prev[i] = pressed;
                            if let Some((vk, ch)) = Self::dik_to_vk_char(dik) {
                                // lParam: repeat=1, scancode set 1 nos
                                // bits 16-23 (DIK = set 1 no cluster
                                // principal — convenção já usada nas
                                // fake keys).
                                let lp = 1 | ((dik as u32) << 16);
                                if pressed {
                                    self.msg_queue
                                        .push_back((hwnd, 0x0100, vk as u32, lp));
                                    if ch != 0 {
                                        self.msg_queue
                                            .push_back((hwnd, 0x0102, ch as u32, lp));
                                    }
                                } else {
                                    self.msg_queue
                                        .push_back((hwnd, 0x0101, vk as u32, lp | 0xC000_0000));
                                }
                            }
                        }
                    } else {
                        // Sem janela: não acumula transições — espelho
                        // sincronizado para postar só mudanças futuras.
                        for i in 0..256 {
                            self.real_keys_prev[i] = bytes[i] & 0x80 != 0;
                        }
                    }
                }
            }
            // Mouse real (host → guest): move/botões/roda → mensagens de
            // janela. FORA do gate de frames: o jogo bombeia mensagens
            // durante o load (antes do 1º Present) e os menus por mouse
            // precisam receber entrada desde que a janela existe. Mesmo
            // throttle do DI buffered: ~30 Hz no interpretador, ~140 Hz
            // no JIT, e custo zero quando nada mudou.
            if executed.wrapping_sub(last_mouse_poll) >= 65536 {
                last_mouse_poll = executed;
                self.poll_mouse_messages();
            }
            if let Some(t0) = seg_t0 {
                self.prof_pre_sched_ns += t0.elapsed().as_nanos() as u64 * 1024;
            }
            // Hack de diagnóstico (`EMU_FORCE_ACTIVE`): força a flag de cena
            // ativa (`0x631f3c=1` + estágio 3) a cada fatia, para verificar se a
            // inatividade é o que impede o `BeginScene`.
            if self.force_active && self.main_base != 0 {
                let _ = self.mem.write_u32(0x631f3c, 1);
                let _ = self.mem.write_u32(0x631f34, 3);
            }
            // Dump de memória por EIP (`EMU_MEM_DUMP_EIP`, rodada 4):
            // dispara na primeira vez em que o loop está prestes a
            // executar a instrução em `eip` (mesmo ponto do multi-trap:
            // antes de executar, cobre JIT e interpretador).
            if let Some((eip, addr, len)) = self.mem_dump_eip {
                if self.regs.eip == eip {
                    self.mem_dump_eip = None;
                    self.dump_mem(addr, len);
                }
            }
            // Dump do estado x87 por EIP (`EMU_X87_DUMP_EIP`, rodada 9):
            // dispara em todo ponto de despacho em `eip` com o contador
            // dentro da janela (até 200 dumps).
            if self.x87_dump_count < 200 && !self.x87_dump_eip.is_empty() {
                let cur_eip = self.regs.eip;
                let cur_insn = self.instructions;
                if self
                    .x87_dump_eip
                    .iter()
                    .any(|(eip, lo, hi)| *eip == cur_eip && cur_insn >= *lo && cur_insn <= *hi)
                {
                    self.x87_dump_count += 1;
                    self.dump_x87();
                }
            }
            // Multi-trap silencioso **exato**: checa o EIP antes de executar,
            // cobrindo tanto o interpretador quanto o JIT (um bloco JIT pode
            // pular vários EIPs, então este é o ponto correto da contagem).
            if !self.trap_points.is_empty() {
                let eip = self.regs.eip;
                for tp in self.trap_points.iter_mut() {
                    if tp.0 == eip {
                        tp.1 += 1;
                        // Rodada 5: data a PRIMEIRA entrada observada no trap
                        // (no JIT, block chaining esconde a maioria; a primeira
                        // vista ainda data o início da fase).
                        if tp.1 == 1 {
                            eprintln!("[trap-first] {:#010x} insn={}", tp.0, self.instructions);
                        }
                        // Rodada 5: data TODAS as entradas observadas (a
                        // distribuição no tempo revela a fase da rajada no JIT).
                        // Os args estão NA PILHA ([esp+4]=dict, [esp+8]=index):
                        // ecx/edx no entry são lixo do chamador (o 1º log
                        // registrou edx=0xCDCDCDCD). Inclui o ret, para
                        // distinguir QUAL recurso está sendo buscado.
                        let ret = self.mem.read_u32(self.regs.esp).unwrap_or(0);
                        let dict = self
                            .mem
                            .read_u32(self.regs.esp.wrapping_add(4))
                            .unwrap_or(0);
                        let idx = self
                            .mem
                            .read_u32(self.regs.esp.wrapping_add(8))
                            .unwrap_or(0);
                        eprintln!(
                            "[trap-hit] {:#010x} insn={} n={} dict={:#010x} idx={} ret={:#010x}",
                            tp.0, self.instructions, tp.1, dict, idx, ret
                        );
                    }
                }
            }
            // Janela de trace de EIP: começa a registrar ao passar por `start`.
            if let Some((start, end, count)) = self.eip_trace_window {
                let _ = end;
                if self.eip_trace.len() >= count as usize {
                    self.eip_trace_window = None;
                } else if !self.eip_trace.is_empty() || self.regs.eip == start {
                    self.eip_trace.push(self.regs.eip);
                }
            }
            let pre_thunk_t0 = if seg_t0.is_some() {
                Some(std::time::Instant::now())
            } else {
                None
            };
            // Intercepta thunk?
            let thunk_hit = if self.regs.eip == self.thunk_cache_eip {
                self.thunk_cache_val.clone()
            } else {
                let v = if self.regs.eip.wrapping_sub(crate::thunks::THUNK_BASE)
                    < (crate::thunks::THUNK_END - crate::thunks::THUNK_BASE)
                {
                    self.thunks.lookup(self.regs.eip)
                } else {
                    None
                };
                self.thunk_cache_eip = self.regs.eip;
                self.thunk_cache_val = v.clone();
                v
            };
            if let Some((dll, func, resolved)) = thunk_hit {
                if self.prof_enabled {
                    self.dbg_thunk_hit += 1;
                }
                if let Some(t0) = seg_t0 {
                    self.prof_loop_pre_ns += t0.elapsed().as_nanos() as u64 * 1024;
                }
                if let Some(t) = pre_thunk_t0 {
                    self.prof_pre_thunk_ns += t.elapsed().as_nanos() as u64 * 1024;
                }
                if self.trace {
                    eprintln!("    -> HLE {dll}!{func} (esp={:#010x})", self.regs.esp);
                }
                if self.hle_trace {
                    eprintln!(
                        "#{:<8} HLE {dll}!{func} eip_thunk={:#010x} eax={:#010x} esp={:#010x}",
                        self.trace_count, self.regs.eip, self.regs.eax, self.regs.esp
                    );
                }
                let milestone = hle_is_milestone(&dll, &func);
                if milestone {
                    self.diag_last_hle = format!("{dll}!{func} insn={}", self.instructions);
                    emu_api::diag::diag_log_limited(
                        "hle_milestone",
                        120,
                        format!(
                            "hle {dll}!{func} BEGIN insn={} frames={} esp={:#010x}",
                            self.instructions, self.frames, self.regs.esp
                        ),
                    );
                }
                {
                    let prof_t0 = if self.prof_enabled {
                        Some(std::time::Instant::now())
                    } else {
                        None
                    };
                    let r = self.call_hle(&dll, &func, self.regs.eip, resolved);
                    if let Some(t) = prof_t0 {
                        let ns = t.elapsed().as_nanos() as u64;
                        self.prof_hle_ns += ns;
                        let e = self
                            .prof_hle_by_func
                            .entry((dll.clone(), func.clone()))
                            .or_insert((0, 0));
                        e.0 += 1;
                        e.1 += ns;
                    }
                    if milestone {
                        emu_api::diag::diag_log_limited(
                            "hle_milestone_end",
                            120,
                            format!(
                                "hle {dll}!{func} END ret={:#010x} insn={} frames={}",
                                self.regs.eax, self.instructions, self.frames
                            ),
                        );
                    }
                    r?;
                }
                if self.hle_trace {
                    eprintln!(
                        "           -> {func} ret={:#010x} esp_after={:#010x}",
                        self.regs.eax, self.regs.esp
                    );
                }
                executed += 1;
                continue;
            }
            if self.trace {
                let mut b = [0u8; 15];
                let _ = self.mem.read(self.regs.eip, &mut b);
                eprintln!(
                    "#{:<6} eip={:#010x} bytes={:02x?} eax={:#010x} ecx={:#010x} ebp={:#010x} esp={:#010x}",
                    self.trace_count,
                    self.regs.eip,
                    &b[..8],
                    self.regs.eax,
                    self.regs.ecx,
                    self.regs.ebp,
                    self.regs.esp
                );
                self.trace_count += 1;
                if self.trace_count > 5000000 {
                    return Err(EmuError::Internal("trace limit atingido".into()));
                }
            }
            let watch_before: Vec<(u32, u32)> = if self.watch_addrs.is_empty() {
                Vec::new()
            } else {
                self.watch_addrs
                    .iter()
                    .filter_map(|a| self.mem.read_u32(*a).ok().map(|v| (*a, v)))
                    .collect()
            };
            if let Some(t0) = seg_t0 {
                self.prof_loop_pre_ns += t0.elapsed().as_nanos() as u64 * 1024;
            }
            if let Some(t) = pre_thunk_t0 {
                self.prof_pre_thunk_ns += t.elapsed().as_nanos() as u64 * 1024;
            }
            if self.prof_enabled && !self.watch_addrs.is_empty() {
                self.dbg_watch_iters += 1;
            }
            // JIT: tenta executar o bloco atual nativamente; se não der, segue
            // no interpretador. (Só ativo se `enable_jit(true)` e o dispositivo
            // permitir executar memória gerada.)
            if self.jit.is_some() {
                let mut code = [0u8; 256];
                let page_epoch = self.mem.page_write_epoch(self.regs.eip);
                // Caminho quente: se o bloco já está compilado e a página não
                // mudou, evita a cópia de 64 bytes checada (que dominava, já que
                // a média é ~1,5 instrução por bloco). O `try_run` reencontra o
                // bloco no cache sem usar `code`.
                let cached = self
                    .jit
                    .as_ref()
                    .map(|j| j.is_cached(self.regs.eip, page_epoch))
                    .unwrap_or(false);
                let need_bytes = !cached || self.verify_jit;
                let code_len = if need_bytes {
                    read_code_window(&self.mem, self.regs.eip, &mut code)
                } else {
                    jit_block_bytes()
                };
                let bytes_ok = !need_bytes || code_len > 0;
                if bytes_ok {
                    let base = self.mem.base() as *mut u8;
                    let mut covered = 0u32;
                    // `bailout` é compartilhado pelos dois modos: no precise
                    // resume o JIT sincroniza o estado parcial (regs.eip = a
                    // instrução que faltou) e `covered` = o prefixo executado.
                    let mut bailout = false;
                    // Modo de verificação: roda o bloco no JIT e no interpretador
                    // sobre cópias do estado e compara — para achar divergências.
                    // `covered` conta **instruções** x86 (não bytes).
                    // Um eip na blocklist (`verify_noskip_skip_eips`) pula o
                    // verify inteiro e roda só no JIT (sem snapshot nem
                    // replay).
                    if self.verify_jit && !self.verify_noskip_skip_eips.contains(&self.regs.eip) {
                        let jit_before = self.regs;
                        let fpu_before = self.interp.fpu.clone();
                        // Variante noskip (`EMU_JIT_VERIFY_NOSKIP`): a
                        // comparação abaixo seria inviável quando a cadeia
                        // escreve memória, porque o replay leria a memória
                        // já alterada pelo JIT (falso positivo de
                        // divergência, ex. 0x55acf9). Com snapshot, a
                        // memória pré-bloco é restaurada antes do replay e
                        // a comparação vale para esses blocos também.
                        // O snapshot é tirado sempre no modo com escopo
                        // (pilha + TEB): se um bloco posterior da cadeia
                        // escrever sem o primeiro escrever, sem snapshot a
                        // cadeia cai no `gap` e continua sem comparação.
                        // No modo integral (confirmação direcionada) o
                        // snapshot só é tirado quando a cadeia PODE
                        // escrever e o eip passa no filtro.
                        // Por padrão o snapshot é com escopo (pilha +
                        // TEB); `verify_noskip_snap` pede o integral
                        // (lento) e `verify_noskip_lite` desliga o
                        // snapshot (replay sobre a memória pós-JIT).
                        let mut snapshotted = false;
                        if self.verify_noskip && !self.verify_noskip_lite {
                            // No modo com escopo o snapshot é sempre tirado
                            // (não só quando o primeiro bloco pode escrever):
                            // um bloco posterior da cadeia pode escrever sem
                            // o primeiro escrever, e esse era o `gap` — a
                            // cadeia ficava sem comparação. O custo extra é
                            // pequeno (o replay domina o tempo do verify).
                            // No modo integral o filtro de eip continua
                            // valendo (confirmação direcionada).
                            let need_snap = !self.verify_noskip_snap
                                || !cached
                                || self
                                    .jit
                                    .as_ref()
                                    .map(|j| j.entry_writes_mem(self.regs.eip))
                                    .unwrap_or(false);
                            if need_snap {
                                let mut pages: Vec<u32> = Vec::new();
                                if self.verify_noskip_snap
                                    && self
                                        .verify_noskip_only_eip
                                        .map(|e| e == self.regs.eip)
                                        .unwrap_or(true)
                                {
                                    pages = self.mem.mapped_page_list();
                                    self.mem.snapshot_pages(&pages, &mut self.verify_snap_buf);
                                } else if !self.verify_noskip_snap {
                                    pages = self.mem.snapshot_scoped(
                                        self.regs.esp,
                                        self.regs.fs_base,
                                        &mut self.verify_snap_buf,
                                    );
                                }
                                if !pages.is_empty() {
                                    self.verify_snap_pages = pages;
                                    snapshotted = true;
                                    self.verify_noskip_snaps += 1;
                                }
                            }
                        }
                        let mut jit = self.jit.take().unwrap();
                        let ran = unsafe {
                            jit.try_run_fpu(
                                &mut self.regs,
                                base,
                                &code[..code_len],
                                &mut covered,
                                &mut bailout,
                                page_epoch,
                                &mut self.interp.fpu,
                            )
                        }
                        .unwrap_or(false);
                        self.jit = Some(jit);
                        if ran {
                            let jit_after = self.regs;
                            let jit_fpu_after = self.interp.fpu.clone();
                            // Agora o bloco já está no cache: dá para saber se
                            // a CADEIA tocou memória (o que inviabiliza
                            // reexecutar o interpretador sobre a mesma memória
                            // já alterada). Tem que ser a cadeia inteira: o
                            // primeiro bloco pode só ler enquanto um alvo
                            // escreve (`call` empilha, `push` escreve) — usar
                            // só o bloco de entrada deu falso positivo em
                            // 0x55acf9 (o replay relia `[ebp]` já sobrescrito
                            // pelo `push ecx` da cadeia).
                            let skip_cmp = self
                                .jit
                                .as_ref()
                                .map(|j| j.chain_wrote_mem())
                                .unwrap_or(false);
                            if skip_cmp {
                                self.verify_skipped += 1;
                                if self.verify_noskip_skip_eips.contains(&jit_before.eip) {
                                    // Falso positivo já classificado: segue
                                    // com o estado pós-JIT, sem restaurar
                                    // nem replay.
                                    executed += covered as u64;
                                    self.instructions += covered as u64;
                                    continue;
                                }
                                if snapshotted {
                                    // Fotografa o pós-JIT (mesmas páginas do
                                    // pré-snapshot) ANTES de restaurar o
                                    // pré-JIT: o cleanup após o replay repõe
                                    // o pós-JIT, para o replay ser
                                    // transparente (ver o comentário no
                                    // `if diverged` abaixo).
                                    let pg = self.verify_snap_pages.clone();
                                    self.mem.snapshot_pages(&pg, &mut self.verify_post_buf);
                                    // Restaura a memória pré-JIT e compara
                                    // mesmo assim (variante noskip, com
                                    // escopo ou integral).
                                    let pages = std::mem::take(&mut self.verify_snap_pages);
                                    let buf = std::mem::take(&mut self.verify_snap_buf);
                                    self.mem.restore_pages(&pages, &buf);
                                    self.verify_snap_pages = pages;
                                    self.verify_snap_buf = buf;
                                } else if self.verify_noskip_lite {
                                    // Lite: compara mesmo assim, sobre a
                                    // memória pós-JIT. Pode dar falso
                                    // positivo se o bloco ler um endereço
                                    // que ele mesmo escreve antes (RMW).
                                    self.verify_lite_cmps += 1;
                                } else if self.verify_noskip {
                                    // Cadeia escreveu sem snapshot (o
                                    // primeiro bloco não escrevia) — sem a
                                    // memória pré-bloco não dá para comparar
                                    // sem poluição.
                                    self.verify_noskip_gap += 1;
                                    executed += covered as u64;
                                    self.instructions += covered as u64;
                                    continue;
                                } else {
                                    // Verify comum: cadeia escreveu, sem
                                    // snapshot — não dá para comparar.
                                    executed += covered as u64;
                                    self.instructions += covered as u64;
                                    continue;
                                }
                            }
                            // Refaz no interpretador exatamente as instruções que o
                            // bloco cobriu. (Antes o laço parava quando o eip
                            // coincidia — errado quando o bloco termina com um
                            // salto para trás para um endereço que o interpretador
                            // alcança antes de completar o bloco, ex. o loop head
                            // de strchr em 0x558ed8: o replay parava após 1
                            // instrução em vez de 17 e comparava estados de
                            // pontos diferentes do programa — falso positivo de
                            // divergência. `covered` >= 1 sempre que `ran` é
                            // verdadeiro: o código gerado grava a contagem no
                            // slot 14 (W_COUNT), com fallback para
                            // `insn_count`.)
                            self.regs = jit_before;
                            self.interp.fpu = fpu_before.clone();
                            // Undo log do replay: registra cada write do
                            // replay para desfazê-lo após a comparação (o
                            // replay tem que ser transparente — ver abaixo).
                            // O wrapper é usado em todo replay do verify, não
                            // só no collect: um replay poluído escreve valores
                            // errados mesmo quando os registradores coincidem.
                            let mut replay_log: Vec<(u32, u8, [u8; 8])> = Vec::new();
                            let mut replay_overflow: Vec<(u32, Vec<u8>)> = Vec::new();
                            let mut guard = 0;
                            {
                                let mut logged =
                                    ReplayLogMem::new(&mut self.mem as &mut dyn GuestMemory);
                                while guard < covered {
                                    if self.interp.step(&mut self.regs, &mut logged).is_err() {
                                        break;
                                    }
                                    guard += 1;
                                }
                                replay_log = std::mem::take(&mut logged.log);
                                replay_overflow = std::mem::take(&mut logged.overflow);
                            }
                            let interp_after = self.regs;
                            let diverged = jit_after != interp_after
                                || !fpu_eq(&jit_fpu_after, &self.interp.fpu);
                            if diverged {
                                eprintln!(
                                    "[verify] DIVERGE em eip={:#x} insn={}\n  jit:    {jit_after:?}\n  interp: {interp_after:?}",
                                    jit_before.eip, self.instructions
                                );
                            }
                            // Transparência do replay: desfaz os writes do
                            // replay (undo log, ordem reversa) e restaura o
                            // snapshot pós-JIT, para a memória voltar
                            // exatamente ao estado pós-JIT — com ou sem
                            // divergência. Sem isso, um replay poluído (que
                            // leu um valor pós-JIT que a cadeia escreveu)
                            // deixa valores errados na memória mesmo quando
                            // os registradores coincidem (divergência
                            // só-de-memória), e o jogo desvia — o collect 1B
                            // morreu com falha em 0xcdcdcded (heap não
                            // inicializado) por causa disso. A ordem importa:
                            // o undo devolve a pilha ao pré-JIT (o replay
                            // leu a pilha restaurada), e o post snapshot a
                            // repõe ao pós-JIT. Sem snapshot (lite), o undo
                            // sozinho basta (o replay rodou sobre a memória
                            // pós-JIT).
                            for (addr, old) in replay_overflow.iter().rev() {
                                let _ = self.mem.write(*addr, old);
                            }
                            for (addr, len, old) in replay_log.iter().rev() {
                                let _ = self.mem.write(*addr, &old[..*len as usize]);
                            }
                            if snapshotted {
                                let pages = std::mem::take(&mut self.verify_snap_pages);
                                let buf = std::mem::take(&mut self.verify_post_buf);
                                self.mem.restore_pages(&pages, &buf);
                                self.verify_snap_pages = pages;
                                self.verify_post_buf = buf;
                            }
                            if diverged {
                                if self.verify_collect {
                                    // Coleta: não aborta. No modo com
                                    // snapshot o post snapshot também é
                                    // restaurado (acima); no lite, o undo
                                    // sozinho basta (o replay rodou sobre a
                                    // memória pós-JIT, então os valores
                                    // antigos do log SÃO os pós-JIT). O eip
                                    // entra na blocklist em memória para não
                                    // divergir de novo (um loop quente RMW
                                    // divergiria milhões de vezes). A
                                    // classificação (falso positivo vs real)
                                    // é feita depois, pelo desmontado do
                                    // bloco.
                                    self.verify_collected += 1;
                                    if !self.verify_noskip_skip_eips.contains(&jit_before.eip) {
                                        self.verify_noskip_skip_eips.push(jit_before.eip);
                                    }
                                    self.regs = jit_after;
                                    self.interp.fpu = jit_fpu_after;
                                    executed += covered as u64;
                                    self.instructions += covered as u64;
                                    continue;
                                }
                                return Err(EmuError::Internal("divergência JIT".into()));
                            }
                            self.regs = jit_after;
                            self.interp.fpu = jit_fpu_after;
                            executed += covered as u64;
                            self.instructions += covered as u64;
                            continue;
                        }
                    } else {
                        let mut jit = self.jit.take().unwrap();
                        // SAFETY: `base` é a base da memória do guest e o JIT só
                        // fica armado após `probe_exec_support` dar certo.
                        let prof_t0 = if self.prof_enabled {
                            Some(std::time::Instant::now())
                        } else {
                            None
                        };
                        let ran = unsafe {
                            jit.try_run_fpu(
                                &mut self.regs,
                                base,
                                &code[..code_len],
                                &mut covered,
                                &mut bailout,
                                page_epoch,
                                &mut self.interp.fpu,
                            )
                        }
                        .unwrap_or(false);
                        if let Some(t) = prof_t0 {
                            self.prof_jit_ns += t.elapsed().as_nanos() as u64;
                        }
                        self.jit = Some(jit);
                        if ran {
                            let post_t0 = if seg_t0.is_some() {
                                Some(std::time::Instant::now())
                            } else {
                                None
                            };
                            executed += covered as u64;
                            self.instructions += covered as u64;
                            if let Some(t0) = post_t0 {
                                self.prof_post_ns_raw += t0.elapsed().as_nanos() as u64;
                                self.prof_post_samples += 1;
                            }
                            continue;
                        }
                    }
                    // Precise resume: o JIT sincronizou o estado parcial e
                    // `covered` = as instruções já executadas antes do fault.
                    // Conta o prefixo uma vez; o interpretador retoma na
                    // instrução que faltou e levanta o `MemoryFault`/SEH
                    // exatamente como sem JIT (se ela mesma for inválida).
                    if bailout {
                        if std::env::var("EMU_JIT_DEBUG").is_ok() {
                            eprintln!(
                                "[jit] bailout em eip={:#x} (memória inválida, covered={})",
                                self.regs.eip, covered
                            );
                        }
                        executed += covered as u64;
                        self.instructions += covered as u64;
                    }
                }
            }
            // Mnemônico da instrução que o interpretador vai executar
            // (diagnóstico `EMU_OPSTATS`): captura ANTES do `step`, porque
            // o `step` avança o `eip` antes de executar — ler depois
            // atribuiria a instrução SEGUINTE (off-by-one do histograma
            // antigo; os baselines do agente de performance foram medidos
            // com ele, então os totais agregados continuam comparáveis mas
            // os buckets individuais mudam levemente).
            let glue_t0 = if seg_t0.is_some() {
                Some(std::time::Instant::now())
            } else {
                None
            };
            let op_mnemonic = if self.opstats_enabled {
                self.current_mnemonic()
            } else {
                None
            };
            let prof_t0 = if self.prof_enabled {
                Some(std::time::Instant::now())
            } else {
                None
            };
            let step_res = self.interp.step(&mut self.regs, &mut self.mem);
            if let Some(t) = prof_t0 {
                self.prof_interp_ns += t.elapsed().as_nanos() as u64;
            }
            match step_res {
                Ok(StepResult::Continue) => {
                    // Histograma de instruções executadas pelo interpretador
                    // (diagnóstico `EMU_OPSTATS`): mostra onde estender o JIT.
                    if let Some(mn) = op_mnemonic {
                        *self.op_stats.entry(mn).or_insert(0) += 1;
                    }
                    // Trap de entrada (diagnóstico).
                    if let Some(t) = self.trap_entry {
                        if self.regs.eip == t && self.instructions >= self.trap_start_insn {
                            let sp = self.regs.esp;
                            self.trap_hits += 1;
                            self.trap_last_esp = sp;
                            // Limite de traps logados (`EMU_TRAP_MAX`); 0 = sem limite.
                            let trap_max: u64 = std::env::var("EMU_TRAP_MAX")
                                .ok()
                                .and_then(|v| v.parse().ok())
                                .unwrap_or(0);
                            // Modo compacto (`EMU_TRAP_QUIET`): só conta, não loga.
                            let quiet = std::env::var("EMU_TRAP_QUIET").is_ok()
                                || (trap_max != 0 && self.trap_hits > trap_max);
                            if !quiet {
                                eprintln!(
                                "TRAP entry {t:#010x}: esp={sp:#010x} ret={:#010x} eax={:#010x} ecx={:#010x} edx={:#010x} esi={:#010x} edi={:#010x} ebp={:#010x}",
                                self.mem.read_u32(sp).unwrap_or(0),
                                self.regs.eax,
                                self.regs.ecx,
                                self.regs.edx,
                                self.regs.esi,
                                self.regs.edi,
                                self.regs.ebp,
                            );
                                let a0 = self.mem.read_u32(sp).unwrap_or(0);
                                let a1 = self.mem.read_u32(sp.wrapping_add(4)).unwrap_or(0);
                                eprintln!("   args: p1={a0:#x} p2={a1:#x}");
                                // Despeja palavras da pilha do frame (diagnóstico do
                                // loop de atributos do RenderWare em 0x50e5f1).
                                let mut sd = String::new();
                                for k in 0..12u32 {
                                    let v = self.mem.read_u32(sp.wrapping_add(k * 4)).unwrap_or(0);
                                    sd.push_str(&format!(" [+{:#x}]={:#x}", k * 4, v));
                                }
                                eprintln!("   stack:{sd}");
                                // Dump de memória em cada trap: `EMU_TRAP_DUMP=addr:len[,addr:len...]`.
                                if let Ok(spec) = std::env::var("EMU_TRAP_DUMP") {
                                    for one in spec.split(',') {
                                        let mut it = one.split(':');
                                        let a = it
                                            .next()
                                            .and_then(|s| {
                                                u32::from_str_radix(s.trim_start_matches("0x"), 16)
                                                    .ok()
                                            })
                                            .unwrap_or(0);
                                        let n: u32 = it
                                            .next()
                                            .and_then(|s| s.trim().parse().ok())
                                            .unwrap_or(8);
                                        if a > 0x1000 {
                                            let mut line = format!("   dump[{a:#010x}]:");
                                            for k in 0..n {
                                                let v = self
                                                    .mem
                                                    .read_u32(a.wrapping_add(k * 4))
                                                    .unwrap_or(0);
                                                line.push_str(&format!(" {v:#010x}"));
                                            }
                                            eprintln!("{line}");
                                            // Interpreta cada palavra como string ASCII se parecer.
                                            for k in 0..n {
                                                let p = self
                                                    .mem
                                                    .read_u32(a.wrapping_add(k * 4))
                                                    .unwrap_or(0);
                                                if p > 0x1000 {
                                                    if let Ok(s) = self.mem.read_cstr(p, 48) {
                                                        if s.len() >= 3
                                                            && s.iter()
                                                                .all(|b| (0x20..0x7f).contains(b))
                                                        {
                                                            eprintln!(
                                                                "     [{a:#x}+{:#x}] -> {:?}",
                                                                k * 4,
                                                                String::from_utf8_lossy(&s)
                                                            );
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                if t == 0x0057_4046 {
                                    // Loop de "catch-up" temporal: `acc += max_step`
                                    // até `acc < 0`. Se `max_step` for positivo o
                                    // loop nunca termina — diagnóstico do bloqueio.
                                    let this = self.regs.eax;
                                    let acc = self
                                        .mem
                                        .read_u32(this.wrapping_add(4))
                                        .map(f32::from_bits)
                                        .unwrap_or(0.0);
                                    let max_step = self
                                        .mem
                                        .read_u32(this.wrapping_add(0))
                                        .and_then(|n| self.mem.read_u32(n.wrapping_add(0xc)))
                                        .map(f32::from_bits)
                                        .unwrap_or(0.0);
                                    eprintln!(
                                        "[temporal] this={this:#x} acc={acc} max_step={max_step}"
                                    );
                                }
                                if t == 0x0057_4263 {
                                    // Segundo laço temporal de catch-up: `acc -=
                                    // bound` enquanto `acc > bound`. Deveria
                                    // convergir; diagnosticar os operandos.
                                    let st0 = self.interp.fpu.st(0);
                                    let status = self.interp.fpu.status;
                                    let bound = self
                                        .mem
                                        .read_u32(self.regs.ebp.wrapping_sub(0x20))
                                        .map(f32::from_bits)
                                        .unwrap_or(0.0);
                                    eprintln!(
                                        "[temporal2] st0={st0} bound={bound} status={status:#06x} ax={:#06x}",
                                        self.regs.eax & 0xFFFF
                                    );
                                }
                                if t == 0x0057_4350 {
                                    // Busca linear na tabela de animação
                                    // (0x574350): se a chave não está na tabela
                                    // e ela está cheia, o loop gira para sempre
                                    // — o "visitor" do README. Frame: [ebp+8] =
                                    // this; [ebp-0x2c] = chave procurada;
                                    // [ebp-0x1c] = capacidade.
                                    let ebp = self.regs.ebp;
                                    let this = self.mem.read_u32(ebp.wrapping_add(8)).unwrap_or(0);
                                    let key =
                                        self.mem.read_u32(ebp.wrapping_sub(0x2c)).unwrap_or(0);
                                    let cap =
                                        self.mem.read_u32(ebp.wrapping_sub(0x1c)).unwrap_or(0);
                                    let stride =
                                        self.mem.read_u32(this.wrapping_add(0x24)).unwrap_or(0);
                                    let used =
                                        self.mem.read_u32(this.wrapping_add(0x28)).unwrap_or(0);
                                    let mut found = false;
                                    let mut slots = String::new();
                                    if cap > 0 && cap < 4096 {
                                        for k in 0..cap {
                                            let ea = this
                                                .wrapping_add(0x4c)
                                                .wrapping_add(k.wrapping_mul(stride));
                                            let ek =
                                                self.mem.read_u32(ea.wrapping_add(4)).unwrap_or(0);
                                            if ek == key {
                                                found = true;
                                            }
                                            if k < 16 {
                                                slots.push_str(&format!(" {ek:#x}"));
                                            }
                                        }
                                    }
                                    if !found {
                                        eprintln!(
                                            "[animprobe] NAO ACHEU this={this:#x} chave={key:#x} stride={stride} cap={cap} usados={used} primeiros:{slots}"
                                        );
                                    }
                                }
                                if t == 0x004e_9690 {
                                    // Frame handler: se `[arg+[0x631f00]+0x24]`
                                    // for 0, ele só faz `Present` (ocioso). Loga
                                    // esse campo e o argumento.
                                    let arg = self
                                        .mem
                                        .read_u32(self.regs.esp.wrapping_add(4))
                                        .unwrap_or(0);
                                    let world_off = self.mem.read_u32(0x631f00).unwrap_or(0);
                                    let scene = self.mem.read_u32(arg).unwrap_or(0);
                                    let base = scene.wrapping_add(world_off);
                                    let renderer = self
                                        .mem
                                        .read_u32(base.wrapping_add(0x24))
                                        .unwrap_or(0x7fff_ffff);
                                    if std::env::var("EMU_FRAME_DUMP").is_ok() {
                                        let mut line = format!(
                                            "[frame] arg={arg:#x} scene={scene:#x} world_off={world_off:#x} base={base:#x} renderer[+0x24]={renderer:#x}"
                                        );
                                        for k in 0..10u32 {
                                            let v = self
                                                .mem
                                                .read_u32(base.wrapping_add(k * 4))
                                                .unwrap_or(0);
                                            line.push_str(&format!(" [+{:#x}]={:#x}", k * 4, v));
                                        }
                                        eprintln!("{line}");
                                    }
                                }
                                if t == 0x0050_e5f1 {
                                    let a = self.mem.read_u32(sp.wrapping_add(0x20)).unwrap_or(0);
                                    let b = self.mem.read_u32(sp.wrapping_add(0x10)).unwrap_or(0);
                                    let aa = self.mem.read_u32(a.wrapping_add(0x10)).unwrap_or(0);
                                    let ba = self.mem.read_u32(b.wrapping_add(0x10)).unwrap_or(0);
                                    let run = self.mem.read_u32(sp.wrapping_add(0x2c)).unwrap_or(0);
                                    let cnt = self.mem.read_u32(sp.wrapping_add(0x28)).unwrap_or(0)
                                        & 0xFFFF;
                                    let p1 =
                                        self.mem.read_u32(aa.wrapping_add(run)).unwrap_or(0xDEAD);
                                    let p2 = self
                                        .mem
                                        .read_u32(ba.wrapping_add(self.regs.edi))
                                        .unwrap_or(0xDEAD);
                                    eprintln!(
                                    "   LOOP A={a:#x} Aarr={aa:#x} run={run:#x} -> p1={p1:#x} | B={b:#x} Barr={ba:#x} edi={:#x} -> p2={p2:#x} cnt={cnt}",
                                    self.regs.edi
                                );
                                }
                                if t == 0x0050_e5e8 || t == 0x0050_e634 {
                                    let raw = self.mem.read_u32(sp.wrapping_add(0x28)).unwrap_or(0);
                                    eprintln!(
                                    "   BOUND raw[esp+0x28]={raw:#010x} word={:#x} bx={:#x} eflags={:#x}",
                                    raw & 0xFFFF,
                                    self.regs.ebx & 0xFFFF,
                                    self.regs.eflags
                                );
                                }
                                // Registro de plugins: [ebp+0x4c] e a contagem [+0xc].
                                let ebp = self.regs.ebp;
                                if ebp > 0x1000 {
                                    let s = self.mem.read_u32(ebp.wrapping_add(0x4c)).unwrap_or(0);
                                    if s > 0x1000 {
                                        let cnt =
                                            self.mem.read_u32(s.wrapping_add(0xc)).unwrap_or(0);
                                        let arr =
                                            self.mem.read_u32(s.wrapping_add(0x10)).unwrap_or(0);
                                        eprintln!(
                                        "   reg: ebp={ebp:#x} S={s:#x} cnt[+0xc]={:#x} arr[+0x10]={arr:#x}",
                                        cnt & 0xFFFF
                                    );
                                    }
                                }
                                // Se `eax` apontar para string ASCII, imprime (útil p/ nomes).
                                if self.regs.eax > 0x1000 {
                                    if let Ok(s) = self.mem.read_cstr(self.regs.eax, 96) {
                                        if s.len() >= 4
                                            && s.iter().all(|b| (0x20..0x7f).contains(b))
                                        {
                                            eprintln!(
                                                "   str(eax)={:?}",
                                                String::from_utf8_lossy(&s)
                                            );
                                        }
                                    }
                                }
                            } // fim do modo não-quiet
                        }
                    }
                    // Registra o EIP no anel (diagnóstico de falhas).
                    self.recent_eips[self.recent_pos] = (self.regs.eip, self.regs.esp);
                    if self.prof_enabled {
                        self.dbg_recent_writes += 1;
                    }
                    self.recent_pos = (self.recent_pos + 1) % self.recent_eips.len();
                    for (a, before) in watch_before {
                        if let Ok(after) = self.mem.read_u32(a) {
                            if after != before {
                                eprintln!(
                                    "WATCH {a:#010x}: {before:#010x} -> {after:#010x} (eip={:#010x} insn={})",
                                    self.regs.eip, self.instructions
                                );
                            }
                        }
                    }
                    executed += 1;
                    self.instructions += 1;
                    // Amostragem de EIP (EMU_EIP_SAMPLE=N): localiza loops
                    // quentes sem log por instrução.
                    if self.eip_sample_every != 0 && self.instructions % self.eip_sample_every == 0
                    {
                        *self
                            .eip_hist
                            .entry((self.cur_thread as u32, self.regs.eip))
                            .or_insert(0) += 1;
                        // Ret no topo da pilha: função chamadora do código quente.
                        if let Ok(r) = self.mem.read_u32(self.regs.esp) {
                            *self
                                .ret_hist
                                .entry((self.cur_thread as u32, r))
                                .or_insert(0) += 1;
                        }
                        // Frame ebp padrão: [ebp+4] = ret da função atual.
                        if self.regs.ebp > 0x1000 {
                            if let Ok(f) = self.mem.read_u32(self.regs.ebp.wrapping_add(4)) {
                                *self
                                    .frame_hist
                                    .entry((self.cur_thread as u32, f))
                                    .or_insert(0) += 1;
                            }
                        }
                    }
                    if let Some(t0) = glue_t0 {
                        self.prof_interp_glue_ns_raw += t0.elapsed().as_nanos() as u64;
                        self.prof_interp_glue_samples += 1;
                    }
                }
                Ok(StepResult::Raise(exc)) => {
                    // Exceção de CPU (#DE/int3/#UD) -> SEH do guest
                    // (ACHADO-007). Não tratada: processo termina com
                    // o código da exceção, como no Windows.
                    self.fault_eip = exc.faulting_eip;
                    let info: &[u32] = if exc.code == 0xC000_0005 {
                        &[0, exc.address]
                    } else {
                        &[]
                    };
                    if self.handle_cpu_exception(exc.code, info) {
                        executed += 1;
                        continue;
                    }
                    return Ok(StepResult::Exit(exc.code));
                }
                Ok(StepResult::HleCall) => {
                    // `int 0x2D` (serviço de debug): trata como
                    // breakpoint p/ o SEH; sem handler, termina.
                    self.fault_eip = self.regs.eip;
                    if self.handle_cpu_exception(0x8000_0003, &[]) {
                        executed += 1;
                        continue;
                    }
                    return Ok(StepResult::Exit(0x8000_0003));
                }
                Ok(other) => {
                    if self.trace || self.hle_trace {
                        eprintln!("[stop] {other:?} eip={:#x}", self.regs.eip);
                        let n = self.recent_eips.len();
                        let mut out = String::new();
                        for i in 0..n {
                            let (v, sp) = self.recent_eips[(self.recent_pos + i) % n];
                            if v == 0 {
                                continue;
                            }
                            out.push_str(&format!("{v:#010x}:{sp:x} "));
                        }
                        eprintln!("--- recentes: {out}");
                    }
                    return Ok(other);
                }
                Err(e) => {
                    self.fault_eip = self.regs.eip;
                    if self.hle_trace {
                        // Estrutura do recurso em `ebp` e contagens do loop.
                        let ebp = self.regs.ebp;
                        if ebp > 0x1000 {
                            let p4c = self.mem.read_u32(ebp.wrapping_add(0x4c)).unwrap_or(0);
                            let c14 = self.mem.read_u32(p4c.wrapping_add(0x14)).unwrap_or(0);
                            let c16 = self.mem.read_u32(p4c.wrapping_add(0x16)).unwrap_or(0);
                            let c10 = self.mem.read_u32(p4c.wrapping_add(0x10)).unwrap_or(0);
                            eprintln!(
                                "[fault] ebp={ebp:#x} [ebp+0x4c]={p4c:#x} \
                                 w14={:#x} w16={:#x} p10={c10:#x}",
                                c14 & 0xFFFF,
                                c16 & 0xFFFF
                            );
                        }
                        // Alocador do engine: [0x62ac18] -> +0x108
                        let ac18 = self.mem.read_u32(0x62ac18).unwrap_or(0);
                        let alloc = self.mem.read_u32(ac18.wrapping_add(0x108)).unwrap_or(0);
                        eprintln!(
                            "[fault] engine=[0x62ac18]={ac18:#010x} [+0x108]={alloc:#010x} \
                             rm=[0x62da80]={:#010x}",
                            self.mem.read_u32(0x62da80).unwrap_or(0)
                        );
                        // Tabela de atributos: em 0x50e5f1, lê [esp+0x20], [esp+0x2c].
                        let sp = self.regs.esp;
                        // O loop usa o esp ANTES dos 2 pushes + ret do call: +0xc.
                        let lp = sp.wrapping_add(0xc);
                        let a = self.mem.read_u32(lp.wrapping_add(0x20)).unwrap_or(0);
                        let b = self.mem.read_u32(lp.wrapping_add(0x10)).unwrap_or(0);
                        let cnt = self.mem.read_u32(lp.wrapping_add(0x28)).unwrap_or(0);
                        eprintln!(
                            "[fault] attr-walk: A=[esp+0x20]={a:#x} B=[esp+0x10]={b:#x} count=[esp+0x28]={cnt:#x} edi={:#x}",
                            self.regs.edi
                        );
                        for (lbl, base) in [("A", a), ("B", b)] {
                            if base != 0 {
                                let arr = self.mem.read_u32(base.wrapping_add(0x10)).unwrap_or(0);
                                let c = self.mem.read_u32(base.wrapping_add(0xc)).unwrap_or(0);
                                eprintln!("   {lbl} base={base:#x} [+0xc]={c:#x} [+0x10]={arr:#x}");
                                if arr != 0 {
                                    let mut s = String::new();
                                    for k in 0..8u32 {
                                        s.push_str(&format!(
                                            " [{:#x}]={:#x}",
                                            arr + k * 0x18,
                                            self.mem.read_u32(arr + k * 0x18).unwrap_or(0)
                                        ));
                                    }
                                    eprintln!("   {lbl} arr{s}");
                                }
                            }
                        }
                    }
                    // Diagnóstico: há um handler SEH instalado? (cadeia em fs:[0])
                    if self.hle_trace {
                        let fsb = self.regs.fs_base;
                        let mut seh = self.mem.read_u32(fsb).unwrap_or(0xFFFF_FFFF);
                        eprintln!("[fault] cadeia SEH (fs:[0]) teb={fsb:#010x}:");
                        for _ in 0..6 {
                            if seh == 0xFFFF_FFFF || seh == 0 {
                                eprintln!("  fim (prev={seh:#010x})");
                                break;
                            }
                            let prev = self.mem.read_u32(seh).unwrap_or(0);
                            let handler = self.mem.read_u32(seh.wrapping_add(4)).unwrap_or(0);
                            eprintln!(
                                "  reg={seh:#010x} handler={handler:#010x} prev={prev:#010x}"
                            );
                            seh = prev;
                        }
                    }
                    if self.hle_trace {
                        // Despeja o anel de EIPs em ordem cronológica.
                        let n = self.recent_eips.len();
                        eprintln!("--- ultimos EIPs (mais antigo -> mais novo) ---");
                        let mut out = String::new();
                        for i in 0..n {
                            let (v, sp) = self.recent_eips[(self.recent_pos + i) % n];
                            if v == 0 {
                                continue;
                            }
                            out.push_str(&format!("{v:#010x}:{sp:x} "));
                        }
                        eprintln!("{out}");
                        eprintln!(
                            "regs no fault: eax={:#x} ebx={:#x} ecx={:#x} edx={:#x} esi={:#x} edi={:#x} ebp={:#x} esp={:#x}",
                            self.regs.eax, self.regs.ebx, self.regs.ecx, self.regs.edx,
                            self.regs.esi, self.regs.edi, self.regs.ebp, self.regs.esp
                        );
                        eprintln!("--- objetos COM vivos ---");
                        for o in &self.com.objects {
                            eprintln!(
                                "  {} this={:#010x} vtable={:#010x}",
                                o.kind,
                                o.this,
                                self.mem.read_u32(o.this).unwrap_or(0)
                            );
                        }
                    }
                    // Despacho SEH sempre ligado (ACHADO-007: o gate
                    // EMU_SEH nunca era setado no device). AV com
                    // ExceptionInformation = [read/write/DEP, endereço].
                    if let EmuError::MemoryFault { address, kind } = e {
                        let kind_code = match kind {
                            emu_api::error::MemAccess::Read => 0,
                            emu_api::error::MemAccess::Write => 1,
                            emu_api::error::MemAccess::Execute => 8,
                        };
                        if self.handle_cpu_exception(0xC000_0005, &[kind_code, address]) {
                            executed += 1;
                            continue;
                        }
                    }
                    // Modo tolerante (`EMU_TOLERATE_FAULT`): pula a instrução que
                    // faltou e segue, simulando o `__except` do jogo.
                    if std::env::var("EMU_TOLERATE_FAULT").is_ok()
                        && matches!(e, EmuError::MemoryFault { .. })
                    {
                        let mut bytes = [0u8; 15];
                        let len = if self.mem.read(self.regs.eip, &mut bytes).is_ok() {
                            match emu_cpu::decode::decode(&bytes, &self.regs) {
                                Ok((_, n)) => n as u32,
                                Err(_) => 1,
                            }
                        } else {
                            1
                        };
                        self.fault_count += 1;
                        if self.fault_count <= 16 || self.fault_count.is_multiple_of(1000) {
                            eprintln!(
                                "[tolerate] fault #{} em eip={:#x} (pula {len} byte(s))",
                                self.fault_count, self.fault_eip
                            );
                        }
                        self.regs.eip = self.regs.eip.wrapping_add(len);
                        executed += 1;
                        continue;
                    }
                    return Err(e);
                }
            }
        }
        let result = Err(EmuError::Internal(
            "orçamento de instruções esgotado".into(),
        ));
        if self.hle_trace {
            if let Err(EmuError::Internal(ref msg)) = result {
                if msg.contains("orçamento") {
                    let n = self.recent_eips.len();
                    eprintln!("--- ultimos EIPs (orçamento esgotado) ---");
                    let mut out = String::new();
                    for i in 0..n {
                        let (v, sp) = self.recent_eips[(self.recent_pos + i) % n];
                        if v == 0 {
                            continue;
                        }
                        out.push_str(&format!("{v:#010x}:{sp:x} "));
                    }
                    eprintln!("{out}");
                }
            }
        }
        if !self.eip_trace.is_empty() {
            eprintln!(
                "--- janela de EIP ({} instruções) ---",
                self.eip_trace.len()
            );
            let mut line = String::new();
            for (i, e) in self.eip_trace.iter().enumerate() {
                line.push_str(&format!("{e:#07x}"));
                if (i + 1) % 12 == 0 {
                    eprintln!("  {line}");
                    line.clear();
                } else {
                    line.push(' ');
                }
            }
            if !line.is_empty() {
                eprintln!("  {line}");
            }
        }
        // Estado das threads sempre é impresso ao esgotar o orçamento.
        if let Err(EmuError::Internal(ref msg)) = result {
            if msg.contains("orçamento") {
                self.dump_op_stats();
                self.save_cur_ctx(); // idem print_status: dump lê threads[cur].regs
                eprintln!("--- estado no fim do orçamento ---");
                for (i, t) in self.threads.iter().enumerate() {
                    eprintln!(
                        "  [{i}] handle={:#x} state={} eip={:#010x} esp={:#010x} wait={:#x} stack={:#010x}",
                        t.handle, t.state, t.regs.eip, t.regs.esp, t.wait_handle, t.stack_base
                    );
                }
                eprintln!("cur_thread={}", self.cur_thread);
                let mut sp = self.regs.esp;
                eprint!("  current callstack:");
                for _ in 0..24 {
                    if let Ok(v) = self.mem.read_u32(sp) {
                        if v != 0 {
                            eprint!(" {v:#x}");
                        }
                    }
                    sp = sp.wrapping_add(4);
                }
                eprintln!();
            }
        }
        result
    }

    /// Chama um handler HLE: lê argumentos, executa e retorna (`stdcall`).
    /// `resolved` é o handler cacheado no slot do thunk (Fase 4): com
    /// ele, nenhum `resolve` roda no caminho quente; sem ele, resolve
    /// uma vez e guarda no slot (só em caso de sucesso).
    fn call_hle(
        &mut self,
        dll: &str,
        func: &str,
        thunk_eip: u32,
        resolved: Option<crate::thunks::ResolvedHle>,
    ) -> EmuResult<()> {
        // Métodos COM (`com:<kind>:<index>`)?
        if dll.eq_ignore_ascii_case("com") {
            return self.call_com(func);
        }
        let (handler, convention, stack_args) = match resolved {
            Some(r) => (r.handler, r.convention, r.stack_args),
            None => {
                let f =
                    self.hle
                        .resolve(dll, func)
                        .ok_or_else(|| EmuError::UnimplementedImport {
                            dll: dll.to_string(),
                            function: func.to_string(),
                        })?;
                let r = crate::thunks::ResolvedHle {
                    handler: f.handler,
                    convention: f.convention,
                    stack_args: f.stack_args,
                };
                self.thunks.set_resolved(thunk_eip, r);
                if self.thunk_cache_eip == thunk_eip {
                    if let Some(val) = self.thunk_cache_val.as_mut() {
                        val.2 = Some(r);
                    }
                }
                (r.handler, r.convention, r.stack_args)
            }
        };
        // O topo da pilha é o endereço de retorno.
        let ret = self.mem.read_u32(self.regs.esp)?;
        if self.hle_trace {
            let a0 = self
                .mem
                .read_u32(self.regs.esp.wrapping_add(4))
                .unwrap_or(0);
            let a1 = self
                .mem
                .read_u32(self.regs.esp.wrapping_add(8))
                .unwrap_or(0);
            if func == "RaiseException"
                || func == "UnhandledExceptionFilter"
                || func == "WaitForSingleObject"
            {
                eprintln!(
                    "        HLE-args {func}({a0:#x}, {a1:#x}) called_from={ret:#010x} esp={:#x}",
                    self.regs.esp
                );
            }
        }
        let value = handler(self)?;
        self.regs.eax = value;
        match convention {
            CallingConvention::Stdcall => {
                self.regs.esp = self.regs.esp.wrapping_add(4 + 4 * stack_args);
            }
            CallingConvention::Cdecl => {
                self.regs.esp = self.regs.esp.wrapping_add(4);
            }
            _ => {
                self.regs.esp = self.regs.esp.wrapping_add(4);
            }
        }
        self.regs.eip = ret;
        Ok(())
    }

    /// Despacha um método COM (`com:<kind>:<index>`).
    ///
    /// Há duas ABIs em jogo:
    /// - **D3D8 real (`__stdcall`)**: o `this` é o **primeiro argumento na
    ///   pilha** (`[esp+4]`), seguido dos argumentos do método. É o que os
    ///   jogos usam (cabeçalhos MSVC `STDMETHOD(THIS_ ...)`).
    /// - **`__thiscall`**: o `this` vem em `ecx` e os argumentos começam em
    ///   `[esp+4]` (é o que o PE de teste `tests/d3d8test.exe` usa).
    ///
    /// Detectamos a variante observando se `[esp+4]` é um objeto COM conhecido:
    /// nesse caso é `stdcall` (o `this` foi empilhado); senão, `thiscall`.
    /// Mnemônico da instrução em `eip` (primeiro byte opcode, agrupado).
    ///
    /// Usado pelo histograma `EMU_OPSTATS` para saber onde o JIT deve crescer.
    /// Agrupa pela forma do opcode para não explodir em milhares de entradas.
    fn current_mnemonic(&self) -> Option<String> {
        let mut b = [0u8; 1];
        self.mem.read(self.regs.eip, &mut b).ok()?;
        let op = b[0];
        // Detalhe SSE (diagnóstico): para `0F op2` e `66/F2/F3 0F op2`,
        // devolve `sse:<prefixo>_<op2>` em vez do agregado `two_byte` /
        // `op_66`, para rankear as ops SSE que dominam o fallback do JIT.
        if let Some(sse) = self.sse_mnemonic_detail(op) {
            return Some(sse);
        }
        // Detalhe 0F não-SSE: `two_byte:<op2>` (jcc rel32, SETCC,
        // MOVZX/MOVSX, IMUL, CMPXCHG, BT...). O agregado `two_byte` fica
        // só para o caso em que a leitura do op2 falha (fim de página).
        if let Some(two) = self.two_byte_mnemonic_detail(op) {
            return Some(two);
        }
        // Detalhe de grupos com ModRM: `f6:<sub>` / `f7:<sub>` / `80:<sub>`,
        // onde `sub` = campo reg do ModRM (0=TEST/ADD, 1=OR, 2=ADC/NOT,
        // 3=SBB/NEG, 4=AND/MUL, 5=SUB/IMUL, 6=XOR/DIV, 7=CMP/IDIV).
        if let Some(grp) = self.grp_mnemonic_detail(op) {
            return Some(grp);
        }
        if let Some(d) = self.detail_66_d9(op) {
            return Some(d);
        }
        Some(
            match op {
                0x50..=0x5F => {
                    if op < 0x58 {
                        "push_r32".to_string()
                    } else {
                        "pop_r32".to_string()
                    }
                }
                0x68 | 0x6A => "push_imm".to_string(),
                0xB8..=0xBF => "mov_r32_imm".to_string(),
                0x88..=0x8B => "mov_r_m".to_string(),
                0xC6 | 0xC7 => "mov_m_imm".to_string(),
                0x01 | 0x03 => "add".to_string(),
                0x29 | 0x2B => "sub".to_string(),
                0x39 | 0x3B => "cmp".to_string(),
                0x85 => "test".to_string(),
                0x31 | 0x33 => "xor".to_string(),
                0x21 | 0x23 => "and".to_string(),
                0x09 | 0x0B => "or".to_string(),
                0xC1 | 0xD1 | 0xD3 => "shift".to_string(),
                0x83 => "grp1_imm8".to_string(),
                0x81 => "grp1_imm32".to_string(),
                0xFF => "grp5_incdec_calljmp".to_string(),
                0xFE => "incdec8".to_string(),
                0x8F => "pop_rm".to_string(),
                0x8D => "lea".to_string(),
                0xE8 => "call_rel".to_string(),
                0xE9 | 0xEB => "jmp".to_string(),
                0x70..=0x7F => "jcc8".to_string(),
                0x0F => "two_byte".to_string(),
                0xC3 => "ret".to_string(),
                0xC2 => "ret_imm".to_string(),
                0xC9 => "leave".to_string(),
                0x90 => "nop".to_string(),
                0x84 => "test8".to_string(),
                0x38 | 0x3A => "cmp8".to_string(),
                0x86 | 0x87 => "xchg".to_string(),
                0x69 | 0x6B => "imul".to_string(),
                0xF7 => "grp3".to_string(),
                _ => format!("op_{op:02x}"),
            }
            .to_string(),
        )
    }

    /// Detalhe SSE para o histograma, ou `None` quando não é uma op SSE.
    ///
    /// Lê os bytes seguintes à instrução em `eip` (pode falhar no fim de
    /// página — aí o agregado continua valendo). O conjunto de op2 é o
    /// mesmo de `decode_sse()` em emu-cpu.
    fn sse_mnemonic_detail(&self, op: u8) -> Option<String> {
        let mut rest = [0u8; 2];
        let n = self
            .mem
            .read(self.regs.eip.wrapping_add(1), &mut rest)
            .map(|_| 2)
            .unwrap_or(0);
        let (prefix, op2) = match op {
            0x0F if n >= 1 => (None, rest[0]),
            0x66 | 0xF2 | 0xF3 if n >= 2 && rest[0] == 0x0F => (Some(op), rest[1]),
            _ => return None,
        };
        if !is_sse_op2(op2) {
            return None;
        }
        Some(match prefix {
            Some(p) => format!("sse:{p:02x}_{op2:02x}"),
            None => format!("sse:--_{op2:02x}"),
        })
    }

    /// Detalhe 0F não-SSE para o histograma, ou `None` quando não é `0F`.
    ///
    /// Só o caso sem prefixo (`0F op2`): com prefixo 66/F2/F3 a primeira
    /// byte lida é o prefixo e o agregado continua sendo `op_66`. As ops
    /// SSE já foram capturadas por `sse_mnemonic_detail` (que retorna
    /// `Some` para elas) — aqui só chegam os op2 não-SSE.
    fn two_byte_mnemonic_detail(&self, op: u8) -> Option<String> {
        if op != 0x0F {
            return None;
        }
        let mut op2 = [0u8; 1];
        self.mem
            .read(self.regs.eip.wrapping_add(1), &mut op2)
            .ok()?;
        Some(format!("two_byte:{:02x}", op2[0]))
    }

    /// Detalhe de grupo com ModRM para o histograma, ou `None`.
    ///
    /// Para `0xF6`/`0xF7` (grupo 3: TEST/NOT/NEG/MUL/IMUL/DIV/IDIV) e
    /// `0x80` (grupo 1 imediato 8 bits: ADD/OR/ADC/SBB/AND/SUB/XOR/CMP),
    /// devolve `<op>:<sub>` com `sub` = campo reg do ModRM. A leitura do
    /// ModRM pode falhar no fim de página — aí o agregado continua valendo.
    fn grp_mnemonic_detail(&self, op: u8) -> Option<String> {
        let tag = match op {
            0xF6 => "f6",
            0xF7 => "f7",
            0x80 => "80",
            _ => return None,
        };
        let mut modrm = [0u8; 1];
        self.mem
            .read(self.regs.eip.wrapping_add(1), &mut modrm)
            .ok()?;
        Some(format!("{tag}:{}", (modrm[0] >> 3) & 7))
    }

    /// Detalhe `d9:<modrm>` (forma registrador) / `d9m:<reg>` (memória) e
    /// `66:<op2>` / `66:0f<op2>`: rankeia quais formas x87/prefixo-66 caem
    /// no interpretador (diagnóstico EMU_OPSTATS, idem SSE/grupos).
    fn detail_66_d9(&self, op: u8) -> Option<String> {
        match op {
            0xD9 => {
                let mut b = [0u8; 1];
                self.mem.read(self.regs.eip.wrapping_add(1), &mut b).ok()?;
                let modrm = b[0];
                if modrm >> 6 == 3 {
                    Some(format!("d9:{modrm:02x}"))
                } else {
                    Some(format!("d9m:{}", (modrm >> 3) & 7))
                }
            }
            0x66 => {
                let mut rest = [0u8; 2];
                self.mem
                    .read(self.regs.eip.wrapping_add(1), &mut rest)
                    .ok()?;
                if rest[0] == 0x0F {
                    Some(format!("66:0f{:02x}", rest[1]))
                } else {
                    Some(format!("66:{:02x}", rest[0]))
                }
            }
            0xC0 | 0xD0 | 0xD2 => {
                // Shifts de 8 bits: detalha pelo reg do ModRM
                // (0=ROL,1=ROR,2=RCL,3=RCR,4=SHL,5=SHR,7=SAR).
                let mut b = [0u8; 1];
                self.mem.read(self.regs.eip.wrapping_add(1), &mut b).ok()?;
                Some(format!("{op:02x}:{}", (b[0] >> 3) & 7))
            }
            0xF2 | 0xF3 => {
                // So chega aqui quando o detalhe SSE devolveu None (ops
                // scalar/string nao detalhadas): rankeia o fallback.
                let mut rest = [0u8; 2];
                self.mem
                    .read(self.regs.eip.wrapping_add(1), &mut rest)
                    .ok()?;
                if rest[0] == 0x0F {
                    Some(format!("{op:02x}:0f{:02x}", rest[1]))
                } else {
                    Some(format!("{op:02x}:{:02x}", rest[0]))
                }
            }
            _ => None,
        }
    }

    /// Faz o dump do histograma de opcodes (chamado no fim do orçamento).
    pub fn dump_op_stats(&self) {
        if self.verify_jit {
            eprintln!(
                "[verify] comparados: pulados_por_escrita_mem={} noskip_snaps={} noskip_gap={} noskip_lite={} coletados={}",
                self.verify_skipped, self.verify_noskip_snaps, self.verify_noskip_gap, self.verify_lite_cmps, self.verify_collected
            );
        }
        if !self.op_stats.is_empty() {
            let mut v: Vec<_> = self.op_stats.iter().collect();
            v.sort_by(|a, b| b.1.cmp(a.1));
            eprintln!("--- histograma de instruções (interpretador) ---");
            for (name, count) in v.iter().take(30) {
                eprintln!("  {name:24} {count}");
            }
        }
        if self.prof_enabled {
            let (p_tr, p_nat, p_rb, p_fpu, p_regs) = self
                .jit
                .as_ref()
                .map(|j| j.prof_timings())
                .unwrap_or((0, 0, 0, 0, 0));
            let (p_res, (p_resf, p_ress), (p_bk, p_bkn, p_bkc)) = self
                .jit
                .as_ref()
                .map(|j| {
                    (
                        j.prof_resolve_ns(),
                        j.prof_resolve_split(),
                        j.prof_native_buckets(),
                    )
                })
                .unwrap_or((0, (0, 0), ([0; 5], [0; 5], [0; 5])));
            let wall = self.prof_wall0.elapsed().as_nanos() as u64;
            let accounted = self.prof_jit_ns + self.prof_interp_ns + self.prof_hle_ns;
            let gpu = self
                .gpu
                .as_ref()
                .map(|g| g.prof_timings())
                .unwrap_or_default();
            let s = |ns: u64| format!("{:.2}s", ns as f64 / 1e9);
            eprintln!(
                "[prof] wall={} jit={} (translate={} native={} runblock={} fpusync={} regsync={} resolve={} resf={} ress={} natbk={}/{}/{}/{}/{} natn={}/{}/{}/{}/{} natcov={}/{}/{}/{}/{}) interp={} hle={} loop_other={} loop_pre={} presched={} schedcall={} prethunk={} post={} glue={} emitres={} emitenq={} drawstate={}/{} iters={} thunk_hit={} watch={} recent={} timers={} gpu[{}]",
                s(wall),
                s(self.prof_jit_ns),
                s(p_tr),
                s(p_nat),
                s(p_rb),
                s(p_fpu),
                s(p_regs),
                s(p_res),
                s(p_resf),
                s(p_ress),
                s(p_bk[0]),
                s(p_bk[1]),
                s(p_bk[2]),
                s(p_bk[3]),
                s(p_bk[4]),
                p_bkn[0],
                p_bkn[1],
                p_bkn[2],
                p_bkn[3],
                p_bkn[4],
                p_bkc[0],
                p_bkc[1],
                p_bkc[2],
                p_bkc[3],
                p_bkc[4],
                s(self.prof_interp_ns),
                s(self.prof_hle_ns),
                s(wall.saturating_sub(accounted)),
                s(self.prof_loop_pre_ns),
                s(self.prof_pre_sched_ns),
                s(self.prof_pre_schedcall_ns),
                s(self.prof_pre_thunk_ns),
                s(self.prof_post_ns_raw * 1024),
                s(self.prof_interp_glue_ns_raw * 1024),
                s(self.prof_emit_resolve_ns),
                s(self.prof_emit_enqueue_ns),
                s(self.prof_draw_state_ns),
                self.prof_draw_state_calls,
                self.dbg_iters,
                self.dbg_thunk_hit,
                self.dbg_watch_iters,
                self.dbg_recent_writes,
                self.dbg_timer_calls,
                gpu
            );
            let mut by: Vec<_> = self.prof_hle_by_func.iter().collect();
            by.sort_by(|a, b| b.1 .1.cmp(&a.1 .1));
            for ((dll, func), (calls, ns)) in by.iter().take(15) {
                eprintln!(
                    "  [prof-hle] {:44} calls={calls} {:.2}s",
                    format!("{dll}!{func}"),
                    *ns as f64 / 1e9
                );
            }
            // Chamadas que pacem o loop / relógio do guest (diagnóstico
            // perf3, H5): quantas vezes o jogo dorme/espera/lê o relógio.
            // Não é top-15 por tempo (quase todas são baratas no host),
            // mas a CONTAGEM diz se o loop perde parede em waits — `Sleep`
            // aqui só avança o relógio virtual e cede a vez (sem sleep de
            // parede), então um nº alto não significa tempo parado.
            for needle in [
                "Sleep",
                "WaitForSingleObject",
                "WaitForMultipleObjects",
                "QueryPerformanceCounter",
                "QueryPerformanceFrequency",
                "timeGetTime",
                "GetTickCount",
                "PeekMessage",
                "GetMessage",
                "MsgWaitForMultipleObjects",
            ] {
                for ((dll, func), (calls, ns)) in self.prof_hle_by_func.iter() {
                    if func.contains(needle) {
                        eprintln!(
                            "  [prof-hle-pacing] {:44} calls={calls} {:.2}s",
                            format!("{dll}!{func}"),
                            *ns as f64 / 1e9
                        );
                    }
                }
            }
            // Mix estático de acessos explícitos à memória (todos os blocos
            // traduzidos): L/S + tamanho 4/1-2 + elegível à forma LDUR.
            if let Some(j) = self.jit.as_ref() {
                let m = j.mem_mix_stats();
                eprintln!(
                    "[memmix] L4ok={} L4no={} L12ok={} L12no={} S4ok={} S4no={} S12ok={} S12no={} Lidx={} Sidx={} codewords={} trinsn={}",
                    m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8], m[9],
                    j.code_words_total(),
                    j.translated_insn_total()
                );
                // Baldes LDR (só loads, diagnóstico perf3): disp positivo
                // grande por tamanho, e o que fica fora do imediato.
                eprintln!(
                    "[ldrmix] LDR4={} LDR2={} LDR1={} LPOS_NO={} LNEG={} LABS={}",
                    m[10], m[11], m[12], m[13], m[14], m[15]
                );
                // Baldes LNEG/LPOS_NO por cobertura do fold (diagnóstico
                // perf4 LNEG): FOLD = o `ADD`/`SUB` imediato cobre (disp
                // em [-0xFFFFFF, -257] ou (255, 0xFFFFFF]); FAR = além de
                // ±0xFFFFFF. `S*` = stores, `ZX_*` = movzx/movsx (ver
                // `Block::mem_mix`).
                eprintln!(
                    "[ldrmix2] LNEG_FOLD={} LNEG_FAR={} LPOS_FOLD={} LPOS_FAR={} SLNEG_FOLD={} SLNEG_FAR={} SLPOS_FOLD={} SLPOS_FAR={} ZX_LNEG_FOLD={} ZX_LNEG_FAR={} ZX_LPOS_FOLD={} ZX_LPOS_FAR={}",
                    m[28], m[29], m[30], m[31], m[32], m[33], m[34], m[35], m[36], m[37], m[38], m[39]
                );
                // Baldes LABS (diagnóstico perf3): loads absolutos por
                // faixa de `disp` × tamanho + stores absolutos por
                // tamanho (ver `Block::mem_mix`).
                eprintln!(
                    "[labshist] ABS4_NEG={} ABS4_R1={} ABS4_R2={} ABS4_R3={} ABS4_R4={} ABS12_NEG={} ABS12_R1={} ABS12_R2={} ABS12_R3={} ABS12_R4={} SABS4={} SABS12={}",
                    m[16], m[17], m[18], m[19], m[20], m[21], m[22], m[23],
                    m[24], m[25], m[26], m[27]
                );
                // Concentração dos loads absolutos (top 20 endereços
                // guest por nº de sítios — estático, não dinâmico).
                let mut labs: Vec<(u32, u64)> =
                    j.labs_addr_stats().iter().map(|(&a, &n)| (a, n)).collect();
                labs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                labs.truncate(20);
                let labs_s: Vec<String> =
                    labs.iter().map(|(a, n)| format!("0x{a:08x}x{n}")).collect();
                eprintln!(
                    "[labsaddrs] distinct={} top20={}",
                    j.labs_addr_stats().len(),
                    labs_s.join(" ")
                );
            }
            // `mmioOpenA`: achou o arquivo vs sintetizou WAV silencioso.
            let (mhit, msyn) = crate::mmio_open_stats();
            eprintln!("[mmio] open_hit={mhit} open_synth={msyn}");
            // Contagem dinâmica de acessos (`EMU_MEMCNT`, perf3): só
            // aparece com a env ligada e algum acesso contado.
            if let Some(j) = self.jit.as_ref() {
                let mc = j.memcnt_stats();
                if mc.iter().any(|&v| v != 0) {
                    eprintln!(
                        "[memcnt] L4={} L12={} S4={} S12={} total={}",
                        mc[0],
                        mc[1],
                        mc[2],
                        mc[3],
                        mc.iter().sum::<u64>()
                    );
                }
                // Contagem dinâmica de acessos absolutos (`EMU_MEMCNT`,
                // perf3 LABS): totais por tamanho e faixas de `disp`.
                let ma = j.memcnt_abs_stats();
                if ma.iter().any(|&v| v != 0) {
                    eprintln!(
                        "[memcnt2] LABS4={} LABS12={} SABS4={} SABS12={} total_abs={}",
                        ma[0],
                        ma[1],
                        ma[2],
                        ma[3],
                        ma.iter().sum::<u64>()
                    );
                }
                let mr = j.memcnt_rng_stats();
                let r4 = j.memcnt_r4_stat();
                if mr.iter().any(|&v| v != 0) || r4 != 0 {
                    eprintln!(
                        "[memcnt3] LABS_NEG={} LABS_R1={} LABS_R2={} LABS_R3={} LABS_R4={} total_labs={}",
                        mr[0],
                        mr[1],
                        mr[2],
                        mr[3],
                        r4,
                        mr.iter().sum::<u64>() + r4
                    );
                }
                // Histograma de execuções por bloco (`EMU_BLOCKHIST`,
                // perf4 icache): top 20 blocos + concentração. O total
                // de execuções é o nº de entradas em blocos (despachante
                // + cadeia); `codewords` aqui INCLUI as 7 palavras do
                // incremento por bloco (só existe com a env ligada).
                let bh = j.blockhist_stats();
                if !bh.is_empty() {
                    let total_exec: u64 = bh.iter().map(|b| b.3).sum();
                    let total_words: u64 = bh.iter().map(|b| (b.1 / 4) as u64).sum();
                    let exec_blocks = bh.iter().filter(|b| b.3 > 0).count();
                    let top10: u64 = bh.iter().take(10).map(|b| b.3).sum();
                    let top20: u64 = bh.iter().take(20).map(|b| b.3).sum();
                    let top_s: Vec<String> = bh
                        .iter()
                        .take(20)
                        .map(|(eip, len, insn, n, _)| format!("0x{eip:08x}x{n}w{}i{insn}", len / 4))
                        .collect();
                    eprintln!(
                        "[blockhist] blocks={} executed={} exec_total={} top10={} top20={} words={} top20={}",
                        bh.len(),
                        exec_blocks,
                        total_exec,
                        top10,
                        top20,
                        total_words,
                        top_s.join(" ")
                    );
                    // Histograma COMPLETO p/ análise de layout (perf4):
                    // um tripleto por bloco, ordenado por endereço de
                    // código: `0xPTRwWORDSxEXECS`. O analisador
                    // (out/perf4-icache/analyze.py) deriva daqui o span,
                    // as páginas e as linhas do conjunto quente.
                    let mut by_ptr: Vec<(u64, u32, u64)> = bh
                        .iter()
                        .map(|(_, len, _, n, ptr)| (*ptr, len / 4, *n))
                        .collect();
                    by_ptr.sort_by_key(|b| b.0);
                    let full_s: Vec<String> = by_ptr
                        .iter()
                        .map(|(ptr, w, n)| format!("0x{ptr:x}w{w}x{n}"))
                        .collect();
                    eprintln!("[blockhist-full] {}", full_s.join(" "));
                    // Perfil p/ o placement guiado (PGO, perf4): os 500
                    // eips mais executados — é o arquivo que
                    // `EMU_BLOCKHIST_HOT` lê p/ empacotar o conjunto
                    // quente em chunk(s) dedicado(s). O gerador
                    // (out/perf4-icache/mkprofile.py) extrai daqui.
                    let hot_s: Vec<String> = bh
                        .iter()
                        .take(500)
                        .map(|(eip, _, _, _, _)| format!("0x{eip:08x}"))
                        .collect();
                    eprintln!("[blockhist-hot] {}", hot_s.join(" "));
                }
                // Contagem dinâmica LNEG/LPOS_NO (`EMU_MEMCNT`, perf4
                // LNEG): FOLD = dentro do alcance do fold `ADD`/`SUB`
                // imediato; FAR = além de ±0xFFFFFF; `ZX_*` = movzx/movsx.
                let lf = j.memcnt_lneg_fold_stats();
                if lf.iter().any(|&v| v != 0) {
                    eprintln!(
                        "[memcnt4] LNEG_FOLD_L={} LPOS_FOLD_L={} LNEG_FOLD_S={} LPOS_FOLD_S={} total_fold={}",
                        lf[0],
                        lf[1],
                        lf[2],
                        lf[3],
                        lf.iter().sum::<u64>()
                    );
                }
                let lfar = j.memcnt_lneg_far_stats();
                if lfar.iter().any(|&v| v != 0) {
                    eprintln!(
                        "[memcnt5] LNEG_FAR_L={} LPOS_FAR_L={} LNEG_FAR_S={} LPOS_FAR_S={} total_far={}",
                        lfar[0],
                        lfar[1],
                        lfar[2],
                        lfar[3],
                        lfar.iter().sum::<u64>()
                    );
                }
                let zx = j.memcnt_zx_stats();
                if zx.iter().any(|&v| v != 0) {
                    eprintln!(
                        "[memcnt6] ZX_LNEG_FOLD={} ZX_LPOS_FOLD={} ZX_LNEG_FAR={} ZX_LPOS_FAR={} total_zx={}",
                        zx[0],
                        zx[1],
                        zx[2],
                        zx[3],
                        zx.iter().sum::<u64>()
                    );
                }
            }
        }
    }

    /// Resumo de progresso periódico (diagnóstico sem log por instrução).
    /// Registra o hash de estado da memória do guest (`EMU_STATE_HASH`).
    /// Uma linha de cabeçalho com o hash combinado de todas as páginas RW
    /// mapeadas + uma linha por página que mudou desde a amostra anterior
    /// (ou que apareceu/desapareceu do mapeamento). O `insn` é
    /// `self.instructions` (total desde o início, não o contador da
    /// chamada a `run()` — que zera a cada fatia no modo com janela), então
    /// amostras de runs diferentes alinham por ordinal (amostra k cobre
    /// [k*N, (k+1)*N)); o `insn` exato varia um pouco entre JIT e
    /// interpretador porque o JIT amostra na primeira fronteira de bloco
    /// após o múltiplo de N.
    pub fn log_state_hash(&mut self) {
        let executed = self.instructions;
        let pages = self.mem.mapped_page_list();
        // FNV-1a combinado sobre (página, hash) em ordem crescente de
        // página — um só número por amostra para achar o primeiro
        // intervalo divergente; os deltas abaixo dizem quais páginas.
        let mut combined: u64 = 0xcbf29ce484222325;
        let mut changed: Vec<(u32, u64)> = Vec::new();
        for &pg in &pages {
            let h = self.mem.hash_page(pg);
            combined ^= pg as u64;
            combined = combined.wrapping_mul(0x100000001b3);
            combined ^= h;
            combined = combined.wrapping_mul(0x100000001b3);
            match self.state_hash_cache.get(&pg) {
                Some(&old) if old == h => {}
                _ => {
                    self.state_hash_cache.insert(pg, h);
                    changed.push((pg, h));
                }
            }
        }
        // Páginas que estavam no cache e sumiram do mapeamento.
        let cached: Vec<u32> = self.state_hash_cache.keys().copied().collect();
        let mut gone: Vec<u32> = Vec::new();
        for pg in cached {
            if pages.binary_search(&pg).is_err() {
                self.state_hash_cache.remove(&pg);
                gone.push(pg);
            }
        }
        eprintln!(
            "[statehash] insn={executed} pages={} state={combined:016x} changed={}",
            pages.len(),
            changed.len()
        );
        for (pg, h) in changed {
            eprintln!(
                "[statehash] insn={executed} page={:#010x} h={h:016x}",
                pg * 0x1000
            );
        }
        for pg in gone {
            eprintln!(
                "[statehash] insn={executed} page={:#010x} h=UNMAPPED",
                pg * 0x1000
            );
        }
    }

    /// Despeja a memória pedida por `EMU_MEM_DUMP_AT` (uso único: tira
    /// os pedidos e despeja `len` bytes a partir de `addr` em
    /// hexadecimal). Não faz nada se nenhum dump estiver pendente (já
    /// disparou no loop).
    pub fn mem_dump_now(&mut self) {
        for (_, addr, len) in std::mem::take(&mut self.mem_dump_at) {
            self.dump_mem(addr, len);
        }
    }

    /// Despeja o estado x87 + registradores inteiros (`EMU_X87_DUMP_EIP`,
    /// rodada 9). No modo JIT, `self.interp.fpu` está sincronizado no fim
    /// de cada cadeia que tocou x87 (`array_to_fpu`), então num ponto de
    /// despacho o estado é o corrente; no interpretador é sempre corrente.
    pub fn dump_x87(&self) {
        let f = &self.interp.fpu;
        let mut sts = String::new();
        for i in 0..8u8 {
            sts.push_str(&format!(
                " st{}={:#018x}{}",
                i,
                f.st(i).to_bits(),
                if f.is_empty(i) { "E" } else { "" }
            ));
        }
        eprintln!(
            "[x87dump] insn={} eip={:#010x} top={} ctrl={:#06x} status={:#06x} eflags={:#010x} eax={:#010x} ecx={:#010x} edx={:#010x} ebx={:#010x} esp={:#010x} ebp={:#010x} esi={:#010x} edi={:#010x}{}",
            self.instructions,
            self.regs.eip,
            f.top,
            f.control,
            f.status,
            self.regs.eflags,
            self.regs.eax,
            self.regs.ecx,
            self.regs.edx,
            self.regs.ebx,
            self.regs.esp,
            self.regs.ebp,
            self.regs.esi,
            self.regs.edi,
            sts
        );
    }

    /// Despeja `len` bytes a partir de `addr` em hexadecimal (16 por
    /// linha). Usado pelos dois gatilhos de dump.
    pub fn dump_mem(&mut self, addr: u32, len: u32) {
        let mut buf = vec![0u8; len as usize];
        if self.mem.read(addr, &mut buf).is_ok() {
            eprintln!(
                "[memdump] insn={} eip={:#010x} addr={addr:#010x} len={len}",
                self.instructions, self.regs.eip
            );
            for (i, chunk) in buf.chunks(16).enumerate() {
                let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
                eprintln!(
                    "[memdump] {:#010x}: {}",
                    addr.wrapping_add((i * 16) as u32),
                    hex.join(" ")
                );
            }
        } else {
            eprintln!(
                "[memdump] insn={} eip={:#010x} addr={addr:#010x} len={len} FALHOU (leitura)",
                self.instructions, self.regs.eip
            );
        }
    }

    ///
    /// Mostra a thread principal, os contadores de render e quantas entradas no
    /// `trap_entry` ocorreram. Ajuda a ver o jogo progredir sem gerar GB de log.
    pub fn print_status(&mut self, executed: u64) {
        // threads[cur].regs pode estar defasado (save deferido): refresca
        // antes de imprimir eip/esp da thread corrente.
        self.save_cur_ctx();
        let t = &self.threads[self.cur_thread];
        // Diagnóstico do despachante de plugins: qual handler está no slot
        // `[0x62ac18+0x98]` (o id 0x0A da cena). Só aparece com `EMU_STATUS_EVERY`.
        let dd = self.mem.read_u32(0x62ac18).unwrap_or(0);
        let handler = self.mem.read_u32(dd.wrapping_add(0x98)).unwrap_or(0);
        // Caminha a lista encadeada de plugins: cada nó tem `[nó+0x9c]` = próximo
        // e `[nó+0xb8]`/`[nó+0xb4]` = id/função (layout observado no instalador).
        let trap = self
            .trap_entry
            .map(|t| (t, self.trap_hits))
            .unwrap_or((0, 0));
        eprintln!(
            "[status] insn={executed} thread={} eip={:#010x} esp={:#010x} frames={} clear={} present={} begin={} draws={} trap={:#010x}:{} dp70={} dp71={} dp72={} dp73={} emit={} dprim={} dstream={} dvb={} dnores={} dnogpu={} gpusub={} subnoib={} upbuf={} vbnz={} texc={} tlk={} tul={} gsl={} slk={} sul={} stex={} tss={} bl={} dtex={} tupl={} svs={} upsub={} upnofvf={} upfb={} updrop={} upgrow={} stw={} stv={} stp={} sto={} tfl={} svp={} gvp={} aclamp={}",
            self.cur_thread,
            t.regs.eip,
            t.regs.esp,
            self.frames,
            self.counters.clear,
            self.counters.present,
            self.counters.begin_scene,
            self.counters.draws,
            trap.0,
            trap.1,
            self.counters.draw_slot70,
            self.counters.draw_slot71,
            self.counters.draw_slot72,
            self.counters.draw_slot73,
            self.counters.draw_emit,
            self.counters.draw_drop_bad_prim,
            self.counters.draw_drop_no_stream,
            self.counters.draw_drop_vb_zero,
            self.counters.draw_drop_no_gpu_res,
            self.counters.draw_drop_no_gpu,
            self.counters.draw_submits,
            self.counters.draw_submit_no_ib,
            self.counters.draw_update_buf,
            self.counters.draw_first_vb_nonzero,
            self.counters.tex_create,
            self.counters.tex_lockrect,
            self.counters.tex_unlockrect,
            self.counters.tex_get_surface_level,
            self.counters.surf_lockrect,
            self.counters.surf_unlockrect,
            self.counters.set_texture,
            self.counters.tex_stage_state,
            self.counters.rs_blend_enable,
            self.counters.draw_tex_bound,
            self.counters.tex_uploads,
            self.counters.set_vertex_shader,
            self.counters.draw_up_submitted,
            self.counters.draw_up_no_fvf,
            self.counters.draw_up_fvf_fallback,
            self.counters.draw_up_drop,
            self.counters.draw_up_vb_grow,
            self.counters.set_transform_world,
            self.counters.set_transform_view,
            self.counters.set_transform_projection,
            self.counters.set_transform_other,
            self.counters.transform_fallback,
            self.counters.set_viewport,
            self.counters.get_viewport,
            self.antispiral_clamps,
        );
        let a06c = self.mem.read_u32(dd.wrapping_add(0x6c)).unwrap_or(0);
        let a044 = self.mem.read_u32(dd.wrapping_add(0x44)).unwrap_or(0);
        eprintln!(
            "[status] engine={dd:#010x} arr[0]={a044:#010x} arr[0x0a/scene]={a06c:#010x} arr[0x15/present]={handler:#010x}"
        );
        // Contadores de input DirectInput (`EMU_DI_STATS=1`): cadência de
        // `GetDeviceState` por tamanho + `Poll`, acumulados desde o boot.
        // A diferença entre duas linhas `[di]` dividida pelos frames do
        // intervalo dá as leituras por frame do jogo.
        if std::env::var("EMU_DI_STATS").is_ok() {
            let (g256, g272, g20, poll) = crate::d3d8::di_stats();
            eprintln!(
                "[di] insn={executed} frames={} gds256={g256} gds272={g272} gds20={g20} poll={poll}",
                self.frames
            );
        }
        // Dump da tabela de handlers do engine (`engine+0x44`, 8 bytes por
        // entrada: `{função, id}`) para ver quais estão registrados.
        {
            let mut line = String::from("[status] handlers:");
            for i in 0..0x1cu32 {
                let f = self
                    .mem
                    .read_u32(dd.wrapping_add(0x44 + i * 8))
                    .unwrap_or(0);
                let id = self
                    .mem
                    .read_u32(dd.wrapping_add(0x48 + i * 8))
                    .unwrap_or(0);
                if f != 0 {
                    line.push_str(&format!(" [{i}]={f:#x}/id{id:#x}"));
                }
            }
            eprintln!("{line}");
        }
        // Estado da cena/user32 do engine: `0x631f34` (estágio), `0x631f3c`
        // (ativo), `0x631f50` (foco), e o ponteiro de dispositivo `0x62ce78`.
        {
            let stage = self.mem.read_u32(0x631f34).unwrap_or(0);
            let active = self.mem.read_u32(0x631f3c).unwrap_or(0);
            let focus = self.mem.read_u32(0x631f50).unwrap_or(0);
            let dev = self.mem.read_u32(0x62ce78).unwrap_or(0);
            let swap = self.mem.read_u32(0x62ceac).unwrap_or(0);
            // Modo atual da máquina de estados do jogo (poke alvo) e os dois
            // gates do dispatch de Present (0x462720).
            let mode = self.mem.read_u32(0x62a2f8).unwrap_or(0);
            let g1 = self.mem.read_u32(0x606c68).unwrap_or(0);
            let g2 = self.mem.read_u32(0x62a524).unwrap_or(0);
            eprintln!(
                "[status] scene stage={stage:#x} active={active:#x} focus={focus:#x} dev={dev:#x} begin_pending={swap:#x} mode={mode:#x} gates({g1:#x},{g2:#x})"
            );
            let a = self.mem.read_u32(0x632258).unwrap_or(0);
            let b = self.mem.read_u32(0x60b078).unwrap_or(0);
            let c = self.mem.read_u32(0x60b07c).unwrap_or(0);
            let hwnd = self.mem.read_u32(0x62ce74).unwrap_or(0);
            eprintln!("[status] scene2 act_arg={a:#x} b078={b:#x} b07c={c:#x} hwnd={hwnd:#x}");
            // Hooks de mensagem do engine (usados no WndProc) e a base do mundo.
            let h1 = self.mem.read_u32(0x5ca218).unwrap_or(0);
            let h2 = self.mem.read_u32(0x5ca21c).unwrap_or(0);
            let h3 = self.mem.read_u32(0x5ca20c).unwrap_or(0);
            let world = self.mem.read_u32(0x631f00).unwrap_or(0);
            eprintln!(
                "[status] hooks 5ca218={h1:#x} 5ca21c={h2:#x} 5ca20c={h3:#x} world(0x631f00)={world:#x}"
            );
            // Fila de mensagens / janela: a ativação (WM_ACTIVATE) é injetada no
            // primeiro `.stream`. Se a janela nunca fica ativa, o jogo apresenta
            // sem desenhar (active=0).
            eprintln!(
                "[status] msg pending_hwnd={:?} activate_done={} queue_len={} main_hwnd={:#x}",
                self.pending_activate_hwnd,
                self.pending_activate_done,
                self.msg_queue.len(),
                self.main_hwnd
            );
        }
        if !self.trap_points.is_empty() {
            let mut line = String::from("[status] traps:");
            for (a, n) in &self.trap_points {
                line.push_str(&format!(" {a:#010x}={n}"));
            }
            eprintln!("{line}");
        }
        if let Some(jit) = &self.jit {
            eprintln!(
                "[status] jit blocks={} avg_insn={:.2} dispatches={} resolves={} refuse_ee={} patches={} retpatch={} x87unp={} dynexit={} nocache={} rfast={} fpusync={} fpuentry={} fpuchain={} sset={} nulls={}/{}/{}",
                jit.block_count(),
                jit.average_insn_per_block(),
                jit.dispatch_count(),
                jit.resolve_stats().0,
                jit.resolve_stats().1,
                jit.resolve_stats().2,
                jit.resolve_ret_patches(),
                jit.resolve_stats().3,
                jit.resolve_stats().4,
                jit.resolve_stats().5,
                jit.resolve_stats().6,
                jit.fpu_sync_stats().0,
                jit.fpu_sync_stats().1,
                jit.fpu_sync_stats().2,
                jit.fpu_sync_stats().3,
                jit.resolve_stats().7,
                jit.resolve_stats().8,
                jit.resolve_stats().9
            );
        }
        if let Some(jit) = &self.jit {
            let d = jit.resolve_decomp();
            let (rse, rsx) = jit.regsync_split();
            let (dis, unp) = jit.discard_stats();
            eprintln!(
                "[status] jit-dispatch disp_ra={} res_fast_null={} res_refuse_fk={} res_slow_regalloc={} res_slow_first={} res_slow_collide={} res_slow_epoch={} res_target_x87={} res_patch_oor={} regsync_entry_ns={} regsync_exit_ns={} discard_epoch={} unpatch_restored={}",
                d.8, d.0, d.1, d.2, d.3, d.4, d.5, d.6, d.7, rse, rsx, dis, unp
            );
            let ev = jit.eviction_stats();
            eprintln!(
                "[status] jit-evict evictions={} evicted={} live={} dead={}",
                ev.0, ev.1, ev.2, ev.3
            );
            let k = jit.resolve_fast_kinds();
            let w = jit.resolve_fast_words();
            eprintln!(
                "[status] jit-fast fast_refuse={} fast_dyn={} fast_regalloc={} fast_x87poison={} fast_patched={} fast_ok={} word_setup={} word_patched={} word_other={}",
                k.0, k.1, k.2, k.3, k.4, k.5, w.0, w.1, w.2
            );
        }
        eprintln!(
            "[status] upload_zero_copy={} upload_zero_copy_bytes={}",
            self.counters.upload_zero_copy, self.counters.upload_zero_copy_bytes
        );
        // Amostragem de EIP: top 12 por thread (diagnóstico de loops quentes).
        // Mostra o DELTA desde o último status (e zera) — assim a última linha
        // reflete a janela atual, não o run inteiro.
        if !self.eip_hist.is_empty() {
            let mut v: Vec<((u32, u32), u64)> = self.eip_hist.drain().collect();
            v.sort_by_key(|(_, c)| !c);
            let mut line = String::from("[status] eips:");
            for ((tid, eip), count) in v.iter().take(12) {
                line.push_str(&format!(" t{tid}:{eip:#x}={count}"));
            }
            eprintln!("{line}");
        }
        if !self.ret_hist.is_empty() {
            let mut v: Vec<((u32, u32), u64)> = self.ret_hist.drain().collect();
            v.sort_by_key(|(_, c)| !c);
            let mut line = String::from("[status] rets:");
            for ((tid, r), count) in v.iter().take(10) {
                line.push_str(&format!(" t{tid}:{r:#x}={count}"));
            }
            eprintln!("{line}");
        }
        if !self.frame_hist.is_empty() {
            let mut v: Vec<((u32, u32), u64)> = self.frame_hist.drain().collect();
            v.sort_by_key(|(_, c)| !c);
            let mut line = String::from("[status] frames:");
            for ((tid, f), count) in v.iter().take(10) {
                line.push_str(&format!(" t{tid}:{f:#x}={count}"));
            }
            eprintln!("{line}");
        }
        // Retornos dos Present (diagnóstico EMU_PRESENT_RET): acumulado.
        if !self.present_ret_hist.is_empty() {
            let mut v: Vec<(u32, u64)> = self
                .present_ret_hist
                .iter()
                .map(|(k, c)| (*k, *c))
                .collect();
            v.sort_by_key(|(_, c)| !c);
            let mut line = String::from("[status] prests:");
            for (r, count) in v.iter().take(8) {
                line.push_str(&format!(" {r:#x}={count}"));
            }
            eprintln!("{line}");
        }
        // Estado de todas as threads (eip/state/espera) — vê quem está bloqueado.
        {
            let mut line = String::from("[status] threads:");
            for (i, t) in self.threads.iter().enumerate() {
                let cur = i == self.cur_thread;
                let eip = if cur { self.regs.eip } else { t.regs.eip };
                line.push_str(&format!(
                    " [{}]{} eip={eip:#x} st={} wait={:#x}",
                    i,
                    if cur { "*" } else { "" },
                    t.state,
                    t.wait_handle
                ));
            }
            eprintln!("{line}");
        }
        // Diagnóstico de fuga de memória (F12 Bob Esponja): heap vivo vs
        // livre + objetos COM vivos por tipo (refcount>0) + HeapAlloc/Free.
        // `live` soma `alloc_sizes` (blocos vivos); `free` soma a free-list.
        // Se `live` cresce sem parar, algo aloca sem liberar; se `live` é
        // plano mas o cursor cresce, é fragmentação da free-list.
        let live_bytes: u64 = self.alloc_sizes.values().map(|&s| s as u64).sum();
        let free_bytes: u64 = self.free_blocks.values().map(|&s| s as u64).sum();
        let mut live_com: std::collections::HashMap<&str, u64> = std::collections::HashMap::new();
        for o in &self.com.objects {
            if o.refcount > 0 {
                *live_com.entry(o.kind).or_default() += 1;
            }
        }
        let mut kinds: Vec<(&str, u64)> = live_com.into_iter().collect();
        kinds.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        let kinds_s = kinds
            .iter()
            .take(6)
            .map(|(k, n)| format!("{k}:{n}"))
            .collect::<Vec<_>>()
            .join(",");
        // Histograma de tamanhos dos blocos vivos (F12): os 8 maiores
        // tamanhos por bytes totais — diz O QUE segura o heap vivo.
        let mut by_size: std::collections::HashMap<u32, (u64, u64)> =
            std::collections::HashMap::new();
        for &s in self.alloc_sizes.values() {
            let e = by_size.entry(s).or_default();
            e.0 += 1;
            e.1 += s as u64;
        }
        let mut sizes: Vec<(u32, u64, u64)> =
            by_size.into_iter().map(|(s, (n, b))| (s, n, b)).collect();
        sizes.sort_by(|a, b| b.2.cmp(&a.2).then(b.0.cmp(&a.0)));
        let hist_s = sizes
            .iter()
            .take(8)
            .map(|(s, n, b)| format!("{s}B:{n}x/{}KiB", b / 1024))
            .collect::<Vec<_>>()
            .join(",");
        // Bits de textura (vivos + zumbis com refcount 0 — o `Release`
        // centralizado só zera o refcount e NÃO liberta `data[6]`; ver
        // `d3d_device_create_texture`). Se `texbits` domina `live`, o
        // vazamento é nosso (falta libertar no Release).
        let mut tex_bits: u64 = 0;
        let mut tex_n: u64 = 0;
        let mut tex_live_bits: u64 = 0;
        for o in &self.com.objects {
            if matches!(
                o.kind,
                "IDirect3DTexture8" | "IDirect3DVolumeTexture8" | "IDirect3DCubeTexture8"
            ) {
                let sz = o.data.get(7).copied().unwrap_or(0) as u64;
                tex_bits += sz;
                tex_n += 1;
                if o.refcount > 0 {
                    tex_live_bits += sz;
                }
            }
        }
        eprintln!(
            "[status] heap hist live_top={} texbits={} KiB/{} tex (vivos {} KiB) lockrect_buf={} KiB",
            hist_s,
            tex_bits / 1024,
            tex_n,
            tex_live_bits / 1024,
            self.d3d8_lockrect_capacity / 1024
        );
        eprintln!(
            "[status] heap usado={} KiB de 512 MiB (cursor={:#x}) com_objects={} live={} KiB/{} blocos free={} KiB/{} blocos heapalloc={}/{} KiB heapfree={}/{} KiB livecom={}",
            self.heap_cursor.saturating_sub(0x2000_0000) / 1024,
            self.heap_cursor,
            self.com.objects.len(),
            live_bytes / 1024,
            self.alloc_sizes.len(),
            free_bytes / 1024,
            self.free_blocks.len(),
            emu_win32_core::HEAP_ALLOC_CALLS.load(std::sync::atomic::Ordering::Relaxed),
            emu_win32_core::HEAP_ALLOC_BYTES.load(std::sync::atomic::Ordering::Relaxed) / 1024,
            emu_win32_core::HEAP_FREE_CALLS.load(std::sync::atomic::Ordering::Relaxed),
            emu_win32_core::HEAP_FREE_BYTES.load(std::sync::atomic::Ordering::Relaxed) / 1024,
            kinds_s
        );
    }

    fn call_com(&mut self, func: &str) -> EmuResult<()> {
        let esp_in = self.regs.esp;
        let (kind, index) = func
            .rsplit_once(':')
            .ok_or_else(|| EmuError::Internal(format!("método COM inválido: {func}")))?;
        let index: usize = index
            .parse()
            .map_err(|_| EmuError::Internal(format!("índice COM inválido: {func}")))?;
        let ret = self.mem.read_u32(self.regs.esp)?;
        // Primeiro slot depois do retorno. É o `this` (stdcall) ou o
        // arg0 (thiscall) — mas numa thiscall de 0 args ele NÃO EXISTE:
        // `[esp+4]` já é o topo da pilha (0x200000, não mapeado). Ler
        // com `?` daria fault (`falha de memória em 0x00200000`) no
        // BeginScene do d3d8test (0 args, pilha rasa) — mesmo fault do
        // loop de args abaixo, um slot depois. 0 nunca é um objeto COM
        // (`by_this(0)` é None), então o clamp só diz "não é objeto",
        // que é a resposta certa para um arg0 inexistente; e `[esp+4]`
        // fora da pilha implica NOT stdcall (o `this` empilhado sempre
        // existe), então a heurística abaixo cai no thiscall. O `ret`
        // acima continua com `?`: o `call` acabou de empilhá-lo.
        let first = self
            .mem
            .read_u32(self.regs.esp.wrapping_add(4))
            .unwrap_or(0);
        let ecx_is_obj = self.com.by_this(self.regs.ecx).is_some();
        let first_is_obj = self.com.by_this(first).is_some();
        // `stdcall` (D3D8 real): o `this` foi empilhado como 1º argumento. O
        // compilador às vezes também deixa o mesmo `this` em `ecx`, então tratar
        // `ecx == [esp+4]` como `stdcall` evita falso `thiscall`.
        //
        // Mas "é objeto COM?" não basta para decidir: o `ecx` pode conter
        // OUTRO objeto COM (ex.: a textura passada como argumento de
        // `SetTexture`), e aí o heurístico antigo classificava um `stdcall`
        // como `thiscall` — usava o `this` errado e limpava 1 argumento a
        // menos, deixando a pilha 4 bytes deslocada e fazendo o `ret` do
        // chamador pular para 0 (Antz após o logo, helper 0x4fc6f0).
        // Decisão pelo slot da vtable: o thunk executado (`eip` atual) veio
        // do slot `index` da vtable do `this` real, então `[this]` aponta
        // para uma vtable cujo slot `index` É este thunk. Testa os dois
        // candidatos e só cai no heurístico antigo se nenhum bater.
        let thunk_eip = self.regs.eip;
        let slot_matches = |obj: u32| -> bool {
            self.com.by_this(obj).is_some()
                && self
                    .mem
                    .read_u32(obj)
                    .map(|vt| {
                        self.mem
                            .read_u32(vt.wrapping_add(index as u32 * 4))
                            .map(|slot| slot == thunk_eip)
                            .unwrap_or(false)
                    })
                    .unwrap_or(false)
        };
        let first_matches = slot_matches(first);
        let ecx_matches = slot_matches(self.regs.ecx);
        let this_on_stack = if first_matches && ecx_matches {
            // Ambos batem (dois objetos do mesmo tipo): ambíguo. O D3D8 —
            // o maior usuário de COM aqui — é `stdcall`, então prefere a
            // pilha. Quando é o mesmo objeto (`first == ecx`) dá no mesmo.
            true
        } else if first_matches {
            true
        } else if ecx_matches {
            false
        } else {
            first_is_obj && (!ecx_is_obj || first == self.regs.ecx)
        };
        let (this, arg_base) = if this_on_stack {
            (first, self.regs.esp.wrapping_add(8))
        } else {
            (self.regs.ecx, self.regs.esp.wrapping_add(4))
        };
        // Argumentos do método (arg0 = arg_base).
        // Lê 8 slots incondicionalmente — mas só os `n` primeiros são
        // args reais, e o `n` só é conhecido DEPOIS do dispatch (que
        // recebe `&args`). Se `esp` está perto do topo da pilha mapeada
        // (0x200000), os slots além do topo não existem: o chamador
        // nunca os empilhou e o método nunca os lê (o dispatch só usa
        // `args[0..n]`). Ler com `?` aqui daria fault (`falha de memória
        // em 0x00200000 (Read)`) num programa que chama COM com a pilha
        // rasa — ex.: o d3d8test genérico: CreateDevice com 6 args,
        // `args[6]` cai em 0x200000. Slots fora da pilha mapeada viram
        // 0; os args reais (sempre dentro da pilha, porque o chamador
        // os empilhou) não mudam.
        // (Ler só `n` args exigiria uma tabela estática (kind, índice)
        // → n paralela ao dispatch — grande e propensa a divergir — e
        // auditar todos os handlers, escritos assumindo `args[0..8]`
        // populado. O clamp é o fix mínimo e seguro. O `ret` e o `this`
        // acima continuam com `?`: sem endereço de retorno e sem `this`
        // a chamada é inválida de verdade e DEVE falhar alto.)
        let mut args = [0u32; 8];
        for (i, a) in args.iter_mut().enumerate() {
            *a = self
                .mem
                .read_u32(arg_base.wrapping_add(4 * i as u32))
                .unwrap_or(0);
        }
        // `IMalloc` (ole32!CoGetMalloc): o dispatch vive em
        // `crate::imalloc` — NÃO em `d3d8::dispatch` (o `d3d8.rs` é
        // território do agente do Antz; ver
        // out/validate-render/cogetmalloc-findings.md). O handler de lá
        // implementa AddRef/Release com o mesmo refcount v2 do handler
        // central do `d3d8::dispatch` (só decrementa, nunca remove o
        // objeto do registro).
        let (result, n) = if kind == "IMalloc" {
            crate::imalloc::dispatch(self, index, this, &args)?
        } else if matches!(
            kind,
            "IDirectDraw"
                | "IDirectDraw2"
                | "IDirectDraw3"
                | "IDirectDraw4"
                | "IDirectDraw7"
                | "IDirectDrawSurface7"
                | "IDirectDrawClipper"
                | "IDirectDrawPalette"
        ) {
            // DirectDraw mínimo (ddraw.rs): dispatch próprio, como o IMalloc.
            crate::ddraw::dispatch(self, kind, index, this, &args)?
        } else if matches!(
            kind,
            "IDirectMusicPerformance8"
                | "IDirectMusicLoader8"
                | "IDirectMusicSegment8"
                | "IDirectMusicAudioPath"
        ) {
            crate::dmusic::dispatch(self, kind, index, this, &args)?
        } else {
            crate::d3d8::dispatch(self, kind, index, this, &args)?
        };
        if self.trace || self.hle_trace {
            eprintln!(
                "       com {kind}:{index} this={this:#010x} this_on_stack={this_on_stack} caller={ret:#010x} esp_in={esp_in:#x} args={:08x?} -> eax={result:#010x} clean={n} esp_out={:#x}",
                args,
                esp_in.wrapping_add(4 + 4 * (if this_on_stack { 1 + n } else { n }))
            );
        }
        if self.trace {
            let vtable = self.mem.read_u32(this).unwrap_or(0);
            let mut vt = [0u32; 8];
            for (i, v) in vt.iter_mut().enumerate() {
                *v = self
                    .mem
                    .read_u32(vtable.wrapping_add(4 * i as u32))
                    .unwrap_or(0);
            }
            eprintln!("         [dump] this={this:#010x} vtable={vtable:#010x} vt[0..8]={vt:08x?}");
        }
        self.regs.eax = result;
        // Limpa os argumentos do método (stdcall). Na variante `stdcall` o `this`
        // empilhado também é limpo pelo chamador? Não: no `stdcall` o próprio
        // método limpa tudo, inclusive o `this`.
        let cleaned = if this_on_stack { 1 + n } else { n };
        self.regs.esp = self.regs.esp.wrapping_add(4 + 4 * cleaned);
        self.regs.eip = ret;
        Ok(())
    }

    /// Abre (ou cria) uma chave de registro.
    /// Inicializa chaves conhecidas a partir da seed e carrega a
    /// persistência (se `registry_path` definido) por cima dela.
    fn init_registry(&mut self) {
        let keys: Vec<String> = self.registry.keys().cloned().collect();
        for k in keys {
            // chave do valor = caminho\valor; registra os prefixos.
            if let Some(pos) = k.rfind('\\') {
                self.registry_add_key(&k[..pos]);
            }
        }
        self.registry_add_key("Software");
        // Caixa de exibição da seed (a busca segue case-insensitive).
        for (lower, display) in [
            ("software", "Software"),
            ("software\\activision", "Software\\Activision"),
            (
                "software\\activision\\madagascar",
                "Software\\Activision\\Madagascar",
            ),
            (
                "software\\activision\\madagascar\\settings",
                "Software\\Activision\\Madagascar\\Settings",
            ),
            (
                "software\\empire interactive",
                "Software\\Empire Interactive",
            ),
            (
                "software\\empire interactive\\antz extreme racing",
                "Software\\Empire Interactive\\antz extreme racing",
            ),
        ] {
            self.registry_key_case
                .insert(lower.to_string(), display.to_string());
        }
        self.registry_value_case.insert(
            "software\\empire interactive\\antz extreme racing\\cdroot".to_string(),
            "CDroot".to_string(),
        );
        if let Some(path) = self.registry_path.clone() {
            self.registry_load(&path);
        }
    }

    /// Define o arquivo de persistência e carrega o que houver nele
    /// (JNI: diretório gravável do jogo; CLI: EMU_REGISTRY_FILE).
    pub fn set_registry_path(&mut self, path: std::path::PathBuf) {
        self.registry_load(&path);
        self.registry_path = Some(path);
    }

    /// Registra a chave (e prefixos) preservando a caixa de exibição
    /// da primeira criação; a busca é sempre pelo caminho minúsculo.
    fn registry_add_key(&mut self, path: &str) {
        let path = path.trim_matches('\\');
        if path.is_empty() {
            return;
        }
        let mut lower = String::new();
        let mut display = String::new();
        for part in path.split('\\') {
            if part.is_empty() {
                continue;
            }
            if !lower.is_empty() {
                lower.push('\\');
                display.push('\\');
            }
            lower.push_str(&part.to_ascii_lowercase());
            display.push_str(part);
            self.registry_keys.insert(lower.clone());
            self.registry_key_case
                .entry(lower.clone())
                .or_insert_with(|| display.clone());
        }
    }

    /// Chave interna de um valor: `caminho\\valor` minúsculo
    /// (caminho vazio = raiz; nome vazio = valor padrão).
    fn registry_value_key(path: &str, name: &str) -> String {
        let name = name.to_ascii_lowercase();
        if path.is_empty() {
            format!("\\{name}")
        } else {
            format!("{path}\\{name}")
        }
    }

    fn registry_key_exists(&self, path: &str) -> bool {
        let path = path.trim_matches('\\').to_ascii_lowercase();
        if path.is_empty() {
            return true;
        }
        if self.registry_keys.contains(&path) {
            return true;
        }
        // Valor ou subchave sob o caminho também prova existência.
        let prefix = format!("{path}\\");
        self.registry.keys().any(|k| k.starts_with(&prefix))
            || self.registry_keys.iter().any(|k| k.starts_with(&prefix))
    }

    fn registry_load(&mut self, path: &std::path::Path) {
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        for line in text.lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            match parts.as_slice() {
                // K leva o caminho com caixa de exibição (arquivos
                // antigos levavam minúsculo: caixa = minúsculo).
                ["K", key] => self.registry_add_key(key),
                ["V", key, ty, hex] | ["V", key, ty, hex, _] => {
                    let ty: u32 = ty.parse().unwrap_or(1);
                    let bytes: Vec<u8> = (0..hex.len())
                        .step_by(2)
                        .filter_map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
                        .collect();
                    let key = key.to_ascii_lowercase();
                    if let Some(pos) = key.rfind('\\') {
                        self.registry_add_key(&key[..pos]);
                    }
                    if let Some(display) = parts.get(4) {
                        if !display.is_empty() {
                            self.registry_value_case
                                .entry(key.clone())
                                .or_insert_with(|| display.to_string());
                        }
                    }
                    self.registry.insert(key, (ty, bytes));
                }
                _ => {}
            }
        }
    }

    fn registry_save(&self) {
        let Some(path) = &self.registry_path else {
            return;
        };
        let mut out = String::new();
        let mut keys: Vec<&String> = self.registry_keys.iter().collect();
        keys.sort();
        for k in keys {
            let display = self.registry_key_case.get(k).unwrap_or(k);
            out.push_str(&format!("K\t{display}\n"));
        }
        let mut vals: Vec<(&String, &(u32, Vec<u8>))> = self.registry.iter().collect();
        vals.sort_by(|a, b| a.0.cmp(b.0));
        for (k, (ty, bytes)) in vals {
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            let display = self
                .registry_value_case
                .get(k)
                .map(|d| d.as_str())
                .unwrap_or("");
            out.push_str(&format!("V\t{k}\t{ty}\t{hex}\t{display}\n"));
        }
        // Escrita atômica simples: tmp + rename no mesmo diretório.
        let tmp = path.with_extension("dat.tmp");
        if std::fs::write(&tmp, out).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }

    /// Abre uma chave: com `create=false`, chave ausente devolve 0
    /// (o handler traduz para ERROR_FILE_NOT_FOUND — ACHADO-037).
    pub fn registry_open_impl(&mut self, path: &str, create: bool) -> u32 {
        let lower = path.trim_matches('\\').to_ascii_lowercase();
        if create {
            self.registry_add_key(path);
            self.registry_save();
        } else if !self.registry_key_exists(&lower) {
            return 0;
        } else {
            // Registra a caixa se ainda não houver (primeira vence).
            self.registry_add_key(path);
        }
        // Handle NOVO por abertura: fechar um não invalida o outro
        // (antes o mesmo handle era devolvido e um RegCloseKey
        // quebrava todos os detentores).
        let h = self.next_reg_handle;
        self.next_reg_handle += 4;
        self.registry_handles.push((h, lower));
        h
    }

    /// Escreve bytes no stdout de diagnóstico.
    pub fn write_stdout(&mut self, bytes: &[u8]) {
        self.stdout.extend_from_slice(bytes);
        if self.echo_stdout {
            use std::io::Write;
            let _ = std::io::stdout().write_all(bytes);
        }
    }

    /// Memória do guest (acesso direto).
    pub fn memory(&mut self) -> &mut GuestArena {
        &mut self.mem
    }

    /// Tenta despachar uma exceção com `code` pelos handlers SEH instalados
    /// (cadeia `fs:[0]`). Devolve `true` se um handler capturou.
    fn dispatch_exception(&mut self, code: u32) -> bool {
        self.dispatch_exception_info(code, &[])
    }

    /// Como `dispatch_exception`, com `ExceptionInformation` completo
    /// no EXCEPTION_RECORD (ACHADO-007: AV leva [read/write, endereço]).
    fn dispatch_exception_info(&mut self, code: u32, info: &[u32]) -> bool {
        let fsb = self.regs.fs_base;
        let mut seh = match self.mem.read_u32(fsb) {
            Ok(v) if v != 0xFFFF_FFFF && v != 0 => v,
            _ => return false,
        };
        for _ in 0..8 {
            let prev = self.mem.read_u32(seh).unwrap_or(0xFFFF_FFFF);
            let handler = self.mem.read_u32(seh.wrapping_add(4)).unwrap_or(0);
            if handler != 0 {
                let base = self.regs.esp.wrapping_sub(0x800) & !0xF;
                let exc = base;
                let ctx = exc + 0x40;
                let _ = self.mem.write_u32(exc, code);
                let _ = self.mem.write_u32(exc + 4, 0);
                let _ = self.mem.write_u32(exc + 8, 0);
                let _ = self.mem.write_u32(exc + 12, self.fault_eip);
                let _ = self.mem.write_u32(exc + 16, info.len().min(15) as u32);
                for (i, v) in info.iter().take(15).enumerate() {
                    let _ = self.mem.write_u32(exc + 20 + (i as u32) * 4, *v);
                }
                // Zera o CONTEXT inteiro num unico write (179 writes de
                // 4 bytes pagavam verificacao de pagina por palavra).
                static ZEROS: [u8; 0x2cc] = [0u8; 0x2cc];
                let _ = self.mem.write(ctx, &ZEROS);
                // CONTEXT x86 (offsets após ContextFlags):
                // Edi=0x9C Esi=0xA0 Ebx=0xA4 Edx=0xA8 Ecx=0xAC Eax=0xB0
                // Ebp=0xB4 Eip=0xB8 SegCs=0xBC EFlags=0xC0 Esp=0xC4 SegSs=0xC8
                let (eax, ecx, edx, ebx, esi, edi) = (
                    self.regs.eax,
                    self.regs.ecx,
                    self.regs.edx,
                    self.regs.ebx,
                    self.regs.esi,
                    self.regs.edi,
                );
                let (ebp, eip, eflags, esp) = (
                    self.regs.ebp,
                    self.regs.eip,
                    self.regs.eflags,
                    self.regs.esp,
                );
                let _ = self.mem.write_u32(ctx + 0x9C, edi);
                let _ = self.mem.write_u32(ctx + 0xA0, esi);
                let _ = self.mem.write_u32(ctx + 0xA4, ebx);
                let _ = self.mem.write_u32(ctx + 0xA8, edx);
                let _ = self.mem.write_u32(ctx + 0xAC, ecx);
                let _ = self.mem.write_u32(ctx + 0xB0, eax);
                let _ = self.mem.write_u32(ctx + 0xB4, ebp);
                let _ = self.mem.write_u32(ctx + 0xB8, eip);
                let _ = self.mem.write_u32(ctx + 0xC0, eflags);
                let _ = self.mem.write_u32(ctx + 0xC4, esp);
                let disp = ctx + 0x2cc;
                let _ = self.mem.write_u32(disp, 0);
                if self.seh_trace {
                    eprintln!("[seh] code={code:#x} handler={handler:#x} frame={seh:#x}");
                }
                // Chama o handler via `call_guest` (pode chamar de volta o HLE).
                // - ret 0 (ExceptionContinueExecution): retoma no Context.Eip
                //   (um filtro devolveu CONTINUE_EXECUTION; o handler pode ter
                //   avançado o eip para pular a instrução que falhou).
                // - ret 1 (ExceptionContinueSearch) + ContextRecord com eip
                //   novo: o handler achou o __except (`_except_handler3`
                //   escreve o endereço do handler em Context.Eip e o ebp do
                //   frame em Context.Ebp) e o fluxo vai para lá.
                // - qualquer outro valor / falha na chamada: continua a busca
                //   no próximo frame.
                let eip_before = self.regs.eip;
                match self.call_guest(handler, &[exc, seh, ctx, disp]) {
                    Ok(0) => {
                        let new_eip = self.mem.read_u32(ctx + 0xB8).unwrap_or(0);
                        if new_eip != 0 {
                            self.regs.eip = new_eip;
                        }
                        return true;
                    }
                    Ok(1) => {
                        let new_eip = self.mem.read_u32(ctx + 0xB8).unwrap_or(0);
                        if self.seh_trace {
                            eprintln!("[seh] code={code:#x} ret=1 new_eip={new_eip:#x}");
                        }
                        if new_eip != 0 && new_eip != eip_before {
                            // Handler tratou e forneceu um ponto de retomada.
                            self.regs.eip = new_eip;
                            let new_ebp = self.mem.read_u32(ctx + 0xB4).unwrap_or(0);
                            if new_ebp != 0 {
                                self.regs.ebp = new_ebp;
                            }
                            return true;
                        }
                    }
                    Ok(ret) => {
                        if self.seh_trace {
                            eprintln!("[seh] code={code:#x} ret={ret:#x} (ignorado)");
                        }
                    }
                    Err(_) => {}
                }
                // Mesmo retornando 1, se não deu um eip novo, seguimos a cadeia.
            }
            if prev == 0xFFFF_FFFF || prev == 0 || prev == seh {
                break;
            }
            seh = prev;
        }
        false
    }

    /// Caminho completo de uma exceção de CPU/memória (ACHADO-007):
    /// cadeia SEH -> filtro unhandled -> não tratada (`false`).
    /// Guarda anti-loop: o mesmo (eip, código) re-despachado >16×
    /// seguidas sem progresso vira não tratada (filtro que devolve
    /// CONTINUE_EXECUTION sem corrigir a causa).
    fn handle_cpu_exception(&mut self, code: u32, info: &[u32]) -> bool {
        let eip = self.fault_eip;
        if self.seh_redispatch.0 == eip && self.seh_redispatch.1 == code {
            self.seh_redispatch.2 += 1;
            if self.seh_redispatch.2 > 16 {
                if self.seh_trace {
                    eprintln!("[seh] loop de re-dispatch em {eip:#x} code={code:#x}");
                }
                return false;
            }
        } else {
            self.seh_redispatch = (eip, code, 1);
        }
        if self.dispatch_exception_info(code, info) {
            return true;
        }
        // UnhandledExceptionFilter do guest, se instalado.
        let filter = self.unhandled_filter;
        if filter != 0 {
            let base = self.regs.esp.wrapping_sub(0x800) & !0xF;
            let exc = base;
            let ctx = exc + 0x40;
            let ptrs = ctx + 0x2cc;
            let _ = self.mem.write_u32(exc, code);
            let _ = self.mem.write_u32(exc + 4, 0);
            let _ = self.mem.write_u32(exc + 8, 0);
            let _ = self.mem.write_u32(exc + 12, self.fault_eip);
            let _ = self.mem.write_u32(exc + 16, info.len().min(15) as u32);
            for (i, v) in info.iter().take(15).enumerate() {
                let _ = self.mem.write_u32(exc + 20 + (i as u32) * 4, *v);
            }
            static ZEROS: [u8; 0x2cc] = [0u8; 0x2cc];
            let _ = self.mem.write(ctx, &ZEROS);
            let _ = self.mem.write_u32(ctx + 0xB8, self.regs.eip);
            let _ = self.mem.write_u32(ctx + 0xC4, self.regs.esp);
            let _ = self.mem.write_u32(ptrs, exc);
            let _ = self.mem.write_u32(ptrs + 4, ctx);
            if let Ok(ret) = <Self as HleContext>::call_guest(self, filter, &[ptrs]) {
                // EXCEPTION_CONTINUE_EXECUTION (-1): retoma.
                if ret == 0xFFFF_FFFF {
                    let new_eip = self.mem.read_u32(ctx + 0xB8).unwrap_or(0);
                    if new_eip != 0 {
                        self.regs.eip = new_eip;
                    }
                    return true;
                }
            }
        }
        false
    }
}

fn optional_dir(pe: &emu_pe::PeFile) -> EmuResult<usize> {
    let e_lfanew = read_u32(&pe.bytes, 0x3c)? as usize;
    Ok(e_lfanew + 24 + 96)
}

fn read_u32(d: &[u8], o: usize) -> EmuResult<u32> {
    d.get(o..o + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or(EmuError::Pe("leitura fora dos limites".into()))
}

fn read_cstr(d: &[u8], o: usize) -> String {
    // ACHADO-041: offset derivado de RVA não confiável — além do EOF
    // devolve vazio (o chamador trata nome inválido), não panic.
    let Some(tail) = d.get(o..) else {
        return String::new();
    };
    let end = tail.iter().take(256).position(|&b| b == 0).unwrap_or(0);
    String::from_utf8_lossy(&tail[..end]).into_owned()
}

// ---- Fase 2: helpers internos (waits/sync/CS/APC/mensagens/timers) ----

impl Machine {
    /// O objeto está sinalizado para `tid`? (sem adquirir)
    fn object_signaled(&self, handle: u32, tid: u32) -> bool {
        if let Some(t) = self.threads.iter().find(|t| t.handle == handle) {
            return t.state == 2;
        }
        if let Some(o) = self.sync_objects.iter().find(|o| o.handle == handle) {
            return match o.kind {
                0 => o.count > 0,
                2 => o.owner.is_none() || o.owner == Some(tid),
                _ => o.count != 0,
            };
        }
        // Handle desconhecido (arquivo/COM/processo): sinalizado,
        // compatibilidade histórica do WaitForSingleObject.
        handle != 0
    }

    /// Adquire o objeto para `tid`: 0=ok, 1=ok abandonado, -1=não
    /// sinalizado. Pressupõe `object_signaled` quando chamado em lote.
    fn acquire_object(&mut self, handle: u32, tid: u32) -> i32 {
        if self.threads.iter().any(|t| t.handle == handle) {
            return if self.object_signaled(handle, tid) {
                0
            } else {
                -1
            };
        }
        let Some(o) = self.sync_objects.iter_mut().find(|o| o.handle == handle) else {
            return if handle != 0 { 0 } else { -1 };
        };
        match o.kind {
            0 => {
                if o.count > 0 {
                    o.count -= 1;
                    0
                } else {
                    -1
                }
            }
            2 => {
                if o.owner == Some(tid) {
                    o.recursion += 1;
                    0
                } else if o.owner.is_none() {
                    o.owner = Some(tid);
                    o.recursion = 1;
                    o.count = 0;
                    if o.abandoned {
                        o.abandoned = false;
                        1
                    } else {
                        0
                    }
                } else {
                    -1
                }
            }
            _ => {
                if o.count != 0 {
                    if !o.manual_reset {
                        o.count = 0;
                    }
                    0
                } else {
                    -1
                }
            }
        }
    }

    /// Input que satisfaz um MsgWait está na fila? Com
    /// `input_available` (MsgWait comum ou `MWMO_INPUTAVAILABLE`),
    /// qualquer mensagem da máscara serve. Sem a flag, só input
    /// NOVO: mensagem que não casa com a foto tirada no início do
    /// wait (input já enfileirado não acorda o MsgWaitEx).
    fn msg_input_ready(
        mask: u32,
        input_available: bool,
        snapshot: &[(u32, u32, u32, u32)],
        queue: &std::collections::VecDeque<(u32, u32, u32, u32)>,
    ) -> bool {
        if input_available {
            return queue
                .iter()
                .any(|&(_, msg, _, _)| Self::msg_matches_qs(msg, mask));
        }
        let mut old: Vec<(u32, u32, u32, u32)> = snapshot.to_vec();
        for &m in queue.iter() {
            if let Some(pos) = old.iter().position(|&o| o == m) {
                old.remove(pos);
            } else if Self::msg_matches_qs(m.1, mask) {
                return true;
            }
        }
        false
    }

    /// Avalia um wait (sem bloquear): `Some(resultado)` se satisfeito
    /// (já adquirindo), `None` se deve bloquear/timeout.
    ///
    /// MsgWait `fWaitAll=TRUE`: exige TODOS os objetos sinalizados
    /// **e** input da máscara — o retorno é `WAIT_OBJECT_0+n` e os
    /// objetos só são adquiridos quando os dois lados fecham.
    /// Wait-all com handle duplicado de semáforo exige contagem para
    /// cada ocorrência (duas esperas no mesmo semáforo consomem 2).
    fn try_satisfy_wait(
        &mut self,
        tid: u32,
        handles: &[u32],
        wait_all: bool,
        msg_mask: Option<u32>,
        msg_input_available: bool,
        msg_snapshot: &[(u32, u32, u32, u32)],
        queue: &std::collections::VecDeque<(u32, u32, u32, u32)>,
    ) -> Option<u32> {
        let msg_ready = msg_mask
            .map(|mask| Self::msg_input_ready(mask, msg_input_available, msg_snapshot, queue))
            .unwrap_or(false);
        if !wait_all && msg_ready {
            return Some(handles.len() as u32); // WAIT_OBJECT_0 + n
        }
        if handles.is_empty() {
            // MsgWait só de mensagem (n=0) com wait-all: input basta.
            return if msg_ready { Some(0) } else { None };
        }
        if wait_all {
            if msg_mask.is_some() && !msg_ready {
                return None;
            }
            // Duplicados: semáforo precisa de contagem p/ cada vez
            // que o handle aparece; os demais objetos são idempotentes
            // (mutex recursivo, evento, thread).
            for (i, &h) in handles.iter().enumerate() {
                if handles[..i].contains(&h) {
                    continue;
                }
                let occurrences = handles.iter().filter(|&&x| x == h).count() as i32;
                if occurrences > 1 {
                    if let Some(o) = self.sync_objects.iter().find(|o| o.handle == h) {
                        if o.kind == 0 && o.count < occurrences {
                            return None;
                        }
                    }
                }
            }
            if handles.iter().all(|&h| self.object_signaled(h, tid)) {
                let mut abandoned = false;
                for &h in handles {
                    if self.acquire_object(h, tid) == 1 {
                        abandoned = true;
                    }
                }
                if msg_mask.is_some() {
                    return Some(if abandoned {
                        0x80 + handles.len() as u32
                    } else {
                        handles.len() as u32
                    });
                }
                return Some(if abandoned { 0x80 } else { 0 });
            }
            return None;
        }
        for (i, &h) in handles.iter().enumerate() {
            if self.object_signaled(h, tid) {
                let r = self.acquire_object(h, tid);
                if r >= 0 {
                    return Some(if r == 1 {
                        0x80 + i as u32 // WAIT_ABANDONED_0+i
                    } else {
                        i as u32 // WAIT_OBJECT_0+i
                    });
                }
            }
        }
        None
    }

    /// Classe QS_* de uma mensagem casa com a máscara do MsgWait?
    fn msg_matches_qs(msg: u32, mask: u32) -> bool {
        if mask == 0 {
            return false;
        }
        // QS_ALLINPUT = QS_INPUT | QS_POSTMESSAGE | QS_TIMER |
        // QS_PAINT | QS_HOTKEY (0x04FF na prática dos jogos).
        let class = match msg {
            0x0100..=0x0108 => 0x0001, // QS_KEY
            0x0200 => 0x0002,          // QS_MOUSEMOVE
            0x0201..=0x020E => 0x0004, // QS_MOUSEBUTTON
            0x0113 => 0x0010,          // QS_TIMER
            0x000F => 0x0020,          // QS_PAINT
            0x0312 => 0x0080,          // QS_HOTKEY
            _ => 0x0008,               // QS_POSTMESSAGE
        };
        mask & class != 0 || mask & 0x0100 != 0 && class == 0x0008
    }

    /// Fila de mensagens de uma thread (principal = `msg_queue`).
    fn queue_of(&self, idx: usize) -> &std::collections::VecDeque<(u32, u32, u32, u32)> {
        if idx == 0 {
            &self.msg_queue
        } else {
            &self.threads[idx].msg_queue
        }
    }

    fn queue_of_mut(
        &mut self,
        idx: usize,
    ) -> &mut std::collections::VecDeque<(u32, u32, u32, u32)> {
        if idx == 0 {
            &mut self.msg_queue
        } else {
            &mut self.threads[idx].msg_queue
        }
    }

    /// Reavalia todas as threads bloqueadas em wait de objetos e
    /// acorda as satisfeitas (adquirindo por elas). Chamado quando
    /// algo sinaliza: release, pulse, término de thread, PostMessage.
    fn wake_satisfied_waiters(&mut self) {
        for idx in 0..self.threads.len() {
            if self.threads[idx].state != 1
                || self.threads[idx].cs_wait.is_some()
                || self.threads[idx].pending_get_msg.is_some()
                || self.threads[idx].wait_handle == Self::SLEEP_WAIT_HANDLE
            {
                continue;
            }
            let tid = self.threads[idx].tid;
            let handles = self.threads[idx].wait_handles.clone();
            let wait_all = self.threads[idx].wait_all;
            let mask = self.threads[idx].wait_msg_mask;
            let input_available = self.threads[idx].wait_msg_input_available;
            let snapshot = self.threads[idx].wait_msg_snapshot.clone();
            if handles.is_empty() && mask.is_none() {
                continue;
            }
            let queue = self.queue_of(idx).clone();
            if let Some(result) = self.try_satisfy_wait(
                tid,
                &handles,
                wait_all,
                mask,
                input_available,
                &snapshot,
                &queue,
            ) {
                self.wake_thread_with(idx, result);
            }
        }
    }

    /// Entrega os APCs da thread corrente agora (call_guest por APC).
    fn deliver_apcs_now(&mut self) -> bool {
        if self.cur_thread >= self.threads.len() {
            return false;
        }
        let apcs = std::mem::take(&mut self.threads[self.cur_thread].apc_queue);
        let ran = !apcs.is_empty();
        for (routine, args) in apcs {
            if routine != 0 {
                let _ = <Self as HleContext>::call_guest(self, routine, &args);
            }
        }
        ran
    }

    /// Acorda o primeiro waiter de uma CS liberada, transferindo a posse.
    fn cs_wake_next(&mut self, addr: u32) {
        let waiter = self
            .threads
            .iter()
            .position(|t| t.state == 1 && t.cs_wait == Some(addr));
        if let Some(idx) = waiter {
            let tid = self.threads[idx].tid;
            if let Some(cs) = self.critical_sections.get_mut(&addr) {
                if cs.owner.is_some() {
                    return;
                }
                cs.owner = Some(tid);
                cs.recursion = 1;
            }
            Self::clear_wait(&mut self.threads[idx]);
        }
        self.cs_sync_guest(addr);
    }

    /// Espelha o estado da CS nos campos da struct guest
    /// (`CRITICAL_SECTION`, 24 bytes): LockCount (-1 livre; senão
    /// recursão-1 + waiters), RecursionCount, OwningThread (TID ou
    /// 0) e SpinCount. Código que inspeciona a struct (CRT, engines)
    /// via zeros antes, mesmo com a CS possuída.
    fn cs_sync_guest(&mut self, addr: u32) {
        let Some(cs) = self.critical_sections.get(&addr).cloned() else {
            return;
        };
        let waiters = self
            .threads
            .iter()
            .filter(|t| t.state == 1 && t.cs_wait == Some(addr))
            .count() as u32;
        let lock_count: u32 = match cs.owner {
            None => 0xFFFF_FFFF, // -1: livre
            Some(_) => cs.recursion.saturating_sub(1) + waiters,
        };
        let _ = self.mem.write_u32(addr + 4, lock_count);
        let _ = self.mem.write_u32(addr + 8, cs.recursion);
        let _ = self.mem.write_u32(addr + 12, cs.owner.unwrap_or(0));
        let _ = self.mem.write_u32(addr + 20, cs.spin_count);
    }

    /// Dispara WM_TIMER vencidos (coalesced: no máx. 1 pendente por
    /// (hwnd,id) na fila da dona; reagenda a partir de agora).
    fn fire_user_timers(&mut self) {
        let now = self.now_micros();
        let mut due: Vec<(u32, u32, u32, u32)> = Vec::new(); // hwnd,id,func,owner
        for t in self.user_timers.iter_mut() {
            if now >= t.next_deadline_micros {
                due.push((t.hwnd, t.id, t.func, t.owner_thread));
                t.next_deadline_micros = now.saturating_add((t.elapse_ms.max(1) as u64) * 1000);
            }
        }
        for (hwnd, id, func, owner) in due {
            // TIMERPROC roda na thread DONA, via fila: posta WM_TIMER
            // com lParam=proc (como no Windows) e o DispatchMessage
            // da dona chama o proc. Antes o proc era chamado direto
            // na thread corrente, fosse ela qual fosse.
            let idx = self
                .threads
                .iter()
                .position(|t| t.handle == owner)
                .unwrap_or(0);
            let already = self
                .queue_of(idx)
                .iter()
                .any(|&(h, m, wp, _)| h == hwnd && m == 0x0113 && wp == id);
            if !already {
                self.queue_of_mut(idx).push_back((hwnd, 0x0113, id, func));
                self.wake_msg_waiters(idx);
            }
        }
    }

    /// Acorda waiters de mensagem (MsgWait/GetMessage) da thread `idx`
    /// se a fila dela satisfaz o que esperam.
    fn wake_msg_waiters(&mut self, idx: usize) {
        if idx >= self.threads.len() || self.threads[idx].state != 1 {
            return;
        }
        if let Some((msg_ptr, hwnd_filter, min, max)) = self.threads[idx].pending_get_msg {
            if let Some(pos) = self
                .queue_of(idx)
                .iter()
                .position(|&(h, m, _, _)| Self::msg_filter_match(h, m, hwnd_filter, min, max))
            {
                let (hwnd, message, wparam, lparam) = self.queue_of_mut(idx).remove(pos).unwrap();
                if msg_ptr != 0 {
                    let _ = self.mem.write_u32(msg_ptr, hwnd);
                    let _ = self.mem.write_u32(msg_ptr + 4, message);
                    let _ = self.mem.write_u32(msg_ptr + 8, wparam);
                    let _ = self.mem.write_u32(msg_ptr + 12, lparam);
                    let _ = self.mem.write_u32(msg_ptr + 16, 0);
                    let _ = self.mem.write_u32(msg_ptr + 20, 0);
                    let _ = self.mem.write_u32(msg_ptr + 24, 0);
                }
                let result = if message == 0x0012 { 0 } else { 1 }; // WM_QUIT
                self.wake_thread_with(idx, result);
            }
            return;
        }
        if self.threads[idx].wait_msg_mask.is_some() {
            self.wake_satisfied_waiters();
        }
    }

    /// Filtro de Peek/GetMessage: hwnd (0 = qualquer; -1 = só
    /// thread-messages hwnd 0) e faixa [min,max] (0,0 = todas).
    /// WM_QUIT ignora a faixa, como no Windows.
    fn msg_filter_match(hwnd: u32, msg: u32, hwnd_filter: u32, min: u32, max: u32) -> bool {
        if hwnd_filter == 0xFFFF_FFFF {
            if hwnd != 0 {
                return false;
            }
        } else if hwnd_filter != 0 && hwnd != hwnd_filter {
            return false;
        }
        if msg == 0x0012 {
            return true; // WM_QUIT
        }
        if min == 0 && max == 0 {
            return true;
        }
        msg >= min && msg <= max
    }

    /// Posta na fila da thread dona do hwnd e acorda quem esperava
    /// mensagem nela. `hwnd == NULL` é mensagem de thread: vai para
    /// a fila da CHAMADORA (`PostMessage(NULL,...)`,
    /// `PostQuitMessage`), não para a principal. Hwnd sem dona
    /// conhecida vai para a principal (injeções internas).
    fn post_msg_routed(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32) {
        let idx = if hwnd == 0 {
            self.cur_thread.min(self.threads.len().saturating_sub(1))
        } else {
            let owner = self.hwnd_owners.get(&hwnd).copied().unwrap_or(0);
            self.threads
                .iter()
                .position(|t| t.handle == owner)
                .unwrap_or(0)
        };
        self.queue_of_mut(idx)
            .push_back((hwnd, msg, wparam, lparam));
        self.wake_msg_waiters(idx);
    }
}

// ---- Fase 2: coerência de views de file mapping (ACHADO-036) ----

impl Machine {
    /// Propaga uma view para o backing (arquivo ou mapping anônimo).
    /// View só-leitura (`FILE_MAP_READ`/`FILE_MAP_COPY`/mapping
    /// `PAGE_READONLY`) nunca propaga escrita.
    fn sync_view_to_backing(&mut self, view: &FileView) {
        if !view.writable {
            return;
        }
        let mut buf = vec![0u8; view.len as usize];
        if self.mem.read(view.addr, &mut buf).is_err() {
            return;
        }
        if view.file_handle != 0 {
            let _ = self.files.write_at(view.file_handle, view.offset, &buf);
            let _ = self.files.flush(view.file_handle);
        } else if let Some(backing) = self.anon_mappings.get_mut(&view.mapping) {
            let off = view.offset as usize;
            if off < backing.len() {
                let end = (off + buf.len()).min(backing.len());
                backing[off..end].copy_from_slice(&buf[..end - off]);
            }
        }
    }

    /// Todas as views de um arquivo -> arquivo (antes de Read/Close).
    fn sync_views_of_file(&mut self, handle: u32) {
        let views: Vec<FileView> = self
            .file_views
            .iter()
            .filter(|v| v.file_handle == handle)
            .cloned()
            .collect();
        for v in &views {
            self.sync_view_to_backing(v);
        }
    }

    /// Arquivo -> views (depois de WriteFile no mesmo handle).
    fn refresh_views_of_file(&mut self, handle: u32) {
        let views: Vec<FileView> = self
            .file_views
            .iter()
            .filter(|v| v.file_handle == handle)
            .cloned()
            .collect();
        if views.is_empty() {
            return;
        }
        let Some(data) = self.files.read_all(handle) else {
            return;
        };
        for v in &views {
            let off = v.offset as usize;
            if off >= data.len() {
                continue;
            }
            let end = (off + v.len as usize).min(data.len());
            let _ = self.mem.write(v.addr, &data[off..end]);
        }
    }
}

impl HleContext for Machine {
    fn arg32(&self, index: u32) -> EmuResult<u32> {
        let addr = self.regs.esp.wrapping_add(4).wrapping_add(4 * index);
        self.mem.read_u32(addr)
    }

    fn fpu_push_f64(&mut self, v: f64) {
        self.interp.fpu.push(v);
    }

    fn fpu_pop_f64(&mut self) -> f64 {
        self.interp.fpu.pop()
    }

    fn fpu_control_status(&self) -> (u16, u16) {
        (self.interp.fpu.control, self.interp.fpu.status)
    }

    fn regs(&self) -> &Registers {
        &self.regs
    }

    fn regs_mut(&mut self) -> &mut Registers {
        &mut self.regs
    }

    fn memory_read_u32(&mut self, addr: Address) -> EmuResult<u32> {
        self.mem.read_u32(addr)
    }

    fn memory_write_u32(&mut self, addr: Address, v: u32) -> EmuResult<()> {
        self.mem.write_u32(addr, v)
    }

    fn memory_read_buf(&mut self, addr: Address, dst: &mut [u8]) -> EmuResult<()> {
        self.mem.read(addr, dst)
    }

    fn memory_write_buf(&mut self, addr: Address, src: &[u8]) -> EmuResult<()> {
        self.mem.write(addr, src)
    }

    fn memory_read_u8(&mut self, addr: Address) -> EmuResult<u8> {
        self.mem.read_u8(addr)
    }

    fn is_mapped(&mut self, addr: Address, len: usize) -> bool {
        self.mem.is_mapped(addr, len)
    }

    fn map_region(&mut self, addr: Address, len: usize, perms: u32) -> EmuResult<()> {
        self.mem.map_region(addr, len, perms)
    }

    fn alloc_handle(&mut self, tag: HandleTag) -> u32 {
        let h = self.next_handle;
        self.next_handle += 4;
        self.handles.push((h, tag));
        h
    }

    fn handle_tag(&self, handle: u32) -> Option<HandleTag> {
        self.handles
            .iter()
            .find(|(h, _)| *h == handle)
            .map(|(_, t)| *t)
    }

    fn close_handle(&mut self, handle: u32) -> bool {
        if let Some(pos) = self.handles.iter().position(|(h, _)| *h == handle) {
            self.handles.remove(pos);
            true
        } else {
            false
        }
    }

    fn last_error(&self) -> u32 {
        self.last_error
    }

    fn set_last_error(&mut self, value: u32) {
        self.last_error = value;
    }

    fn write_stdout(&mut self, bytes: &[u8]) {
        Machine::write_stdout(self, bytes)
    }

    fn request_exit(&mut self, code: u32) {
        self.exit_code = Some(code);
    }

    fn main_module_base(&self) -> Address {
        self.main_base
    }

    fn command_line_ptr(&self) -> Address {
        self.cmd_line_ptr
    }

    fn main_hwnd(&self) -> Address {
        self.main_hwnd
    }

    fn set_main_hwnd(&mut self, hwnd: Address) {
        self.main_hwnd = hwnd;
    }

    fn dialog_result(&self) -> Option<u32> {
        self.dialog_result
    }

    fn set_dialog_result(&mut self, result: u32) {
        self.dialog_result = Some(result);
    }

    fn dispatch_exception(&mut self, code: u32) -> bool {
        Machine::dispatch_exception(self, code)
    }

    fn dispatch_exception_ex(&mut self, code: u32, info: &[u32]) -> bool {
        self.handle_cpu_exception(code, info)
    }

    fn set_unhandled_filter(&mut self, filter: u32) -> u32 {
        std::mem::replace(&mut self.unhandled_filter, filter)
    }

    fn unhandled_filter(&self) -> u32 {
        self.unhandled_filter
    }

    fn wndproc(&self) -> Address {
        self.wndproc
    }

    fn set_wndproc(&mut self, proc: Address) {
        self.wndproc = proc;
    }

    fn schedule_activate(&mut self, hwnd: u32) {
        self.pending_activate_hwnd = Some(hwnd);
    }

    fn post_msg(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32) {
        // Roteia para a fila da thread dona do hwnd (ACHADO-034);
        // hwnd sem dona conhecida vai para a principal.
        self.post_msg_routed(hwnd, msg, wparam, lparam);
    }

    fn cursor_pos(&self) -> Option<(i32, i32)> {
        emu_input::mouse_pos()
    }

    fn mouse_button(&self, index: usize) -> bool {
        emu_input::mouse_button_pressed(index)
    }

    fn pop_msg(&mut self) -> Option<(u32, u32, u32, u32)> {
        let idx = self.cur_thread.min(self.threads.len().saturating_sub(1));
        self.queue_of_mut(idx).pop_front()
    }

    /// Peek não-destrutivo O(1) (o default do trait drena e re-enfileira,
    /// O(n) por Peek — o loop do RenderWare dá Peek a cada frame).
    fn peek_msg(&mut self) -> Option<(u32, u32, u32, u32)> {
        self.queue_of(self.cur_thread).front().copied()
    }

    fn pop_msg_filtered(&mut self, hwnd: u32, min: u32, max: u32) -> Option<(u32, u32, u32, u32)> {
        let idx = self.cur_thread;
        let pos = self
            .queue_of(idx)
            .iter()
            .position(|&(h, m, _, _)| Self::msg_filter_match(h, m, hwnd, min, max))?;
        self.queue_of_mut(idx).remove(pos)
    }

    fn peek_msg_filtered(&mut self, hwnd: u32, min: u32, max: u32) -> Option<(u32, u32, u32, u32)> {
        self.queue_of(self.cur_thread)
            .iter()
            .find(|&&(h, m, _, _)| Self::msg_filter_match(h, m, hwnd, min, max))
            .copied()
    }

    fn msg_queue_len(&self) -> usize {
        self.queue_of(self.cur_thread).len()
    }

    fn post_msg_to_thread(&mut self, tid: u32, msg: u32, wparam: u32, lparam: u32) -> bool {
        let Some(idx) = self
            .threads
            .iter()
            .position(|t| t.tid == tid && t.state != 2)
        else {
            return false;
        };
        self.queue_of_mut(idx).push_back((0, msg, wparam, lparam));
        self.wake_msg_waiters(idx);
        true
    }

    fn block_for_message(&mut self, msg_ptr: u32, hwnd: u32, min: u32, max: u32) -> u32 {
        // Thread única: ninguém pode postar — WM_NULL + yield, o
        // comportamento histórico que mantém o loop do jogo vivo.
        if self.threads.len() <= 1 {
            if msg_ptr != 0 {
                let main_hwnd = self.main_hwnd;
                let _ = self.mem.write_u32(msg_ptr, main_hwnd);
                let _ = self.mem.write_u32(msg_ptr + 4, 0); // WM_NULL
                let _ = self.mem.write_u32(msg_ptr + 8, 0);
                let _ = self.mem.write_u32(msg_ptr + 12, 0);
                let _ = self.mem.write_u32(msg_ptr + 16, 0);
                let _ = self.mem.write_u32(msg_ptr + 20, 0);
                let _ = self.mem.write_u32(msg_ptr + 24, 0);
            }
            self.thread_yield = true;
            return 1;
        }
        if let Some(t) = self.threads.get_mut(self.cur_thread) {
            t.state = 1;
            t.pending_get_msg = Some((msg_ptr, hwnd, min, max));
            t.wait_handle = 0;
            t.wait_handles.clear();
            t.wait_deadline_micros = 0;
            t.wait_blocked_at_switch = self.sched_switches;
        }
        self.thread_yield = true;
        1 // preset; wake preenche struct + retorno (0 se WM_QUIT)
    }

    fn set_user_timer(&mut self, hwnd: u32, id: u32, elapse_ms: u32, func: u32) -> u32 {
        let owner = self.current_thread_handle();
        let id = if id != 0 {
            id
        } else if hwnd != 0 {
            // SetTimer com hwnd e id 0: o Windows usa o id dado (0 é
            // válido com hwnd); mantemos 0 p/ o WM_TIMER casar.
            0
        } else {
            let id = self.next_user_timer_id;
            self.next_user_timer_id += 1;
            id
        };
        let deadline = self
            .now_micros()
            .saturating_add((elapse_ms.max(1) as u64) * 1000);
        if let Some(t) = self
            .user_timers
            .iter_mut()
            .find(|t| t.hwnd == hwnd && t.id == id && t.owner_thread == owner)
        {
            t.elapse_ms = elapse_ms;
            t.func = func;
            t.next_deadline_micros = deadline;
        } else {
            self.user_timers.push(UserTimer {
                hwnd,
                id,
                elapse_ms,
                func,
                owner_thread: owner,
                next_deadline_micros: deadline,
            });
        }
        id
    }

    fn kill_user_timer(&mut self, hwnd: u32, id: u32) -> bool {
        let before = self.user_timers.len();
        self.user_timers.retain(|t| !(t.hwnd == hwnd && t.id == id));
        self.user_timers.len() != before
    }

    fn register_hwnd_owner(&mut self, hwnd: u32) {
        if hwnd != 0 {
            let owner = self.current_thread_handle();
            self.hwnd_owners.insert(hwnd, owner);
        }
    }

    fn call_wndproc(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> EmuResult<u32> {
        let proc = self.wndproc;
        if self.hle_trace {
            eprintln!(
                "[wndproc] proc={proc:#x} hwnd={hwnd:#x} msg={msg:#x} w={wparam:#x} l={lparam:#x}"
            );
        }
        if proc == 0 {
            return Ok(0);
        }
        self.call_guest(proc, &[hwnd, msg, wparam, lparam])
    }

    fn display_size(&self) -> (u32, u32) {
        self.display
    }

    fn create_com(
        &mut self,
        kind: &'static str,
        methods: &'static [&'static str],
        data: &[u32],
    ) -> Address {
        self.create_com_object(kind, methods, data.to_vec())
            .unwrap_or(0)
    }

    fn com_kind(&self, this: Address) -> Option<String> {
        self.com.by_this(this).map(|o| o.kind.to_string())
    }

    fn com_data(&self, this: Address, index: usize) -> u32 {
        self.com.data(this, index)
    }

    fn com_set_data(&mut self, this: Address, index: usize, value: u32) {
        self.com.set_data(this, index, value);
    }

    fn spawn_thread(&mut self, entry: Address, arg: Address) -> Address {
        self.spawn_thread_ex(entry, arg, 0, false).0
    }

    fn spawn_thread_ex(
        &mut self,
        entry: Address,
        arg: Address,
        stack_size: u32,
        suspended: bool,
    ) -> (Address, u32) {
        let handle = self.next_thread_handle;
        self.next_thread_handle += 4;
        let tid = self.next_tid;
        self.next_tid += 4;
        // dwStackSize honrado (ACHADO-032): mínimo de 64 KiB, alinhado
        // a página, teto de 16 MiB (reserva razoável p/ engines).
        let size = if stack_size == 0 {
            THREAD_STACK_SIZE
        } else {
            stack_size
                .clamp(64 * 1024, 16 * 1024 * 1024)
                .next_multiple_of(0x1000)
        };
        let stack = self.alloc_thread_stack_sized(size);
        let stack_top = stack.wrapping_add(size);
        // Sentinela de fim de thread (endereço especial detectado pelo escalonador).
        let sentinel: u32 = 0xDEAD_1000;
        // Layout da pilha como se o sistema tivesse feito `push arg; call entry`:
        //   [esp]   = sentinela (endereço de retorno)
        //   [esp+4] = argumento
        let _ = self.mem.write_u32(stack_top, arg);
        let _ = self.mem.write_u32(stack_top.wrapping_sub(4), sentinel);
        // TEB próprio da thread: a cadeia SEH (`fs:[0]`) e `fs:[0x18]` são
        // por-thread; compartilhar um único TEB corrompe a SEH entre threads.
        // [TEB+0x24] carrega o TID real desta thread.
        let teb = self.alloc_thread_teb();
        let _ = self.mem.write_u32(teb + 0x24, tid);
        let mut regs = emu_api::cpu::Registers::default();
        regs.esp = stack_top.wrapping_sub(4);
        regs.ebp = regs.esp;
        regs.eip = entry;
        regs.fs_base = teb;
        regs.fs = 0x3B;
        regs.cs = 0x1B;
        let mut t = ThreadCtx::new(handle, tid, regs, teb);
        t.stack_base = stack;
        t.stack_size = size;
        t.sentinel = sentinel;
        if suspended {
            // CREATE_SUSPENDED: nasce parada até ResumeThread.
            t.suspend_count = 1;
        }
        self.threads.push(t);
        (handle, tid)
    }

    fn current_thread_id(&self) -> u32 {
        self.cur_tid()
    }

    fn current_thread_handle(&self) -> u32 {
        self.threads
            .get(self.cur_thread)
            .map(|t| t.handle)
            .unwrap_or(0)
    }

    fn thread_id_of(&self, handle: u32) -> Option<u32> {
        if handle == 0xFFFF_FFFE {
            return Some(self.cur_tid());
        }
        self.threads
            .iter()
            .find(|t| t.handle == handle)
            .map(|t| t.tid)
    }

    fn exit_current_thread(&mut self, code: u32) {
        // ExitThread termina SÓ a thread corrente (ACHADO-032). Se é a
        // principal e não há outras, o processo acaba (como no
        // Windows: a última thread saindo encerra o processo).
        let idx = self.cur_thread;
        if idx >= self.threads.len() {
            self.exit_code = Some(code);
            return;
        }
        self.threads[idx].exit_code = Some(code);
        let handle = self.threads[idx].handle;
        let others_alive = self
            .threads
            .iter()
            .enumerate()
            .any(|(i, t)| i != idx && t.state != 2);
        self.thread_terminated(handle);
        if !others_alive {
            self.exit_code = Some(code);
        }
        self.thread_yield = true;
    }

    fn terminate_thread(&mut self, handle: u32, code: u32) -> bool {
        let idx = if handle == 0xFFFF_FFFE {
            Some(self.cur_thread)
        } else {
            self.threads.iter().position(|t| t.handle == handle)
        };
        let Some(idx) = idx else { return false };
        if self.threads[idx].state == 2 {
            return false;
        }
        self.threads[idx].exit_code = Some(code);
        let h = self.threads[idx].handle;
        let was_cur = idx == self.cur_thread;
        let others_alive = self
            .threads
            .iter()
            .enumerate()
            .any(|(i, t)| i != idx && t.state != 2);
        self.thread_terminated(h);
        if was_cur {
            self.thread_yield = true;
            if !others_alive {
                // TerminateThread em si mesma sendo a única thread:
                // encerra de verdade, como ExitThread — sem isto o
                // escalonador devolvia a vez à thread morta e o
                // processo seguia executando depois da chamada.
                self.exit_code = Some(code);
            }
        }
        true
    }

    fn thread_exit_code(&self, handle: u32) -> Option<Option<u32>> {
        let t = if handle == 0xFFFF_FFFE {
            self.threads.get(self.cur_thread)
        } else {
            self.threads.iter().find(|t| t.handle == handle)
        }?;
        if t.state == 2 {
            Some(Some(t.exit_code.unwrap_or(0)))
        } else {
            Some(None)
        }
    }

    fn set_thread_priority(&mut self, handle: u32, prio: i32) -> bool {
        let idx = if handle == 0xFFFF_FFFE {
            Some(self.cur_thread)
        } else {
            self.threads.iter().position(|t| t.handle == handle)
        };
        let Some(idx) = idx else { return false };
        if self.threads[idx].state == 2 {
            return false;
        }
        self.threads[idx].priority = prio.clamp(-15, 15);
        true
    }

    fn get_thread_priority(&self, handle: u32) -> Option<i32> {
        let t = if handle == 0xFFFF_FFFE {
            self.threads.get(self.cur_thread)
        } else {
            self.threads.iter().find(|t| t.handle == handle)
        }?;
        Some(t.priority)
    }

    fn request_yield(&mut self) {
        self.thread_yield = true;
    }

    fn block_current_thread(&mut self, handle: u32) {
        self.block_current_thread_timeout(handle, 0xFFFF_FFFF);
    }

    fn block_current_thread_timeout(&mut self, handle: u32, timeout_ms: u32) {
        // Deadline em microssegundos do relógio virtual; INFINITE não tem
        // deadline (mesmo que `block_current_thread`).
        let deadline = if timeout_ms == 0xFFFF_FFFF {
            0
        } else {
            self.now_micros().saturating_add(timeout_ms as u64 * 1000)
        };
        if let Some(t) = self.threads.get_mut(self.cur_thread) {
            t.state = 1;
            t.wait_handle = handle;
            t.wait_handles = vec![handle];
            t.wait_all = false;
            t.wait_msg_mask = None;
            t.wait_msg_input_available = false;
            t.wait_msg_snapshot.clear();
            t.wait_preserve_eax = false;
            t.wait_deadline_micros = deadline;
            t.wait_blocked_at_switch = self.sched_switches;
        }
        self.thread_yield = true;
    }

    fn advance_clock(&mut self, micros: u64) {
        if !self.wallclock {
            // Sleep de uma thread não adianta o relógio global se outra
            // thread está pronta para rodar durante o sono: o tempo
            // virtual já avança pelas instruções dela. Sem isto, uma
            // thread de ritmo dormindo 17 ms em loop (Madagascar,
            // thread 1) infla o relógio ~1400× — o acumulador de passo
            // fixo do jogo nunca drena e o caminho de render nunca é
            // tomado. Só adianta quando ninguém mais pode rodar (aí o
            // sono é o único progresso possível, ex.: waits por timeout
            // em jogo de thread única).
            let other_ready = self
                .threads
                .iter()
                .enumerate()
                .any(|(i, t)| i != self.cur_thread && t.state == 0 && t.suspend_count == 0);
            let cur_runnable = self
                .threads
                .get(self.cur_thread)
                .map_or(false, |t| t.state == 0);
            if other_ready && cur_runnable && micros > 0 {
                // Quem dorme bloqueia até a deadline virtual, como no
                // modo parede — senão a thread de ritmo gira em loop
                // Sleep/yield queimando instruções e roubando a fatia
                // das outras. O escalonador adianta o relógio até a
                // deadline mais cedo quando ninguém está pronta.
                let deadline = self.now_micros().saturating_add(micros);
                if let Some(t) = self.threads.get_mut(self.cur_thread) {
                    t.state = 1;
                    t.wait_alertable = self.next_sleep_alertable;
                    t.wait_handle = Self::SLEEP_WAIT_HANDLE;
                    t.wait_deadline_micros = deadline;
                    t.wait_blocked_at_switch = self.sched_switches;
                }
            } else if !other_ready {
                self.clock_micros = self.clock_micros.saturating_add(micros);
            }
            return;
        }
        // Modo parede: `Sleep`/`select` não adiantam o relógio — o tempo
        // real passa sozinho. Quem dorme espera de verdade: se outra
        // thread pode rodar, esta bloqueia até a deadline (o escalonador
        // dorme o host quando ninguém está pronta); sozinha, dorme o
        // host direto, com teto de 250 ms por chamada para o pause do
        // Android responder (sleeps de ritmo de frame são 1–33 ms, bem
        // abaixo do teto; um sleep longo acorda cedo e o jogo relê o
        // relógio, como faria com um sinal no Windows real).
        if micros == 0 {
            return;
        }
        let capped = micros.min(60_000_000);
        let other_ready = self
            .threads
            .iter()
            .enumerate()
            .any(|(i, t)| i != self.cur_thread && t.state == 0 && t.suspend_count == 0);
        let cur_runnable = self
            .threads
            .get(self.cur_thread)
            .map_or(false, |t| t.state == 0);
        if other_ready && cur_runnable {
            let deadline = self.now_micros().saturating_add(capped);
            if let Some(t) = self.threads.get_mut(self.cur_thread) {
                t.state = 1;
                t.wait_alertable = self.next_sleep_alertable;
                t.wait_handle = Self::SLEEP_WAIT_HANDLE;
                t.wait_deadline_micros = deadline;
                t.wait_blocked_at_switch = self.sched_switches;
            }
        } else {
            std::thread::sleep(std::time::Duration::from_micros(micros.min(250_000)));
        }
    }

    fn thread_state(&self, handle: u32) -> Option<u8> {
        if handle == 0xFFFF_FFFE {
            return self.threads.get(self.cur_thread).map(|t| t.state);
        }
        self.threads
            .iter()
            .find(|t| t.handle == handle)
            .map(|t| t.state)
    }

    fn thread_terminated(&mut self, handle: u32) {
        let tid = self
            .threads
            .iter()
            .find(|t| t.handle == handle)
            .map(|t| t.tid);
        if let Some(t) = self.threads.iter_mut().find(|t| t.handle == handle) {
            t.state = 2;
            Self::clear_wait(t);
            t.state = 2;
        }
        if let Some(tid) = tid {
            // Mutexes da morta ficam abandonados (ACHADO-033): o
            // próximo waiter recebe WAIT_ABANDONED e vira dono.
            for o in self.sync_objects.iter_mut() {
                if o.kind == 2 && o.owner == Some(tid) {
                    o.owner = None;
                    o.recursion = 0;
                    o.count = 1;
                    o.abandoned = true;
                }
            }
            // CriticalSections da morta são liberadas e o primeiro
            // waiter de cada uma assume (no Windows a CS de thread
            // morta é comportamento indefinido; liberar é o útil).
            let cs_addrs: Vec<u32> = self
                .critical_sections
                .iter()
                .filter(|(_, cs)| cs.owner == Some(tid))
                .map(|(a, _)| *a)
                .collect();
            for addr in cs_addrs {
                if let Some(cs) = self.critical_sections.get_mut(&addr) {
                    cs.owner = None;
                    cs.recursion = 0;
                }
                self.cs_wake_next(addr);
            }
        }
        // Acorda quem esperava por ela (reavaliando o conjunto WFMO).
        self.wake_satisfied_waiters();
    }

    fn suspend_thread(&mut self, handle: u32) -> u32 {
        // Pseudo-handle GetCurrentThread() (-2) = a thread atual.
        let idx = if handle == 0xFFFF_FFFE {
            Some(self.cur_thread)
        } else {
            self.threads.iter().position(|t| t.handle == handle)
        };
        let Some(idx) = idx else {
            return 0xFFFF_FFFF;
        };
        if self.threads[idx].state == 2 {
            return 0xFFFF_FFFF; // terminada
        }
        let prev = self.threads[idx].suspend_count;
        self.threads[idx].suspend_count += 1;
        if idx == self.cur_thread {
            // Suspender a si mesma: cede a vez; o escalonador troca na
            // próxima parada (se houver outra thread pronta).
            self.thread_yield = true;
        }
        prev
    }

    fn resume_thread(&mut self, handle: u32) -> u32 {
        // Pseudo-handle GetCurrentThread() (-2) = a thread atual.
        let idx = if handle == 0xFFFF_FFFE {
            Some(self.cur_thread)
        } else {
            self.threads.iter().position(|t| t.handle == handle)
        };
        let Some(idx) = idx else {
            return 0xFFFF_FFFF;
        };
        if self.threads[idx].state == 2 {
            return 0xFFFF_FFFF; // terminada
        }
        let prev = self.threads[idx].suspend_count;
        if prev > 0 {
            self.threads[idx].suspend_count -= 1;
        }
        prev
    }

    fn create_sync(&mut self, kind: u8, initial: i32, max: i32) -> u32 {
        let handle = self.next_sync_handle;
        self.next_sync_handle += 4;
        let max_count = if max > 0 { max } else { i32::MAX };
        self.sync_objects.push(SyncObject {
            handle,
            kind,
            count: initial.clamp(0, max_count),
            // Eventos criados por aqui são manual-reset (o comportamento
            // histórico — ver `create_event` para o auto-reset).
            manual_reset: true,
            max_count,
            owner: None,
            recursion: 0,
            abandoned: false,
        });
        handle
    }

    fn create_event(&mut self, manual_reset: bool, initial: i32) -> u32 {
        let handle = self.next_sync_handle;
        self.next_sync_handle += 4;
        self.sync_objects.push(SyncObject {
            handle,
            kind: 1,
            count: if initial != 0 { 1 } else { 0 },
            manual_reset,
            max_count: 1,
            owner: None,
            recursion: 0,
            abandoned: false,
        });
        handle
    }

    fn create_mutex_owned(&mut self, initial_owner: bool) -> u32 {
        let handle = self.next_sync_handle;
        self.next_sync_handle += 4;
        let (count, owner, recursion) = if initial_owner {
            (0, Some(self.cur_tid()), 1)
        } else {
            (1, None, 0)
        };
        self.sync_objects.push(SyncObject {
            handle,
            kind: 2,
            count,
            manual_reset: true,
            max_count: 1,
            owner,
            recursion,
            abandoned: false,
        });
        handle
    }

    fn sync_count(&self, handle: u32) -> Option<i32> {
        self.sync_objects
            .iter()
            .find(|o| o.handle == handle)
            .map(|o| o.count)
    }

    fn sync_kind(&self, handle: u32) -> Option<u8> {
        self.sync_objects
            .iter()
            .find(|o| o.handle == handle)
            .map(|o| o.kind)
    }

    fn try_acquire_sync(&mut self, handle: u32) -> bool {
        self.try_acquire_sync_ex(handle) >= 0
    }

    fn try_acquire_sync_ex(&mut self, handle: u32) -> i32 {
        if self.sync_count(handle).is_none() {
            return -2;
        }
        let tid = self.cur_tid();
        self.acquire_object(handle, tid)
    }

    fn reset_sync(&mut self, handle: u32) -> bool {
        if let Some(o) = self.sync_objects.iter_mut().find(|o| o.handle == handle) {
            if o.kind == 1 {
                o.count = 0;
                true
            } else {
                false
            }
        } else {
            false
        }
    }

    fn release_sync(&mut self, handle: u32, n: i32) -> bool {
        let Some(pos) = self.sync_objects.iter().position(|o| o.handle == handle) else {
            return false;
        };
        match self.sync_objects[pos].kind {
            0 => {
                // Semáforo com teto (ACHADO-033): exceder o máximo
                // falha sem mudar a contagem.
                if n <= 0 {
                    return false;
                }
                let o = &mut self.sync_objects[pos];
                if o.count.saturating_add(n) > o.max_count {
                    return false;
                }
                o.count += n;
            }
            2 => {
                // Mutex: só a dona libera, uma recursão por vez.
                let tid = self.cur_tid();
                let o = &mut self.sync_objects[pos];
                if o.owner != Some(tid) {
                    return false;
                }
                o.recursion = o.recursion.saturating_sub(1);
                if o.recursion == 0 {
                    o.owner = None;
                    o.count = 1;
                }
            }
            _ => {
                // Evento: sinaliza (auto-reset acorda um waiter via
                // reavaliação, que consome o sinal ao adquirir).
                self.sync_objects[pos].count = 1;
            }
        }
        self.wake_satisfied_waiters();
        true
    }

    fn pulse_event(&mut self, handle: u32) -> bool {
        let Some(pos) = self.sync_objects.iter().position(|o| o.handle == handle) else {
            return false;
        };
        if self.sync_objects[pos].kind != 1 {
            return false;
        }
        // Sinaliza, acorda quem pode ser satisfeito e reseta na mesma
        // operação: quem não acordou não vê sinal depois.
        self.sync_objects[pos].count = 1;
        self.wake_satisfied_waiters();
        if let Some(o) = self.sync_objects.iter_mut().find(|o| o.handle == handle) {
            o.count = 0;
        }
        true
    }

    fn wait_for_objects(
        &mut self,
        handles: &[u32],
        wait_all: bool,
        timeout_ms: u32,
        alertable: bool,
        msg_wake_mask: Option<u32>,
        msg_input_available: bool,
    ) -> u32 {
        // Wait alertável com APC pendente: entrega e devolve
        // WAIT_IO_COMPLETION (antes de testar os objetos).
        if alertable
            && self
                .threads
                .get(self.cur_thread)
                .map(|t| !t.apc_queue.is_empty())
                .unwrap_or(false)
        {
            self.deliver_apcs_now();
            return 0xC0; // WAIT_IO_COMPLETION
        }
        let tid = self.cur_tid();
        let queue = self.queue_of(self.cur_thread).clone();
        // Sem MWMO_INPUTAVAILABLE, a foto da fila é o ponto de corte:
        // só input postado depois daqui acorda o MsgWaitEx.
        let snapshot: Vec<(u32, u32, u32, u32)> = if msg_wake_mask.is_some() && !msg_input_available
        {
            queue.iter().copied().collect()
        } else {
            Vec::new()
        };
        if let Some(result) = self.try_satisfy_wait(
            tid,
            handles,
            wait_all,
            msg_wake_mask,
            msg_input_available,
            &snapshot,
            &queue,
        ) {
            return result;
        }
        if timeout_ms == 0 {
            return 0x102; // WAIT_TIMEOUT (poll)
        }
        // Bloqueia: preset WAIT_FAILED, corrigido ao acordar
        // (sinalização, timeout ou anti-deadlock honesto).
        let deadline = if timeout_ms == 0xFFFF_FFFF {
            0
        } else {
            self.now_micros().saturating_add(timeout_ms as u64 * 1000)
        };
        if let Some(t) = self.threads.get_mut(self.cur_thread) {
            t.state = 1;
            t.wait_handle = handles.first().copied().unwrap_or(0);
            t.wait_handles = handles.to_vec();
            t.wait_all = wait_all;
            t.wait_alertable = alertable;
            t.wait_msg_mask = msg_wake_mask;
            t.wait_msg_input_available = msg_input_available;
            t.wait_msg_snapshot = snapshot;
            t.wait_preserve_eax = false;
            t.wait_deadline_micros = deadline;
            t.wait_blocked_at_switch = self.sched_switches;
        }
        self.thread_yield = true;
        0xFFFF_FFFF // WAIT_FAILED (preset)
    }

    fn wait_preserve_return(&mut self) {
        if let Some(t) = self.threads.get_mut(self.cur_thread) {
            if t.state == 1 {
                t.wait_preserve_eax = true;
            }
        }
    }

    fn queue_user_apc_args(&mut self, routine: u32, thread: u32, args: &[u32]) -> bool {
        let idx = if thread == 0xFFFF_FFFE {
            Some(self.cur_thread)
        } else {
            self.threads.iter().position(|t| t.handle == thread)
        };
        let Some(idx) = idx else { return false };
        if self.threads[idx].state == 2 {
            return false;
        }
        self.threads[idx].apc_queue.push((routine, args.to_vec()));
        // Se a alvo está em wait alertável, acorda com
        // WAIT_IO_COMPLETION; a rotina roda quando ela for escalonada.
        if self.threads[idx].state == 1 && self.threads[idx].wait_alertable {
            self.threads[idx].apc_pending_delivery = true;
            self.wake_thread_with(idx, 0xC0);
        }
        true
    }

    fn deliver_apcs(&mut self) -> bool {
        self.deliver_apcs_now()
    }

    fn sleep_alertable(&mut self, timeout_ms: u32) -> u32 {
        if self
            .threads
            .get(self.cur_thread)
            .map(|t| !t.apc_queue.is_empty())
            .unwrap_or(false)
        {
            self.deliver_apcs_now();
            return 0xC0; // WAIT_IO_COMPLETION
        }
        if timeout_ms == 0 {
            return 258; // WAIT_TIMEOUT
        }
        if timeout_ms == 0xFFFF_FFFF {
            // Bloqueia até um APC chegar (preset WAIT_TIMEOUT p/ o
            // anti-deadlock; o APC acorda com WAIT_IO_COMPLETION).
            if let Some(t) = self.threads.get_mut(self.cur_thread) {
                t.state = 1;
                t.wait_handle = Self::SLEEP_WAIT_HANDLE;
                t.wait_handles.clear();
                t.wait_alertable = true;
                t.wait_deadline_micros = 0;
                t.wait_blocked_at_switch = self.sched_switches;
            }
            self.thread_yield = true;
            return 258;
        }
        self.next_sleep_alertable = true;
        self.advance_clock(timeout_ms as u64 * 1000);
        self.next_sleep_alertable = false;
        self.request_yield();
        258 // WAIT_TIMEOUT (APC no meio acorda com 0xC0 nos regs salvos)
    }

    fn cs_init(&mut self, addr: u32) {
        self.cs_init_spin(addr, 0);
    }

    fn cs_init_spin(&mut self, addr: u32, spin: u32) {
        self.critical_sections.insert(
            addr,
            CsState {
                owner: None,
                recursion: 0,
                spin_count: spin,
            },
        );
        self.cs_sync_guest(addr);
    }

    fn cs_try_enter(&mut self, addr: u32) -> bool {
        let tid = self.cur_tid();
        let cs = self.critical_sections.entry(addr).or_insert(CsState {
            owner: None,
            recursion: 0,
            spin_count: 0,
        });
        let got = if cs.owner.is_none() || cs.owner == Some(tid) {
            cs.owner = Some(tid);
            cs.recursion += 1;
            true
        } else {
            false
        };
        self.cs_sync_guest(addr);
        got
    }

    fn cs_enter(&mut self, addr: u32) {
        if self.cs_try_enter(addr) {
            return;
        }
        // Outra thread é dona: bloqueia até o Leave transferir a posse.
        if let Some(t) = self.threads.get_mut(self.cur_thread) {
            t.state = 1;
            t.cs_wait = Some(addr);
            t.wait_handle = 0;
            t.wait_handles.clear();
            t.wait_deadline_micros = 0;
            t.wait_blocked_at_switch = self.sched_switches;
        }
        self.cs_sync_guest(addr); // LockCount reflete o waiter
        self.thread_yield = true;
    }

    fn cs_leave(&mut self, addr: u32) {
        let tid = self.cur_tid();
        let freed = if let Some(cs) = self.critical_sections.get_mut(&addr) {
            if cs.owner != Some(tid) {
                return; // Leave de não-dona: ignorado
            }
            cs.recursion = cs.recursion.saturating_sub(1);
            if cs.recursion == 0 {
                cs.owner = None;
                true
            } else {
                false
            }
        } else {
            false
        };
        if freed {
            self.cs_wake_next(addr); // transfere + sincroniza
        } else {
            self.cs_sync_guest(addr);
        }
    }

    fn cs_delete(&mut self, addr: u32) {
        self.critical_sections.remove(&addr);
    }

    fn named_object_exists(&self, name: &str) -> bool {
        self.named_objects.iter().any(|n| n == name)
    }

    fn register_named_object(&mut self, name: &str) {
        if !self.named_objects.iter().any(|n| n == name) {
            self.named_objects.push(name.to_string());
        }
    }

    fn named_sync_handle(&self, name: &str) -> Option<u32> {
        if name.is_empty() {
            return None;
        }
        self.named_sync.get(&name.to_ascii_lowercase()).copied()
    }

    fn register_named_sync(&mut self, name: &str, handle: u32) {
        if name.is_empty() {
            return;
        }
        self.named_sync.insert(name.to_ascii_lowercase(), handle);
        self.register_named_object(name);
    }

    fn call_guest(&mut self, addr: Address, args: &[u32]) -> EmuResult<u32> {
        if self.guest_call_depth > 64 {
            return Err(EmuError::Internal("reentrância de call_guest".into()));
        }
        self.guest_call_depth += 1;
        let result = (|| -> EmuResult<u32> {
            let saved_esp = self.regs.esp;
            // Registros preservados pelo chamado (callee-saved): o callback
            // pode não preservá-los (provado pelo Batman: um callback via
            // `call_guest` trocava o ebp de 0x1fff44 para 0x1ffeb0, e o
            // chamador lia o objeto pelo ebp errado e falhava). Como a
            // chamada foi iniciada pelo host, restauramos todos.
            let saved_ebp = self.regs.ebp;
            let saved_ebx = self.regs.ebx;
            let saved_esi = self.regs.esi;
            let saved_edi = self.regs.edi;
            // Empilha os argumentos em ordem reversa (stdcall).
            for &a in args.iter().rev() {
                self.regs.esp = self.regs.esp.wrapping_sub(4);
                self.mem.write_u32(self.regs.esp, a)?;
            }
            // Endereço de retorno sentinela.
            self.regs.esp = self.regs.esp.wrapping_sub(4);
            self.mem.write_u32(self.regs.esp, GUEST_CALL_SENTINEL)?;
            let saved_eip = self.regs.eip;
            self.regs.eip = addr;
            loop {
                if self.regs.eip == GUEST_CALL_SENTINEL {
                    break;
                }
                if let Some(t) = self.trap_entry {
                    if self.regs.eip == t {
                        eprintln!(
                            "TRAP(guest) {t:#010x}: esp={:#x} eax={:#x} ecx={:#x} edx={:#x} esi={:#x} edi={:#x} ebp={:#x}",
                            self.regs.esp,
                            self.regs.eax,
                            self.regs.ecx,
                            self.regs.edx,
                            self.regs.esi,
                            self.regs.edi,
                            self.regs.ebp,
                        );
                    }
                }
                let thunk_hit = if self.regs.eip == self.thunk_cache_eip {
                    self.thunk_cache_val.clone()
                } else {
                    let v = if self.regs.eip.wrapping_sub(crate::thunks::THUNK_BASE)
                        < (crate::thunks::THUNK_END - crate::thunks::THUNK_BASE)
                    {
                        self.thunks.lookup(self.regs.eip)
                    } else {
                        None
                    };
                    self.thunk_cache_eip = self.regs.eip;
                    self.thunk_cache_val = v.clone();
                    v
                };
                if let Some((dll, func, resolved)) = thunk_hit {
                    {
                        let prof_t0 = if self.prof_enabled {
                            Some(std::time::Instant::now())
                        } else {
                            None
                        };
                        let r = self.call_hle(&dll, &func, self.regs.eip, resolved);
                        if let Some(t) = prof_t0 {
                            let ns = t.elapsed().as_nanos() as u64;
                            self.prof_hle_ns += ns;
                            let e = self
                                .prof_hle_by_func
                                .entry((dll.clone(), func.clone()))
                                .or_insert((0, 0));
                            e.0 += 1;
                            e.1 += ns;
                        }
                        r?;
                    }
                    continue;
                }
                self.recent_eips[self.recent_pos] = (self.regs.eip, self.regs.esp);
                if self.prof_enabled {
                    self.dbg_recent_writes += 1;
                }
                self.recent_pos = (self.recent_pos + 1) % self.recent_eips.len();
                let cur_eip = self.regs.eip;
                // JIT: o código do chamado (handler SEH/_except_handler3)
                // roda pelo mesmo caminho do loop principal. Antes eram
                // passos de interpretador um a um — o RaiseException do
                // Antz chama isto ~84,5k vezes por corrida (4,1s medidos).
                // Em modo verify fica no interpretador (comparação par a par
                // só existe no loop principal). Bailout cai pro
                // interpretador na instrução do fault, como lá.
                if self.jit.is_some() && !self.verify_jit {
                    let page_epoch = self.mem.page_write_epoch(self.regs.eip);
                    let cached = self
                        .jit
                        .as_ref()
                        .map(|j| j.is_cached(self.regs.eip, page_epoch))
                        .unwrap_or(false);
                    let mut code = [0u8; 256];
                    let code_len = if cached {
                        jit_block_bytes()
                    } else {
                        read_code_window(&self.mem, self.regs.eip, &mut code)
                    };
                    let bytes_ok = cached || code_len > 0;
                    if bytes_ok {
                        let base = self.mem.base() as *mut u8;
                        let mut covered = 0u32;
                        let mut bailout = false;
                        let mut jit = self.jit.take().unwrap();
                        let prof_t0 = if self.prof_enabled {
                            Some(std::time::Instant::now())
                        } else {
                            None
                        };
                        // SAFETY: idem loop principal (JIT só arma após
                        // probe de memória executável).
                        let ran = unsafe {
                            jit.try_run_fpu(
                                &mut self.regs,
                                base,
                                &code[..code_len],
                                &mut covered,
                                &mut bailout,
                                page_epoch,
                                &mut self.interp.fpu,
                            )
                        }
                        .unwrap_or(false);
                        if let Some(t) = prof_t0 {
                            self.prof_jit_ns += t.elapsed().as_nanos() as u64;
                        }
                        self.jit = Some(jit);
                        if ran {
                            // Contabilidade F8: as instruções da chamada
                            // contam no total (e no dreno p/ `executed`).
                            let n = covered as u64;
                            self.instructions += n;
                            self.guest_insn += n;
                            continue;
                        }
                    }
                }
                let prof_t0 = if self.prof_enabled {
                    Some(std::time::Instant::now())
                } else {
                    None
                };
                let step_res = self.interp.step(&mut self.regs, &mut self.mem);
                if let Some(t) = prof_t0 {
                    self.prof_interp_ns += t.elapsed().as_nanos() as u64;
                }
                // Contabilidade F8: o passo do interpretador dentro da chamada
                // também conta (só passos concluídos; fault aborta a chamada).
                if step_res.is_ok() {
                    self.instructions += 1;
                    self.guest_insn += 1;
                }
                match step_res {
                    Ok(StepResult::Continue) => {}
                    Ok(StepResult::Raise(exc)) => {
                        // SEH também dentro de call_guest (ACHADO-007).
                        self.fault_eip = exc.faulting_eip;
                        if !self.handle_cpu_exception(exc.code, &[]) {
                            self.regs.eip = saved_eip;
                            self.regs.esp = saved_esp;
                            self.regs.ebp = saved_ebp;
                            self.regs.ebx = saved_ebx;
                            self.regs.esi = saved_esi;
                            self.regs.edi = saved_edi;
                            return Err(EmuError::Internal(format!(
                                "exceção não tratada em call_guest: {:#010x}",
                                exc.code
                            )));
                        }
                    }
                    Ok(other) => {
                        self.regs.eip = saved_eip;
                        self.regs.esp = saved_esp;
                        self.regs.ebp = saved_ebp;
                        self.regs.ebx = saved_ebx;
                        self.regs.esi = saved_esi;
                        self.regs.edi = saved_edi;
                        return Err(EmuError::Internal(format!(
                            "call_guest parou inesperadamente: {other:?}"
                        )));
                    }
                    Err(e) => {
                        // AV dentro da chamada: SEH antes de desistir.
                        if let EmuError::MemoryFault { address, kind } = e {
                            let kind_code = match kind {
                                emu_api::error::MemAccess::Read => 0,
                                emu_api::error::MemAccess::Write => 1,
                                emu_api::error::MemAccess::Execute => 8,
                            };
                            self.fault_eip = cur_eip;
                            if self.handle_cpu_exception(0xC000_0005, &[kind_code, address]) {
                                continue;
                            }
                        }
                        // Diagnóstico: imprime o rastro de EIPs do render.
                        if std::env::var("EMU_GUEST_TRACE").is_ok() {
                            let n = self.recent_eips.len();
                            let mut out = String::new();
                            for i in 0..n {
                                let (v, sp) = self.recent_eips[(self.recent_pos + i) % n];
                                if v == 0 {
                                    continue;
                                }
                                out.push_str(&format!("{v:#010x}:{sp:x} "));
                            }
                            eprintln!("[guest-fault] eip={cur_eip:#x}: {out}");
                        }
                        self.regs.eip = saved_eip;
                        self.regs.esp = saved_esp;
                        self.regs.ebp = saved_ebp;
                        self.regs.ebx = saved_ebx;
                        self.regs.esi = saved_esi;
                        self.regs.edi = saved_edi;
                        return Err(e);
                    }
                }
            }
            let r = self.regs.eax;
            // A rotina pode limpar os argumentos (stdcall `ret imm`) ou não;
            // como a chamada foi iniciada pelo host, restauramos o `esp`
            // original incondicionalmente (e os callee-saved).
            self.regs.esp = saved_esp;
            self.regs.eip = saved_eip;
            self.regs.ebp = saved_ebp;
            self.regs.ebx = saved_ebx;
            self.regs.esi = saved_esi;
            self.regs.edi = saved_edi;
            Ok(r)
        })();
        self.guest_call_depth -= 1;
        result
    }

    /// Tenta despachar uma exceção de memória pelos handlers SEH instalados
    /// (cadeia `fs:[0]`). Devolve `true` se um handler capturou e o fluxo pode
    /// continuar; `false` se ninguém tratou.
    ///
    /// Layout no guest (x86): cada registro é `[prev:u32][handler:u32]`. O
    /// `_except_handler3` recebe `(ExceptionRecord*, EstablisherFrame*,
    /// ContextRecord*, DispatcherContext*)` e devolve 1 (continuar execução) ou
    /// 0 (continuar a busca).
    fn file_open(&mut self, path: &str, create: bool, truncate: bool) -> u32 {
        // A ativação da janela é injetada após o engine abrir o `*.stream` do
        // **nível do menu** (`Title.stream`); antes disso o mundo RenderWare
        // ainda está vazio e o primeiro frame dereferenciaria ponteiros null.
        let lower = path.to_ascii_lowercase();
        if !self.pending_activate_done && lower.ends_with(".stream") {
            self.pending_activate_done = true;
            if let Some(hwnd) = self.pending_activate_hwnd {
                // No Windows real a ativação do app envia WM_ACTIVATEAPP
                // (wParam=TRUE) às janelas top-level antes do WM_ACTIVATE.
                // Jogos ligam o update por frame ao WM_ACTIVATEAPP (o
                // Bob Esponja só roda o update — e carrega a cena/menu —
                // com ele; sem a mensagem o jogo gira ocioso e o Enter
                // falha em NULL+0x1344 no WndProc).
                self.msg_queue.push_back((hwnd, 0x001C, 1, 0)); // WM_ACTIVATEAPP
                self.msg_queue.push_back((hwnd, 0x0006, 1, 0)); // WM_ACTIVATE
                self.msg_queue.push_back((hwnd, 0x0007, 0, 0)); // WM_SETFOCUS
                self.msg_queue.push_back((hwnd, 0x000F, 0, 0)); // WM_PAINT
            }
        }
        self.files.open(path, create, create, truncate)
    }

    fn file_open_ex(
        &mut self,
        path: &str,
        access: u32,
        share: u32,
        create: bool,
        truncate: bool,
    ) -> Result<u32, u32> {
        // dwShareMode honesto (ACHADO-036): conflito com abertura
        // existente do mesmo caminho -> ERROR_SHARING_VIOLATION (32).
        let norm = path.replace('/', "\\").to_ascii_lowercase();
        let want_read = access & 0x8000_0001 != 0;
        let want_write = access & 0x4000_0002 != 0;
        for (_, p, a, sh) in &self.open_file_shares {
            if *p != norm {
                continue;
            }
            let ex_read = a & 0x8000_0001 != 0;
            let ex_write = a & 0x4000_0002 != 0;
            // FILE_SHARE_READ=1, FILE_SHARE_WRITE=2.
            if (ex_write && share & 2 == 0)
                || (want_write && sh & 2 == 0)
                || (ex_read && share & 1 == 0)
                || (want_read && sh & 1 == 0)
            {
                return Err(32); // ERROR_SHARING_VIOLATION
            }
        }
        // Ativação .stream também neste caminho (mesmo gatilho).
        let h = self.file_open(path, create, truncate);
        // file_open abre write=create; se pediram escrita sem criar
        // (OPEN_EXISTING+GENERIC_WRITE) o handle acima veio só-leitura
        // no host — reabre com escrita quando necessário.
        let h = if want_write && !create {
            if h != 0 {
                self.files.close(h);
            }
            self.files.open(path, true, false, truncate)
        } else {
            h
        };
        if h == 0 {
            return Err(2); // ERROR_FILE_NOT_FOUND
        }
        self.open_file_shares.push((h, norm, access, share));
        Ok(h)
    }

    fn file_read(&mut self, handle: u32, max: usize) -> Option<Vec<u8>> {
        if self.closed_file_handles.contains(&handle) {
            return None; // fechado pelo guest (retido só p/ mapping)
        }
        // Escritas na view aparecem no ReadFile (coerência).
        self.sync_views_of_file(handle);
        self.files.read(handle, max)
    }
    fn file_read_all(&mut self, handle: u32) -> Option<Vec<u8>> {
        if self.closed_file_handles.contains(&handle) {
            return None;
        }
        self.sync_views_of_file(handle);
        self.files.read_all(handle)
    }
    fn file_mapping_create(&mut self, handle: u32) -> u32 {
        self.file_mapping_create_ex(handle, 0, 4) // PAGE_READWRITE
    }
    fn file_mapping_create_ex(&mut self, handle: u32, size: u64, protect: u32) -> u32 {
        let h = self.next_mapping;
        if handle == 0xFFFF_FFFF {
            // Mapping anônimo (pagefile): backing próprio.
            if size == 0 || size > 512 * 1024 * 1024 {
                return 0;
            }
            self.next_mapping += 1;
            self.anon_mappings.insert(h, vec![0u8; size as usize]);
            self.mapping_sizes.insert(h, size);
            self.mapping_protect.insert(h, protect);
            return h;
        }
        if self.closed_file_handles.contains(&handle) {
            return 0; // handle já fechado pelo guest
        }
        self.sync_views_of_file(handle);
        let Some(data) = self.files.read_all(handle) else {
            return 0;
        };
        // O mapping mantém o arquivo vivo: CloseHandle(file) depois
        // disto não fecha o arquivo enquanto o mapping/view viver.
        if !self.files.retain(handle) {
            return 0;
        }
        let size = if size == 0 { data.len() as u64 } else { size };
        if size > data.len() as u64 {
            // Mapping maior que o arquivo estende o arquivo (Windows).
            let _ = self.files.write_at(handle, size - 1, &[0]);
        }
        self.next_mapping += 1;
        self.file_mappings.insert(h, handle);
        self.mapping_sizes.insert(h, size);
        self.mapping_protect.insert(h, protect);
        h
    }
    fn file_mapping_view(&mut self, mapping: u32, offset: u32, len: u32) -> u32 {
        self.file_mapping_view_ex(mapping, offset as u64, len as u64, 2) // FILE_MAP_WRITE
    }
    fn file_mapping_view_ex(&mut self, mapping: u32, offset: u64, len: u64, access: u32) -> u32 {
        if self.closed_mappings.contains(&mapping) {
            return 0; // mapping já fechado: view nova falha
        }
        let (data, file_handle) = if let Some(handle) = self.file_mappings.get(&mapping).copied() {
            self.sync_views_of_file(handle);
            match self.files.read_all(handle) {
                Some(d) => (d, handle),
                None => return 0,
            }
        } else if self.anon_mappings.contains_key(&mapping) {
            // Views anônimas existentes propagam antes de reler.
            let views: Vec<FileView> = self
                .file_views
                .iter()
                .filter(|v| v.mapping == mapping)
                .cloned()
                .collect();
            for v in &views {
                self.sync_view_to_backing(v);
            }
            match self.anon_mappings.get(&mapping) {
                Some(b) => (b.clone(), 0),
                None => return 0,
            }
        } else {
            return 0;
        };
        let map_size = self
            .mapping_sizes
            .get(&mapping)
            .copied()
            .unwrap_or(data.len() as u64);
        // offset+len além do mapping FALHA (antes zero-preenchia e
        // devolvia uma view maior que o mapping).
        if offset > map_size {
            return 0;
        }
        let view_len = if len == 0 {
            map_size - offset
        } else {
            match offset.checked_add(len) {
                Some(end) if end <= map_size => len,
                _ => return 0,
            }
        };
        if view_len == 0 || view_len > 512 * 1024 * 1024 {
            return 0;
        }
        // Acesso: FILE_MAP_WRITE=2 (ALL_ACCESS inclui o bit),
        // FILE_MAP_COPY=1 não propaga, FILE_MAP_READ=4 só lê.
        // Mapping PAGE_READONLY/PAGE_EXECUTE_READ recusa view de
        // escrita; PAGE_WRITECOPY não propaga.
        let protect = self.mapping_protect.get(&mapping).copied().unwrap_or(4);
        let readonly = matches!(protect & 0xFF, 0x02 | 0x20);
        let writecopy = matches!(protect & 0xFF, 0x08 | 0x80);
        let want_write = access & 0x0002 != 0;
        if want_write && readonly {
            return 0; // ERROR_ACCESS_DENIED
        }
        let writable = want_write && !writecopy && access & 0x0001 == 0;
        let addr = self.guest_alloc(view_len as u32, 16);
        if addr == 0 {
            return 0;
        }
        let off = offset as usize;
        let avail = data.len().saturating_sub(off).min(view_len as usize);
        if avail > 0 && self.mem.write(addr, &data[off..off + avail]).is_err() {
            self.guest_free(addr);
            return 0;
        }
        if (avail as u64) < view_len {
            // Dentro do mapping mas além do arquivo atual (truncado
            // depois do create): zeros, como páginas commitadas.
            let zeros = vec![0u8; (view_len as usize) - avail];
            let _ = self.mem.write(addr + avail as u32, &zeros);
        }
        if file_handle != 0 {
            // A view também retém o arquivo (sobrevive ao
            // CloseHandle do mapping e do arquivo).
            self.files.retain(file_handle);
        }
        self.file_views.push(FileView {
            addr,
            mapping,
            file_handle,
            offset,
            len: view_len as u32,
            writable,
        });
        addr
    }
    fn file_mapping_unview(&mut self, addr: u32) -> bool {
        let Some(pos) = self.file_views.iter().position(|v| v.addr == addr) else {
            return false;
        };
        let view = self.file_views.remove(pos);
        // Propaga (se gravável) e LIBERA a memória da view.
        self.sync_view_to_backing(&view);
        if view.file_handle != 0 {
            self.files.release(view.file_handle);
        }
        self.guest_free(addr);
        // Backing anônimo de mapping já fechado morre com a última view.
        if self.closed_mappings.contains(&view.mapping)
            && !self.file_views.iter().any(|v| v.mapping == view.mapping)
        {
            self.closed_mappings.remove(&view.mapping);
            self.anon_mappings.remove(&view.mapping);
            self.mapping_sizes.remove(&view.mapping);
            self.mapping_protect.remove(&view.mapping);
        }
        true
    }
    fn file_mapping_flush_view(&mut self, addr: u32) -> bool {
        let Some(view) = self.file_views.iter().find(|v| v.addr == addr).cloned() else {
            return false;
        };
        self.sync_view_to_backing(&view);
        true
    }
    fn file_write(&mut self, handle: u32, data: &[u8]) -> usize {
        if self.closed_file_handles.contains(&handle) {
            return 0;
        }
        // View primeiro (não perder escrita da view), depois o
        // WriteFile, e a view reflete o resultado.
        self.sync_views_of_file(handle);
        let n = self.files.write(handle, data).unwrap_or(0);
        self.refresh_views_of_file(handle);
        n
    }
    fn file_seek(&mut self, handle: u32, dist: i64, method: u32) -> Option<u32> {
        if self.closed_file_handles.contains(&handle) {
            return None;
        }
        self.files.seek(handle, dist, method)
    }
    fn file_seek64(&mut self, handle: u32, dist: i64, method: u32) -> Option<u64> {
        if self.closed_file_handles.contains(&handle) {
            return None;
        }
        self.files.seek64(handle, dist, method)
    }
    fn file_tell(&mut self, handle: u32) -> Option<u32> {
        if self.closed_file_handles.contains(&handle) {
            return None;
        }
        self.files.tell(handle)
    }
    fn file_size(&mut self, handle: u32) -> Option<u32> {
        if self.closed_file_handles.contains(&handle) {
            return None;
        }
        self.sync_views_of_file(handle);
        self.files.size(handle)
    }
    fn file_size64(&mut self, handle: u32) -> Option<u64> {
        if self.closed_file_handles.contains(&handle) {
            return None;
        }
        self.sync_views_of_file(handle);
        self.files.size64(handle)
    }
    fn file_set_end(&mut self, handle: u32) -> bool {
        if self.closed_file_handles.contains(&handle) {
            return false;
        }
        self.files.set_end(handle)
    }
    fn file_flush(&mut self, handle: u32) -> bool {
        if self.closed_file_handles.contains(&handle) {
            return false;
        }
        self.sync_views_of_file(handle);
        self.files.flush(handle)
    }
    fn file_close(&mut self, handle: u32) -> bool {
        // CloseHandle(mapping): solta a referência do mapping no
        // arquivo; views abertas continuam vivas (retêm o arquivo).
        if let Some(file_handle) = self.file_mappings.remove(&handle) {
            self.mapping_sizes.remove(&handle);
            self.mapping_protect.remove(&handle);
            self.files.release(file_handle);
            return true;
        }
        if self.anon_mappings.contains_key(&handle) && !self.closed_mappings.contains(&handle) {
            if self.file_views.iter().any(|v| v.mapping == handle) {
                // Backing vive até a última view; MapView novo falha.
                self.closed_mappings.insert(handle);
            } else {
                self.anon_mappings.remove(&handle);
                self.mapping_sizes.remove(&handle);
                self.mapping_protect.remove(&handle);
            }
            return true;
        }
        if self.closed_file_handles.contains(&handle) {
            return false; // double-close
        }
        self.sync_views_of_file(handle);
        self.open_file_shares.retain(|(h, _, _, _)| *h != handle);
        let existed = self.files.tell(handle).is_some();
        let closed = self.files.close(handle);
        if existed && closed {
            // O guest não usa mais o handle, mesmo que um mapping
            // retenha o arquivo aberto no VFS.
            self.closed_file_handles.insert(handle);
        }
        closed
    }
    fn file_attributes(&self, path: &str) -> u32 {
        self.files.attributes(path)
    }
    fn file_exists(&mut self, path: &str) -> bool {
        self.files.exists(path)
    }
    fn file_metadata(&self, path: &str) -> Option<(u32, u32, u32)> {
        self.files.metadata_of(path)
    }
    fn file_create_dir(&self, path: &str) -> bool {
        self.files.create_dir(path)
    }
    fn file_remove(&self, path: &str) -> bool {
        self.files.remove(path)
    }
    fn file_remove_dir(&self, path: &str) -> bool {
        self.files.remove_dir(path)
    }
    fn file_find_first(&mut self, pattern: &str) -> Option<(u32, String, u32, u32)> {
        self.files
            .find_first(pattern)
            .map(|(h, e)| (h, e.name, e.attributes, e.size))
    }
    fn file_find_next(&mut self, handle: u32) -> Option<(String, u32, u32)> {
        self.files
            .find_next(handle)
            .map(|e| (e.name, e.attributes, e.size))
    }
    fn file_find_close(&mut self, handle: u32) -> bool {
        self.files.find_close(handle)
    }

    fn registry_open(&mut self, path: &str) -> u32 {
        self.registry_open_impl(path, false)
    }
    fn registry_create(&mut self, path: &str) -> u32 {
        self.registry_open_impl(path, true)
    }
    fn registry_close(&mut self, handle: u32) {
        self.registry_handles.retain(|(h, _)| *h != handle);
    }
    fn registry_handle_path(&self, handle: u32) -> Option<String> {
        self.registry_handles
            .iter()
            .find(|(h, _)| *h == handle)
            .map(|(_, p)| p.clone())
    }
    fn registry_get(&mut self, handle: u32, name: &str) -> Option<(u32, Vec<u8>)> {
        let path = self.registry_handle_path(handle)?;
        let key = Self::registry_value_key(&path, name);
        self.registry.get(&key).cloned()
    }
    fn registry_set(&mut self, handle: u32, name: &str, ty: u32, data: Vec<u8>) {
        if let Some(path) = self.registry_handle_path(handle) {
            self.registry_add_key(&path);
            let key = Self::registry_value_key(&path, name);
            if !name.is_empty() {
                // Caixa da primeira criação do valor vence.
                self.registry_value_case
                    .entry(key.clone())
                    .or_insert_with(|| name.to_string());
            }
            self.registry.insert(key, (ty, data));
            self.registry_save();
        }
    }
    fn registry_enum_value(&mut self, handle: u32, index: u32) -> Option<(String, u32, Vec<u8>)> {
        let path = self.registry_handle_path(handle)?;
        let prefix = format!("{path}\\");
        let case = self.registry_value_case.clone();
        let mut vals: Vec<(String, u32, Vec<u8>)> = self
            .registry
            .iter()
            .filter_map(|(k, (ty, data))| {
                let rest = k.strip_prefix(&prefix)?;
                // Valor direto da chave (sem subchave no meio).
                if rest.contains('\\') {
                    None
                } else {
                    let display = case.get(k).cloned().unwrap_or_else(|| rest.to_string());
                    Some((display, *ty, data.clone()))
                }
            })
            .collect();
        vals.sort_by(|a, b| a.0.cmp(&b.0));
        vals.into_iter().nth(index as usize)
    }
    fn registry_enum_key(&mut self, handle: u32, index: u32) -> Option<String> {
        let path = self.registry_handle_path(handle)?;
        let prefix = if path.is_empty() {
            String::new()
        } else {
            format!("{path}\\")
        };
        let mut subs: Vec<String> = Vec::new();
        for k in &self.registry_keys {
            if let Some(rest) = k.strip_prefix(&prefix) {
                if !rest.is_empty() {
                    let first_lower = rest.split('\\').next().unwrap_or(rest);
                    let full_lower = format!("{prefix}{first_lower}");
                    let first = self
                        .registry_key_case
                        .get(&full_lower)
                        .and_then(|d| d.rsplit('\\').next())
                        .unwrap_or(first_lower)
                        .to_string();
                    if !subs.iter().any(|x| x.eq_ignore_ascii_case(&first)) {
                        subs.push(first);
                    }
                }
            }
        }
        subs.sort_by_key(|x| x.to_ascii_lowercase());
        subs.into_iter().nth(index as usize)
    }
    fn registry_delete_value(&mut self, handle: u32, name: &str) -> bool {
        let Some(path) = self.registry_handle_path(handle) else {
            return false;
        };
        let key = Self::registry_value_key(&path, name);
        let removed = self.registry.remove(&key).is_some();
        if removed {
            self.registry_value_case.remove(&key);
        }
        if removed {
            self.registry_save();
        }
        removed
    }
    fn registry_delete_key(&mut self, handle: u32, sub: &str) -> u32 {
        let Some(path) = self.registry_handle_path(handle) else {
            return 6; // ERROR_INVALID_HANDLE
        };
        let target = if sub.is_empty() {
            path.clone()
        } else if path.is_empty() {
            sub.trim_matches('\\').to_ascii_lowercase()
        } else {
            format!("{path}\\{}", sub.trim_matches('\\').to_ascii_lowercase())
        };
        if !self.registry_key_exists(&target) {
            return 2; // ERROR_FILE_NOT_FOUND
        }
        let prefix = format!("{target}\\");
        // Com subchaves: ERROR_ACCESS_DENIED, como no Windows.
        if self.registry_keys.iter().any(|k| k.starts_with(&prefix)) {
            return 5;
        }
        self.registry.retain(|k, _| !k.starts_with(&prefix));
        self.registry_value_case
            .retain(|k, _| !k.starts_with(&prefix));
        self.registry_keys.remove(&target);
        self.registry_key_case.remove(&target);
        self.registry_save();
        0
    }
    fn registry_query_info(&mut self, handle: u32) -> Option<(u32, u32)> {
        let path = self.registry_handle_path(handle)?;
        let prefix = format!("{path}\\");
        let mut subs: Vec<String> = Vec::new();
        for k in &self.registry_keys {
            if let Some(rest) = k.strip_prefix(&prefix) {
                let first = rest.split('\\').next().unwrap_or(rest).to_string();
                if !subs.contains(&first) {
                    subs.push(first);
                }
            }
        }
        let values = self
            .registry
            .keys()
            .filter(|k| {
                k.strip_prefix(&prefix)
                    .map(|rest| !rest.contains('\\'))
                    .unwrap_or(false)
            })
            .count();
        Some((subs.len() as u32, values as u32))
    }

    fn load_library(&mut self, name: &str) -> u32 {
        // Handle sintético estável por nome.
        let mut h = 0x0040_0000u32;
        for b in name.bytes() {
            h = h.wrapping_mul(31).wrapping_add(b as u32) | 0x0040_0000;
        }
        self.loaded_libs.insert(h, name.to_string());
        h
    }

    fn load_guest_module(&mut self, name: &str) -> Option<u32> {
        // Só tenta carregar se o arquivo existir no diretório do jogo.
        // (basename por '/' e '\\' — ver `load_guest_dll`.)
        let short = name.rsplit(['/', '\\']).next().unwrap_or(name).to_string();
        self.read_guest_dll_bytes(&short)?;
        self.load_guest_dll(&short).ok()
    }

    fn resolve_import(&mut self, dll: &str, func: &str) -> Address {
        // Exportação de DLL do guest?
        if let Ok(addr) = self.export_address(dll, func) {
            return addr;
        }
        self.thunks.register(dll, func)
    }

    fn library_name(&self, handle: u32) -> Option<String> {
        self.loaded_libs.get(&handle).cloned()
    }

    fn guest_alloc(&mut self, size: u32, align: u32) -> Address {
        let align = align.max(1);
        // 1) Reuso (round 6): procura um bloco livre que caiba
        // (first-fit, em ordem de endereço). O bloco pode ser dividido:
        // o resto (cabeça e/ou cauda) volta para a free-list; fragmentos
        // < 8 bytes são descartados (nunca seriam reutilizáveis). O
        // tamanho 0 não usa a free-list (cai no bump, como antes).
        // `align` é sempre potência de 2 nos chamadores (1, 2, 8, 0x1000).
        if size > 0 {
            let mut found: Option<(Address, u32)> = None;
            for (&addr, &fsize) in self.free_blocks.iter() {
                let base = (addr + align - 1) & !(align - 1);
                if (base as u64) + (size as u64) <= (addr as u64) + (fsize as u64) {
                    found = Some((addr, fsize));
                    break;
                }
            }
            if let Some((addr, fsize)) = found {
                let base = (addr + align - 1) & !(align - 1);
                let end = base.wrapping_add(size);
                self.free_blocks.remove(&addr);
                // Cabeça (entre o início do bloco e a base alinhada).
                if base > addr {
                    let head = base - addr;
                    if head >= 8 {
                        self.free_blocks.insert(addr, head);
                    }
                }
                // Cauda (depois do fim do bloco usado).
                let block_end = addr.wrapping_add(fsize);
                if end < block_end {
                    let tail = block_end - end;
                    if tail >= 8 {
                        self.free_blocks.insert(end, tail);
                    }
                }
                self.alloc_sizes.insert(base, size);
                return base;
            }
        }
        // 2) Bump: como antes.
        let base = (self.heap_cursor + align - 1) & !(align - 1);
        let end = base.wrapping_add(size);
        if end > self.heap_limit {
            return 0;
        }
        // Garante que a região esteja mapeada e legível/gravável.
        let page_start = base & !0xFFF;
        let page_end = (end + 0xFFF) & !0xFFF;
        let _ = self.mem.map_region(
            page_start,
            (page_end - page_start) as usize,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        );
        self.heap_cursor = end;
        // Registra o tamanho exato (para `HeapSize`).
        self.alloc_sizes.insert(base, size);
        base
    }

    fn guest_free(&mut self, addr: Address) -> bool {
        // Tira de `alloc_sizes` (o bloco deixa de ser "vivo" para
        // `HeapSize`/`HeapValidate`) e insere na free-list, coalescendo
        // com os vizinhos imediatos. Bloco de tamanho 0 não entra na
        // free-list (nunca seria reutilizável). Endereço desconhecido
        // (já liberado ou nunca alocado) é `false` e nada é feito.
        let Some(size) = self.alloc_sizes.remove(&addr) else {
            return false;
        };
        if size == 0 {
            return true;
        }
        let mut start = addr;
        let mut end = addr.wrapping_add(size);
        // Vizinho anterior: o maior endereço < addr.
        if let Some((&prev, &psize)) = self.free_blocks.range(..addr).next_back() {
            if prev.wrapping_add(psize) == addr {
                start = prev;
                self.free_blocks.remove(&prev);
            }
        }
        // Vizinho posterior: o menor endereço >= addr.
        if let Some((&next, &nsize)) = self.free_blocks.range(addr..).next() {
            if end == next {
                end = next.wrapping_add(nsize);
                self.free_blocks.remove(&next);
            }
        }
        self.free_blocks.insert(start, end.wrapping_sub(start));
        true
    }

    fn is_live_alloc(&self, addr: Address) -> bool {
        self.alloc_sizes.contains_key(&addr)
    }

    fn unload_library(&mut self, handle: u32) -> bool {
        self.loaded_libs.remove(&handle).is_some()
    }

    fn set_file_attributes(&mut self, path: &str, attrs: u32) -> bool {
        self.files.set_attributes(path, attrs)
    }

    fn host_path(&self, win_path: &str) -> Option<std::path::PathBuf> {
        self.files.resolve(win_path)
    }

    fn winmm_state(&mut self) -> Option<&mut emu_api::hle::WinmmState> {
        Some(&mut self.winmm)
    }

    fn volume_label(&self, drive: u8) -> Option<String> {
        // O ISO montado é o CD-ROM virtual (drive D:, o mesmo que
        // `GetDriveTypeA` anuncia como DRIVE_CDROM): o rótulo vem do
        // PVD do ISO9660, não de um hardcode por jogo (ACHADO-042).
        if drive == b'D' {
            self.files.iso_volume_label().filter(|s| !s.is_empty())
        } else {
            None
        }
    }

    fn d3d_create_texture(
        &mut self,
        device: Address,
        width: u32,
        height: u32,
        levels: u32,
        usage: u32,
        format: u32,
        pool: u32,
    ) -> EmuResult<Address> {
        crate::d3d8::d3d_device_create_texture(
            self, device, width, height, levels, usage, format, pool, 0,
        )
    }

    fn d3d_upload_texture(&mut self, texture: Address, level: u32) -> EmuResult<()> {
        crate::d3d8::submit_texture_upload(self, texture, level, None);
        Ok(())
    }

    fn tls_alloc(&mut self) -> u32 {
        let idx = self.tls.len() as u32;
        self.tls.push(0);
        idx
    }

    fn tls_get(&self, index: u32) -> u32 {
        self.tls.get(index as usize).copied().unwrap_or(0)
    }

    fn tls_set(&mut self, index: u32, value: u32) {
        if let Some(slot) = self.tls.get_mut(index as usize) {
            *slot = value;
        }
        self.tls_mirror(index, value);
    }

    fn tls_free(&mut self, index: u32) {
        if let Some(slot) = self.tls.get_mut(index as usize) {
            *slot = 0;
        }
        self.tls_mirror(index, 0);
    }

    fn heap_size(&self, addr: Address) -> u32 {
        self.alloc_sizes.get(&addr).copied().unwrap_or(0)
    }

    fn now_micros(&self) -> u64 {
        // Pausado: instante congelado, sem dilatação nem vazamento
        // do teto anti-espiral (ver `raw_now_micros`).
        if let Some(paused_at) = self.wall_paused_at {
            return paused_at;
        }
        let raw = self.raw_now_micros();
        // Anti-espiral: depois do primeiro Present, o relógio do guest
        // avança no máximo `cap` por frame apresentado. Se o update de
        // passo fixo custa mais que o passo (Madagascar no JIT do
        // celular: ~65 ms de update contra passo de 16,7 ms), sem teto
        // o acumulador do jogo cresce sem fim e o render nunca volta;
        // com teto o relógio segura, o acumulador drena em poucos
        // updates e o jogo segue em câmera lenta — o mesmo que um
        // clamp de delta faz num engine moderno. Monotônico: o teto só
        // segura o avanço, nunca volta o relógio.
        let guest = raw.saturating_sub(self.antispiral_lag_micros);
        let cap = self.antispiral_cap_micros();
        if cap > 0 {
            if let Some(anchor) = self.antispiral_anchor_micros {
                let ceiling = anchor.saturating_add(cap);
                if guest > ceiling {
                    // Vazamento lento além do teto (1/8 da taxa bruta):
                    // um teto duro congelaria o relógio e um wait de
                    // load baseado em tempo nunca expiraria sem
                    // Present (medido: Madagascar preso em frames=2).
                    // A 1/8, timeouts sempre expiram e o update de
                    // passo fixo ainda drena: update de 65 ms brutos
                    // avança ~8 ms do guest < passo de 16,7 ms.
                    return ceiling + (guest - ceiling) / 8;
                }
            }
        }
        guest
    }

    fn timer_set_event(&mut self, delay_ms: u32, callback: u32, user: u32, flags: u32) -> u32 {
        let delay_ms = delay_ms.max(1);
        let kind = match flags & 0x30 {
            0x10 => TimerKind::EventSet,
            0x20 => TimerKind::EventPulse,
            _ => TimerKind::Function,
        };
        let id = self.next_timer_id;
        self.next_timer_id += 1;
        let next_fire = self.now_micros() + delay_ms as u64 * 1000;
        self.timers.push(TimeEvent {
            id,
            delay_ms,
            callback,
            user,
            periodic: flags & 1 != 0,
            kind,
            next_fire,
            created_frame: self.frames,
        });
        id
    }

    fn timer_kill_event(&mut self, id: u32) -> bool {
        if let Some(i) = self.timers.iter().position(|t| t.id == id) {
            self.timers.remove(i);
            true
        } else {
            false
        }
    }

    fn tick_count(&self) -> u32 {
        (self.now_micros() / 1000) as u32
    }

    fn executed(&self) -> u64 {
        self.instructions
    }

    fn module_path(&self) -> String {
        self.module_path.clone()
    }
}

#[cfg(test)]
mod opstats_tests {
    use super::*;
    use emu_api::memory::GuestMemory;

    fn machine_with_code(code: &[u8]) -> Machine {
        let mut m = Machine::new().unwrap();
        m.mem
            .map_region(
                0x1000,
                0x1000,
                emu_api::memory::perms::READ
                    | emu_api::memory::perms::WRITE
                    | emu_api::memory::perms::EXEC,
            )
            .unwrap();
        m.mem.write(0x1000, code).unwrap();
        m.regs.eip = 0x1000;
        m
    }

    #[test]
    fn is_sse_op2_cobre_os_bracos_do_decode_sse() {
        for op2 in [
            0x10, 0x11, 0x28, 0x2C, 0x2E, 0x58, 0x5D, 0x5F, 0x6F, 0x70, 0xAE, 0xC6, 0xD1, 0xEF,
            0xF6, 0xFB,
        ] {
            assert!(is_sse_op2(op2), "op2 {op2:#04x} devia ser SSE");
        }
        // Fora: EMMS, PREFETCH, MASKMOVQ, jcc/setcc/movzx.
        for op2 in [0x0D, 0x18, 0x1F, 0x77, 0x80, 0x8F, 0x90, 0xB6, 0xF7, 0xFF] {
            assert!(!is_sse_op2(op2), "op2 {op2:#04x} nao devia ser SSE");
        }
    }

    #[test]
    fn mnemonic_detalha_sse_com_e_sem_prefixo() {
        // movaps xmm0, [mem] (0F 28) — sem prefixo.
        let m = machine_with_code(&[0x0F, 0x28, 0x05, 0x00, 0x00, 0x00, 0x00]);
        assert_eq!(m.current_mnemonic().as_deref(), Some("sse:--_28"));
        // movdqa xmm0, [mem] (66 0F 6F).
        let m = machine_with_code(&[0x66, 0x0F, 0x6F, 0x05, 0x00, 0x00, 0x00, 0x00]);
        assert_eq!(m.current_mnemonic().as_deref(), Some("sse:66_6f"));
        // addss xmm0, xmm1 (F3 0F 58 C1).
        let m = machine_with_code(&[0xF3, 0x0F, 0x58, 0xC1]);
        assert_eq!(m.current_mnemonic().as_deref(), Some("sse:f3_58"));
        // jcc rel32 (0F 80) agora tem detalhe por op2.
        let m = machine_with_code(&[0x0F, 0x80, 0x00, 0x00, 0x00, 0x00]);
        assert_eq!(m.current_mnemonic().as_deref(), Some("two_byte:80"));
        // mov 16 bits (66 89) tem detalhe por opcode seguinte.
        let m = machine_with_code(&[0x66, 0x89, 0xC3]);
        assert_eq!(m.current_mnemonic().as_deref(), Some("66:89"));
    }

    #[test]
    fn mnemonic_detalha_grupos_e_two_byte() {
        // F6 /0 = TEST r/m8, imm8.
        let m = machine_with_code(&[0xF6, 0xC0, 0x00]);
        assert_eq!(m.current_mnemonic().as_deref(), Some("f6:0"));
        // F6 /6 = DIV r/m8.
        let m = machine_with_code(&[0xF6, 0xF0]);
        assert_eq!(m.current_mnemonic().as_deref(), Some("f6:6"));
        // F7 /3 = NEG r/m32.
        let m = machine_with_code(&[0xF7, 0xD8]);
        assert_eq!(m.current_mnemonic().as_deref(), Some("f7:3"));
        // 80 /0 = ADD r/m8, imm8; /3 = SBB r/m8, imm8.
        let m = machine_with_code(&[0x80, 0xC0, 0x00]);
        assert_eq!(m.current_mnemonic().as_deref(), Some("80:0"));
        let m = machine_with_code(&[0x80, 0xD8, 0x00]);
        assert_eq!(m.current_mnemonic().as_deref(), Some("80:3"));
        // 0F 80 = jcc rel32 (JO); 0F B6 = MOVZX.
        let m = machine_with_code(&[0x0F, 0x80, 0x00, 0x00, 0x00, 0x00]);
        assert_eq!(m.current_mnemonic().as_deref(), Some("two_byte:80"));
        let m = machine_with_code(&[0x0F, 0xB6, 0xC0]);
        assert_eq!(m.current_mnemonic().as_deref(), Some("two_byte:b6"));
        // 0F 28 continua SSE (o detalhe SSE tem precedência).
        let m = machine_with_code(&[0x0F, 0x28, 0x05, 0x00, 0x00, 0x00, 0x00]);
        assert_eq!(m.current_mnemonic().as_deref(), Some("sse:--_28"));
    }
}

#[cfg(test)]
mod wsock_oleaut_tests {
    use super::*;
    use emu_api::hle::HleContext as _;
    use emu_api::memory::GuestMemory as _;

    const STACK: u32 = 0x7FFF_0000;

    fn call(m: &mut Machine, dll: &str, name: &str, args: &[u32]) -> u32 {
        let handler = m
            .hle
            .resolve(dll, name)
            .unwrap_or_else(|| panic!("{dll}!{name} nao resolve"))
            .handler;
        let _ = m.mem.map_region(
            STACK,
            0x1_0000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        );
        m.regs.esp = STACK;
        m.memory_write_u32(STACK, 0xDEAD_0000).unwrap();
        for (i, a) in args.iter().enumerate() {
            m.memory_write_u32(STACK + 4 + 4 * i as u32, *a).unwrap();
        }
        handler(m).unwrap()
    }

    fn rd32(m: &mut Machine, addr: u32) -> u32 {
        m.memory_read_u32(addr).unwrap()
    }
    fn rd16(m: &mut Machine, addr: u32) -> u16 {
        let mut b = [0u8; 2];
        m.memory_read_buf(addr, &mut b).unwrap();
        u16::from_le_bytes(b)
    }
    fn wr_wide(m: &mut Machine, s: &str) -> u32 {
        let addr = m.guest_alloc(s.len() as u32 * 2 + 2, 2);
        let mut bytes = Vec::new();
        for u in s.encode_utf16().chain(std::iter::once(0u16)) {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        m.memory_write_buf(addr, &bytes).unwrap();
        addr
    }

    #[test]
    fn registro_resolve_wsock_e_oleaut() {
        let m = Machine::new().unwrap();
        for (dll, name) in [
            ("wsock32.dll", "WSAStartup"),
            ("wsock32.dll", "WSACleanup"),
            ("wsock32.dll", "ord#116"),
            ("wsock32.dll", "socket"),
            ("wsock32.dll", "__WSAFDIsSet"),
            ("wsock32.dll", "htons"),
            ("oleaut32.dll", "SysAllocString"),
            ("oleaut32.dll", "SysStringLen"),
            ("oleaut32.dll", "VariantInit"),
            ("oleaut32.dll", "VariantClear"),
            ("oleaut32.dll", "SafeArrayCreate"),
            ("oleaut32.dll", "SafeArrayPtrOfIndex"),
        ] {
            assert!(m.hle.resolve(dll, name).is_some(), "{dll}!{name}");
        }
    }

    // Um único teste para todo o estado do wsock32: o refcount do
    // WSAStartup é um estático do processo (precedente COM_INIT_COUNT),
    // então checks dependentes da contagem não podem rodar em paralelo.
    #[test]
    fn wsock_fluxo_completo() {
        let mut m = Machine::new().unwrap();
        // htons/htonl round-trip (puros, sem estado).
        let swapped = call(&mut m, "wsock32.dll", "htons", &[0x1234]);
        assert_eq!(swapped, 0x3412);
        assert_eq!(call(&mut m, "wsock32.dll", "ntohs", &[swapped]), 0x1234);
        assert_eq!(
            call(&mut m, "wsock32.dll", "htonl", &[0x1234_5678]),
            0x7856_3412
        );
        assert_eq!(
            call(&mut m, "wsock32.dll", "ntohl", &[0x7856_3412]),
            0x1234_5678
        );

        // WSAStartup escreve WSADATA com wVersion 2.2.
        let wsadata = m.guest_alloc(512, 8);
        assert_eq!(
            call(&mut m, "wsock32.dll", "WSAStartup", &[0x0101, wsadata]),
            0
        );
        assert_eq!(rd16(&mut m, wsadata), 0x0202);
        let mut desc = [0u8; 11];
        m.memory_read_buf(wsadata + 4, &mut desc).unwrap();
        assert_eq!(&desc, b"WinSock 2.2");

        // socket fake + operações básicas.
        let sock = call(&mut m, "wsock32.dll", "socket", &[2, 1, 0]);
        assert_ne!(sock, 0);
        assert_ne!(sock, 0xFFFF_FFFF);
        let sa = m.guest_alloc(16, 2);
        assert_eq!(call(&mut m, "wsock32.dll", "bind", &[sock, sa, 16]), 0);
        assert_eq!(call(&mut m, "wsock32.dll", "connect", &[sock, sa, 16]), 0);
        assert_eq!(call(&mut m, "wsock32.dll", "send", &[sock, sa, 5, 0]), 5);
        assert_eq!(call(&mut m, "wsock32.dll", "recv", &[sock, sa, 5, 0]), 0);

        // __WSAFDIsSet sobre um fd_set {count, [sock, 999]}.
        let set = m.guest_alloc(4 + 64 * 4, 4);
        m.memory_write_u32(set, 2).unwrap();
        m.memory_write_u32(set + 4, sock).unwrap();
        m.memory_write_u32(set + 8, 999).unwrap();
        assert_eq!(call(&mut m, "wsock32.dll", "__WSAFDIsSet", &[sock, set]), 1);
        assert_eq!(
            call(&mut m, "wsock32.dll", "__WSAFDIsSet", &[12345, set]),
            0
        );

        // gethostname.
        let host = m.guest_alloc(64, 1);
        assert_eq!(call(&mut m, "wsock32.dll", "gethostname", &[host, 64]), 0);
        let mut name = [0u8; 10];
        m.memory_read_buf(host, &mut name).unwrap();
        assert_eq!(&name, b"localhost\0");

        // gethostbyname: NULL + WSAHOST_NOT_FOUND (11001).
        let name_ptr = m.guest_alloc(16, 1);
        m.memory_write_buf(name_ptr, b"example.com\0").unwrap();
        assert_eq!(call(&mut m, "wsock32.dll", "gethostbyname", &[name_ptr]), 0);
        assert_eq!(call(&mut m, "wsock32.dll", "WSAGetLastError", &[]), 11001);

        // inet_addr/inet_ntoa.
        let ip_ptr = m.guest_write_str("127.0.0.1");
        let ip = call(&mut m, "wsock32.dll", "inet_addr", &[ip_ptr]);
        assert_eq!(ip, 0x0100_007F);
        let s_ptr = call(&mut m, "wsock32.dll", "inet_ntoa", &[ip]);
        let bytes = m.memory_read_cstr(s_ptr, 32).unwrap();
        assert_eq!(bytes, b"127.0.0.1");

        // closesocket válido, depois inválido com WSANOTNITSOCK.
        assert_eq!(call(&mut m, "wsock32.dll", "closesocket", &[sock]), 0);
        assert_eq!(
            call(&mut m, "wsock32.dll", "closesocket", &[sock]),
            0xFFFF_FFFF
        );
        assert_eq!(call(&mut m, "wsock32.dll", "WSAGetLastError", &[]), 10038);

        // ord#116 == WSACleanup (spec do Wine): zera o refcount.
        assert_eq!(call(&mut m, "wsock32.dll", "ord#116", &[]), 0);
        assert_eq!(
            call(&mut m, "wsock32.dll", "socket", &[2, 1, 0]),
            0xFFFF_FFFF
        );
        assert_eq!(call(&mut m, "wsock32.dll", "WSAGetLastError", &[]), 10093);
    }

    #[test]
    fn oleaut_bstr_e_variant() {
        let mut m = Machine::new().unwrap();
        // SysAllocString("hello") -> len 5, byte len 10, prefixo u32.
        let src = wr_wide(&mut m, "hello");
        let bstr = call(&mut m, "oleaut32.dll", "SysAllocString", &[src]);
        assert_ne!(bstr, 0);
        assert_eq!(rd32(&mut m, bstr - 4), 10);
        assert_eq!(call(&mut m, "oleaut32.dll", "SysStringLen", &[bstr]), 5);
        assert_eq!(
            call(&mut m, "oleaut32.dll", "SysStringByteLen", &[bstr]),
            10
        );
        assert_eq!(call(&mut m, "oleaut32.dll", "SysStringLen", &[0]), 0);

        // SysAllocStringLen(NULL, 3): 3 unidades zeradas.
        let empty = call(&mut m, "oleaut32.dll", "SysAllocStringLen", &[0, 3]);
        assert_ne!(empty, 0);
        assert_eq!(call(&mut m, "oleaut32.dll", "SysStringLen", &[empty]), 3);
        assert_eq!(rd16(&mut m, empty), 0);

        // SysReAllocString(&bstr, "hi!").
        let slot = m.guest_alloc(4, 4);
        m.memory_write_u32(slot, bstr).unwrap();
        let src2 = wr_wide(&mut m, "hi!");
        assert_eq!(
            call(&mut m, "oleaut32.dll", "SysReAllocString", &[slot, src2]),
            0
        );
        let bstr2 = rd32(&mut m, slot);
        assert_eq!(call(&mut m, "oleaut32.dll", "SysStringLen", &[bstr2]), 3);
        call(&mut m, "oleaut32.dll", "SysFreeString", &[bstr2]);
        call(&mut m, "oleaut32.dll", "SysFreeString", &[empty]);

        // VariantInit zera (VT_EMPTY); VariantClear com VT_BSTR libera e zera.
        let var = m.guest_alloc(16, 8);
        m.memory_write_buf(var, &[0xFFu8; 16]).unwrap();
        call(&mut m, "oleaut32.dll", "VariantInit", &[var]);
        assert_eq!(rd16(&mut m, var), 0);
        assert_eq!(rd32(&mut m, var + 8), 0);

        let src3 = wr_wide(&mut m, "x");
        let bx = call(&mut m, "oleaut32.dll", "SysAllocString", &[src3]);
        m.memory_write_buf(var, &[0xFFu8; 16]).unwrap();
        m.memory_write_buf(var, &8u16.to_le_bytes()).unwrap(); // vt=VT_BSTR
        m.memory_write_u32(var + 8, bx).unwrap();
        assert_eq!(call(&mut m, "oleaut32.dll", "VariantClear", &[var]), 0);
        assert_eq!(rd16(&mut m, var), 0);
        assert_eq!(rd32(&mut m, var + 8), 0);

        // VariantCopy de VT_I4.
        let vsrc = m.guest_alloc(16, 8);
        let vdst = m.guest_alloc(16, 8);
        call(&mut m, "oleaut32.dll", "VariantInit", &[vsrc]);
        call(&mut m, "oleaut32.dll", "VariantInit", &[vdst]);
        m.memory_write_buf(vsrc, &3u16.to_le_bytes()).unwrap(); // VT_I4
        m.memory_write_u32(vsrc + 8, 42).unwrap();
        assert_eq!(
            call(&mut m, "oleaut32.dll", "VariantCopy", &[vdst, vsrc]),
            0
        );
        assert_eq!(rd16(&mut m, vdst), 3);
        assert_eq!(rd32(&mut m, vdst + 8), 42);
    }

    #[test]
    fn oleaut_safearray() {
        let mut m = Machine::new().unwrap();
        // bounds: dim0 {elems=3, lbound=0}, dim1 {elems=4, lbound=5}
        let bounds = m.guest_alloc(16, 4);
        m.memory_write_u32(bounds, 3).unwrap();
        m.memory_write_u32(bounds + 4, 0).unwrap();
        m.memory_write_u32(bounds + 8, 4).unwrap();
        m.memory_write_u32(bounds + 12, 5).unwrap();
        // VT_I4=3, 2 dims
        let psa = call(&mut m, "oleaut32.dll", "SafeArrayCreate", &[3, 2, bounds]);
        assert_ne!(psa, 0);
        assert_eq!(call(&mut m, "oleaut32.dll", "SafeArrayGetDim", &[psa]), 2);

        let out = m.guest_alloc(4, 4);
        assert_eq!(
            call(&mut m, "oleaut32.dll", "SafeArrayGetLBound", &[psa, 2, out]),
            0
        );
        assert_eq!(rd32(&mut m, out), 5);
        assert_eq!(
            call(&mut m, "oleaut32.dll", "SafeArrayGetUBound", &[psa, 2, out]),
            0
        );
        assert_eq!(rd32(&mut m, out), 8);

        let pvslot = m.guest_alloc(4, 4);
        assert_eq!(
            call(
                &mut m,
                "oleaut32.dll",
                "SafeArrayAccessData",
                &[psa, pvslot]
            ),
            0
        );
        let data = rd32(&mut m, pvslot);
        assert_ne!(data, 0);

        // PtrOfIndex([1,6]) = data + (1*4 + (6-5)) * 4 = data + 20
        let idx = m.guest_alloc(8, 4);
        m.memory_write_u32(idx, 1).unwrap();
        m.memory_write_u32(idx + 4, 6).unwrap();
        assert_eq!(
            call(
                &mut m,
                "oleaut32.dll",
                "SafeArrayPtrOfIndex",
                &[psa, idx, pvslot]
            ),
            0
        );
        assert_eq!(rd32(&mut m, pvslot), data + 20);
        m.memory_write_u32(data + 20, 777).unwrap();
        assert_eq!(rd32(&mut m, data + 20), 777);

        assert_eq!(
            call(&mut m, "oleaut32.dll", "SafeArrayUnaccessData", &[psa]),
            0
        );
        assert_eq!(call(&mut m, "oleaut32.dll", "SafeArrayDestroy", &[psa]), 0);
    }
}

#[cfg(test)]
mod wallclock_tests {
    use super::*;
    use emu_api::hle::HleContext;

    /// Modo determinístico (padrão headless): fórmula intacta —
    /// `max(clock_micros, instructions/3)` — e `advance_clock` soma.
    #[test]
    fn deterministico_formula_intacta() {
        let mut m = Machine::new().unwrap();
        assert!(!m.wallclock());
        assert_eq!(m.now_micros(), 0);
        m.instructions = 3_000_000;
        assert_eq!(m.now_micros(), 1_000_000);
        // advance_clock soma no clock_micros; now é o max dos dois.
        m.advance_clock(2_000_000);
        assert_eq!(m.now_micros(), 2_000_000);
        assert_eq!(m.tick_count(), 2000);
    }

    /// Modo parede: `now_micros` acompanha o tempo real e `Sleep`
    /// (advance_clock) espera de verdade sem adiantar o relógio além
    /// do tempo que passou.
    #[test]
    fn parede_acompanha_tempo_real_e_sleep_espera() {
        let mut m = Machine::new().unwrap();
        m.set_wallclock(true);
        assert!(m.wallclock());
        let t0 = m.now_micros();
        let host0 = std::time::Instant::now();
        m.advance_clock(30_000); // Sleep(30) sem outra thread pronta
        let host_ms = host0.elapsed().as_millis() as u64;
        let guest_ms = (m.now_micros() - t0) / 1000;
        assert!(host_ms >= 25, "host dormiu só {host_ms} ms");
        assert!(
            (25..2000).contains(&guest_ms),
            "guest avançou {guest_ms} ms num sleep de 30 ms"
        );
        // tick_count consistente com now_micros.
        assert_eq!(m.tick_count() as u64, m.now_micros() / 1000);
    }

    /// Trocar de modo não faz o tempo saltar para o guest.
    #[test]
    fn troca_de_modo_sem_salto() {
        let mut m = Machine::new().unwrap();
        m.advance_clock(5_000_000); // 5 s virtuais
        assert_eq!(m.now_micros(), 5_000_000);
        m.set_wallclock(true);
        let on = m.now_micros();
        assert!(
            (5_000_000..5_100_000).contains(&on),
            "ao ligar o modo parede: {on}"
        );
        m.set_wallclock(false);
        let off = m.now_micros();
        assert!(
            (5_000_000..5_100_000).contains(&off),
            "ao desligar o modo parede: {off}"
        );
        // Determinístico de novo: advance_clock volta a somar.
        m.advance_clock(1_000_000);
        assert!(m.now_micros() >= 6_000_000);
    }

    /// Ritmo do Present: no modo parede, presents seguidos respeitam o
    /// intervalo; no determinístico, pace_present é no-op.
    #[test]
    fn pace_present_ritma_no_modo_parede() {
        let mut m = Machine::new().unwrap();
        // Determinístico: sem espera mesmo com intervalo armado.
        m.present_interval_micros = 8_333;
        let t0 = std::time::Instant::now();
        for _ in 0..4 {
            m.pace_present();
        }
        assert!(t0.elapsed().as_millis() < 20, "determinístico esperou");

        m.set_wallclock(true);
        m.present_interval_micros = 8_333; // 120 Hz
        m.present_next = None;
        let t0 = std::time::Instant::now();
        for _ in 0..6 {
            m.pace_present();
        }
        let ms = t0.elapsed().as_millis() as u64;
        // 1ª chamada sem amostra e 2ª ancora o grid; da 3ª em diante
        // cada present espera um intervalo: 4 x 8,3 ms ~ 33 ms.
        assert!((25..1000).contains(&ms), "6 presents levaram {ms} ms");

        // Jogo mais lento que o refresh (trabalho médio de 22 ms >
        // intervalo de 8,3 ms): o ritmo adaptativo não segura nada.
        m.present_work_ema_micros = 22_000;
        m.present_next = None;
        m.present_last_end = None;
        let t0 = std::time::Instant::now();
        for _ in 0..4 {
            m.pace_present();
        }
        assert!(
            t0.elapsed().as_millis() < 20,
            "jogo lento foi segurado pelo ritmo"
        );
    }
    /// Anti-espiral: teto de avanço por frame apresentado. Sem teto
    /// (determinístico padrão) nada muda; com teto, um frame que
    /// "custa" 10 s virtuais só avança o relógio do guest até o teto,
    /// o excesso é perdoado no Present e o próximo frame avança do
    /// ponto preso (câmera lenta, sem dívida e sem voltar o relógio).
    #[test]
    fn antispiral_teto_por_frame() {
        let mut m = Machine::new().unwrap();
        m.antispiral_cap_env = Some(100_000); // 100 ms
                                              // Antes do primeiro Present não há teto (boot/load).
        m.instructions = 30_000_000; // 10 s a /3
        assert_eq!(m.now_micros(), 10_000_000);
        m.note_present(); // arma a âncora em 10 s
        assert_eq!(m.antispiral_clamps, 0);
        // Frame caríssimo: +30 s brutos; guest avança o teto (100 ms)
        // mais o vazamento de 1/8 sobre o excesso de 29,9 s.
        m.instructions = 120_000_000;
        assert_eq!(m.now_micros(), 13_837_500);
        m.note_present(); // perdoa o excesso
        assert_eq!(m.antispiral_clamps, 1);
        assert_eq!(m.now_micros(), 13_837_500);
        // Próximo frame barato (30 ms brutos): avança normal, sem
        // salto para recuperar o tempo perdoado.
        m.instructions = 120_090_000;
        assert_eq!(m.now_micros(), 13_867_500);
        m.note_present();
        assert_eq!(m.antispiral_clamps, 1);
    }

    /// Teto de parede da fatia: um guest que nunca cede (loop
    /// fechado) não segura `run()` além do teto — é o que mantém
    /// pause/stop vivos no Android quando o guest dorme em loop
    /// Sleep(100) (logos do Antz). Sem teto, o orçamento manda.
    #[test]
    fn run_respeita_teto_de_parede_da_fatia() {
        let mut m = Machine::new().unwrap();
        m.mem
            .map_region(
                0x0040_0000,
                0x1000,
                emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
            )
            .unwrap();
        m.mem.write(0x0040_0000, &[0xEB, 0xFE]).unwrap(); // jmp $
        m.start(0x0040_0000, 0x0020_0000);
        m.set_run_wall_budget_ms(50);
        let t0 = std::time::Instant::now();
        let r = m.run(100_000_000).unwrap();
        assert!(matches!(r, StepResult::Continue), "{r:?}");
        assert!(
            t0.elapsed().as_millis() < 1000,
            "fatia levou {} ms",
            t0.elapsed().as_millis()
        );
        assert!(m.instructions < 100_000_000);
    }

    /// Pior caso do teto de fatia (crítico rodada 1): loop guest
    /// Sleep(100)+poll no relógio de parede. Sob JIT uma iteração de
    /// despacho é uma cadeia inteira e pode conter o Sleep inteiro;
    /// com checagem a cada 64 iterações passavam ~20 sleeps (≈2 s)
    /// entre checagens. Com checagem por iteração o excesso é um
    /// único Sleep: teto 250 ms + 100 ms ≈ 350 ms, sempre <1 s.
    #[test]
    fn run_teto_de_parede_loop_sleep100_menos_de_1s() {
        let mut m = Machine::new().unwrap();
        m.mem
            .map_region(
                0x0040_0000,
                0x1000,
                emu_api::memory::perms::READ
                    | emu_api::memory::perms::WRITE
                    | emu_api::memory::perms::EXEC,
            )
            .unwrap();
        let sleep = m.thunks.register("kernel32.dll", "Sleep");
        // loop: push 100; call Sleep; jmp loop
        let mut code = vec![0x68, 100, 0, 0, 0, 0xE8];
        let rel = sleep.wrapping_sub(0x0040_0000 + 10) as i32;
        code.extend_from_slice(&rel.to_le_bytes());
        code.extend_from_slice(&[0xEB, 0xF4]); // jmp -12 -> início
        m.mem.write(0x0040_0000, &code).unwrap();
        m.set_wallclock(true);
        m.start(0x0040_0000, 0x0020_0000);
        m.set_run_wall_budget_ms(250);
        let t0 = std::time::Instant::now();
        let r = m.run(100_000_000).unwrap();
        let elapsed = t0.elapsed().as_millis();
        assert!(matches!(r, StepResult::Continue), "{r:?}");
        assert!(
            elapsed < 1000,
            "fatia Sleep(100) levou {elapsed} ms (teto 250 + 1 sleep = ~350)"
        );
        // E o teto foi de fato respeitado por baixo: não voltou antes
        // de dormir (senão o teste passaria sem exercitar o loop).
        assert!(elapsed >= 200, "voltou cedo demais: {elapsed} ms");
    }

    /// Padrões da política: determinístico desligado (controles
    /// exatos), parede ligado a 100 ms, env 0 desliga até na parede.
    #[test]
    fn antispiral_padroes_por_modo() {
        let mut m = Machine::new().unwrap();
        m.antispiral_cap_env = None;
        assert_eq!(m.antispiral_cap_micros(), 0);
        m.set_wallclock(true);
        assert_eq!(m.antispiral_cap_micros(), 100_000);
        m.antispiral_cap_env = Some(0);
        assert_eq!(m.antispiral_cap_micros(), 0);
    }
}
