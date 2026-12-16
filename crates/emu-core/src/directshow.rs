//! DirectShow mínimo (cutscene do Antz).
//!
//! O Antz (Video=6) tenta a cutscene de intro via DirectShow:
//! `CoCreateInstance(CLSID_FilterGraph, NULL, CLSCTX_INPROC,
//! IID_IGraphBuilder, &pGB)`, depois `RenderFile`, `QueryInterface` para
//! `IMediaControl` / `IMediaEvent` / `IVideoWindow`, `Run` e
//! `WaitForCompletion`.
//!
//! Sem DirectShow o `CoCreateInstance` falha (`E_NOINTERFACE`), o jogo
//! mostra o MessageBox "PlayCutscene Error" e a limpeza (`0x4acacc`)
//! dereferencia o `IMediaControl` nulo (`[0xaba130]`, `StopWhenReady` slot
//! 15 sem checagem de nulo) — falha de memória em `0x00000000` (Read) aos
//! 10M. Ver `out/validate-render/antz-video6-findings.md` §2 (cenário A).
//!
//! Estratégia (o "vídeo que termina instantaneamente"): um grafo stub que
//! finge que o vídeo carregou e terminou. `RenderFile` devolve `S_OK`,
//! `Run` devolve `S_OK` e `WaitForCompletion` devolve `S_OK` com
//! `EC_COMPLETE` imediatamente — o jogo acha que a cutscene tocou e
//! terminou, e segue para o título. Nenhum vídeo é decodificado (não há
//! decoder); o stub só satisfaz o protocolo COM que o `PlayCutscene`
//! espera. Se o jogo pedir uma interface que não implementamos, o
//! `QueryInterface` devolve `E_NOINTERFACE` (o comportamento correto do
//! COM) em vez de um objeto errado.
//!
//! INTEGRAÇÃO (NÃO aplicada aqui — `lib.rs`/`d3d8.rs` são de outros
//! agentes; o diff exato está em
//! `out/validate-render/directshow-findings.md` §6):
//! 1. `crates/emu-core/src/lib.rs`: declarar `pub mod directshow;` e, no
//!    `co_create_instance` (ole32), antes do `E_NOINTERFACE` final:
//!    `if rclsid == crate::directshow::CLSID_FILTER_GRAPH { let (obj, hr)
//!    = crate::directshow::create_filter_graph(ctx); ... return Ok(hr); }`
//! 2. `crates/emu-core/src/d3d8.rs`, no `dispatch`: rotear as kinds
//!    `"IGraphBuilder" | "IFilterGraph2" | "IMediaControl" | "IMediaEvent"
//!    | "IMediaEventEx" | "IVideoWindow" | "IBasicVideo" | "IBasicAudio"
//!    | "IMediaSeeking"` para
//!    `crate::directshow::dispatch(m, kind, index, this, args)`.
//!
//! Log: `EMU_DSHOW_TRACE=1` mostra cada chamada DirectShow no stderr.

use emu_api::memory::GuestMemory;
use emu_api::{Address, EmuResult};

use crate::{HleContext, Machine};

// ---- GUIDs (bytes little-endian, como ficam na memória do guest) ----

/// CLSID_FilterGraph = {E436EBB3-524F-11CE-9F53-0020AF0BA770}.
pub const CLSID_FILTER_GRAPH: [u8; 16] = [
    0xB3, 0xEB, 0x36, 0xE4, 0x4F, 0x52, 0xCE, 0x11, 0x9F, 0x53, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70,
];

/// IID_IUnknown = {00000000-0000-0000-C000-000000000046}.
pub const IID_IUNKNOWN: [u8; 16] = [
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

/// IID_IFilterGraph = {56A8689F-0AD4-11CE-B03A-0020AF0BA770}.
pub const IID_IFILTERGRAPH: [u8; 16] = [
    0x9F, 0x68, 0xA8, 0x56, 0xD4, 0x0A, 0xCE, 0x11, 0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70,
];

/// IID_IFilterGraph2 = {36B73882-C2C8-11CF-8B46-00805F6CEF60}.
pub const IID_IFILTERGRAPH2: [u8; 16] = [
    0x82, 0x38, 0xB7, 0x36, 0xC8, 0xC2, 0xCF, 0x11, 0x8B, 0x46, 0x00, 0x80, 0x5F, 0x6C, 0xEF, 0x60,
];

/// IID_IGraphBuilder = {56A868A9-0AD4-11CE-B03A-0020AF0BA770}.
pub const IID_IGRAPHBUILDER: [u8; 16] = [
    0xA9, 0x68, 0xA8, 0x56, 0xD4, 0x0A, 0xCE, 0x11, 0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70,
];

/// IID_IMediaControl = {56A868B1-0AD4-11CE-B03A-0020AF0BA770}.
pub const IID_IMEDIACONTROL: [u8; 16] = [
    0xB1, 0x68, 0xA8, 0x56, 0xD4, 0x0A, 0xCE, 0x11, 0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70,
];

/// IID_IMediaEvent = {56A868B6-0AD4-11CE-B03A-0020AF0BA770}.
pub const IID_IMEDIAEVENT: [u8; 16] = [
    0xB6, 0x68, 0xA8, 0x56, 0xD4, 0x0A, 0xCE, 0x11, 0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70,
];

/// IID_IMediaEventEx = {56A868C0-0AD4-11CE-B03A-0020AF0BA770}.
pub const IID_IMEDIAEVENTEX: [u8; 16] = [
    0xC0, 0x68, 0xA8, 0x56, 0xD4, 0x0A, 0xCE, 0x11, 0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70,
];

/// IID_IVideoWindow = {56A868B4-0AD4-11CE-B03A-0020AF0BA770}.
pub const IID_IVIDEOWINDOW: [u8; 16] = [
    0xB4, 0x68, 0xA8, 0x56, 0xD4, 0x0A, 0xCE, 0x11, 0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70,
];

/// IID_IBasicAudio = {56A868B3-0AD4-11CE-B03A-0020AF0BA770}.
pub const IID_IBASICAUDIO: [u8; 16] = [
    0xB3, 0x68, 0xA8, 0x56, 0xD4, 0x0A, 0xCE, 0x11, 0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70,
];

/// IID_IBasicVideo = {56A868B5-0AD4-11CE-B03A-0020AF0BA770}.
pub const IID_IBASICVIDEO: [u8; 16] = [
    0xB5, 0x68, 0xA8, 0x56, 0xD4, 0x0A, 0xCE, 0x11, 0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70,
];

/// IID_IMediaSeeking = {36B73880-C2C8-11CF-8B46-00805F6CEF60}.
pub const IID_IMEDIASEEKING: [u8; 16] = [
    0x80, 0x38, 0xB7, 0x36, 0xC8, 0xC2, 0xCF, 0x11, 0x8B, 0x46, 0x00, 0x80, 0x5F, 0x6C, 0xEF, 0x60,
];

/// IID_IMediaPosition = {56A868B2-0AD4-11CE-B03A-0020AF0BA770}.
pub const IID_IMEDIAPOSITION: [u8; 16] = [
    0xB2, 0x68, 0xA8, 0x56, 0xD4, 0x0A, 0xCE, 0x11, 0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70,
];

// ---- HRESULTs / eventos ----

/// S_OK.
pub const S_OK: u32 = 0;
/// E_NOINTERFACE (0x80000402) — a interface pedida não existe.
pub const E_NOINTERFACE: u32 = 0x8000_0402;
/// E_FAIL (0x80004005).
pub const E_FAIL: u32 = 0x8000_4005;
/// E_ABORT (0x80004004) — operação abortada / sem evento na fila.
pub const E_ABORT: u32 = 0x8000_4004;
/// E_INVALIDARG (0x80070057) — argumento inválido.
pub const E_INVALIDARG: u32 = 0x8007_0057;

/// EC_COMPLETE (0x01) — a reprodução terminou.
pub const EC_COMPLETE: u32 = 0x01;

/// FILTER_STATE: State_Stopped = 0, State_Paused = 1, State_Running = 2.
pub const STATE_STOPPED: u32 = 0;
pub const STATE_RUNNING: u32 = 2;

// ---- Tabelas de vtable (nomes, na ordem dos slots) ----

/// `IGraphBuilder` (18 slots): IUnknown + IFilterGraph (3–10) + IGraphBuilder (11–17).
pub const IGRAPHBUILDER: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "AddFilter",
    "RemoveFilter",
    "EnumFilters",
    "FindFilterByName",
    "ConnectDirect",
    "Reconnect",
    "Disconnect",
    "SetDefaultSyncSource",
    "Connect",
    "Render",
    "RenderFile",
    "AddSourceFilter",
    "SetLogFile",
    "Abort",
    "ShouldOperationContinue",
];

/// `IFilterGraph2` (21 slots): IGraphBuilder (0–17) + AddSourceFilterForMoniker
/// (18), ReconnectEx (19), RenderEx (20). O grafo do Wine expõe esta
/// interface (o `IFilterGraph2_iface`); o jogo pode pedir o `riid` dela no
/// `CoCreateInstance` ou no `QueryInterface`.
pub const IFILTERGRAPH2: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "AddFilter",
    "RemoveFilter",
    "EnumFilters",
    "FindFilterByName",
    "ConnectDirect",
    "Reconnect",
    "Disconnect",
    "SetDefaultSyncSource",
    "Connect",
    "Render",
    "RenderFile",
    "AddSourceFilter",
    "SetLogFile",
    "Abort",
    "ShouldOperationContinue",
    "AddSourceFilterForMoniker",
    "ReconnectEx",
    "RenderEx",
];

/// `IMediaControl` (16 slots): IUnknown + IDispatch (3–6) + IMediaControl (7–15).
pub const IMEDIACONTROL: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetTypeInfoCount",
    "GetTypeInfo",
    "GetIDsOfNames",
    "Invoke",
    "Run",
    "Pause",
    "Stop",
    "GetState",
    "RenderFile",
    "AddSourceFilter",
    "get_FilterCollection",
    "get_RegFilterCollection",
    "StopWhenReady",
];

/// `IMediaEvent` (13 slots): IUnknown + IDispatch (3–6) + IMediaEvent (7–12).
pub const IMEDIAEVENT: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetTypeInfoCount",
    "GetTypeInfo",
    "GetIDsOfNames",
    "Invoke",
    "GetEventHandle",
    "GetEvent",
    "WaitForCompletion",
    "CancelDefaultHandling",
    "RestoreDefaultHandling",
    "FreeEventParams",
];

/// `IMediaEventEx` (16 slots): IMediaEvent (0–12) + SetNotifyWindow (13),
/// SetNotifyFlags (14), GetNotifyFlags (15).
pub const IMEDIAEVENTEX: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetTypeInfoCount",
    "GetTypeInfo",
    "GetIDsOfNames",
    "Invoke",
    "GetEventHandle",
    "GetEvent",
    "WaitForCompletion",
    "CancelDefaultHandling",
    "RestoreDefaultHandling",
    "FreeEventParams",
    "SetNotifyWindow",
    "SetNotifyFlags",
    "GetNotifyFlags",
];

/// `IVideoWindow` (46 slots): IUnknown + IDispatch (3–6) + IVideoWindow (7–45).
pub const IVIDEOWINDOW: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetTypeInfoCount",
    "GetTypeInfo",
    "GetIDsOfNames",
    "Invoke",
    "put_Caption",
    "get_Caption",
    "put_WindowStyle",
    "get_WindowStyle",
    "put_WindowStyleEx",
    "get_WindowStyleEx",
    "put_AutoShow",
    "get_AutoShow",
    "put_WindowState",
    "get_WindowState",
    "put_BackgroundPalette",
    "get_BackgroundPalette",
    "put_Visible",
    "get_Visible",
    "put_Left",
    "get_Left",
    "put_Width",
    "get_Width",
    "put_Top",
    "get_Top",
    "put_Height",
    "get_Height",
    "put_Owner",
    "get_Owner",
    "put_MessageDrain",
    "get_MessageDrain",
    "get_BorderColor",
    "put_BorderColor",
    "get_FullScreenMode",
    "put_FullScreenMode",
    "SetWindowForeground",
    "NotifyOwnerMessage",
    "SetWindowPosition",
    "GetWindowPosition",
    "GetMinIdealImageSize",
    "GetMaxIdealImageSize",
    "GetRestorePosition",
    "HideCursor",
    "IsCursorHidden",
];

/// `IBasicAudio` (11 slots): IUnknown + IDispatch (3–6) + IBasicAudio (7–10).
pub const IBASICAUDIO: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetTypeInfoCount",
    "GetTypeInfo",
    "GetIDsOfNames",
    "Invoke",
    "put_Volume",
    "get_Volume",
    "put_Balance",
    "get_Balance",
];

/// `IBasicVideo` (39 slots): IUnknown + IDispatch (3–6) + IBasicVideo (7–38).
pub const IBASICVIDEO: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetTypeInfoCount",
    "GetTypeInfo",
    "GetIDsOfNames",
    "Invoke",
    "get_AvgTimePerFrame",
    "get_BitRate",
    "get_BitErrorRate",
    "get_VideoWidth",
    "get_VideoHeight",
    "put_SourceLeft",
    "get_SourceLeft",
    "put_SourceWidth",
    "get_SourceWidth",
    "put_SourceTop",
    "get_SourceTop",
    "put_SourceHeight",
    "get_SourceHeight",
    "put_DestinationLeft",
    "get_DestinationLeft",
    "put_DestinationWidth",
    "get_DestinationWidth",
    "put_DestinationTop",
    "get_DestinationTop",
    "put_DestinationHeight",
    "get_DestinationHeight",
    "SetSourcePosition",
    "GetSourcePosition",
    "SetDefaultSourcePosition",
    "SetDestinationPosition",
    "GetDestinationPosition",
    "SetDefaultDestinationPosition",
    "GetVideoSize",
    "GetVideoPaletteEntries",
    "GetCurrentImage",
    "IsUsingDefaultSource",
    "IsUsingDefaultDestination",
];

/// `IMediaSeeking` (20 slots): IUnknown + IMediaSeeking (3–19).
pub const IMEDIASEEKING: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetCapabilities",
    "CheckCapabilities",
    "IsFormatSupported",
    "QueryPreferredFormat",
    "GetTimeFormat",
    "IsUsingTimeFormat",
    "SetTimeFormat",
    "GetDuration",
    "GetStopPosition",
    "GetCurrentPosition",
    "ConvertTimeFormat",
    "SetPositions",
    "GetPositions",
    "GetRate",
    "SetRate",
    "GetPreroll",
    "GetAvailable",
];

/// `IMediaPosition` (18 slots): IUnknown + IDispatch (3–6) + IMediaPosition
/// (7–17). REFTIME é double (8 bytes).
pub const IMEDIAPOSITION: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetTypeInfoCount",
    "GetTypeInfo",
    "GetIDsOfNames",
    "Invoke",
    "get_Duration",
    "put_CurrentPosition",
    "get_CurrentPosition",
    "put_StopTime",
    "get_StopTime",
    "put_PrerollTime",
    "get_PrerollTime",
    "put_Rate",
    "get_Rate",
    "CanSeekForward",
    "CanSeekBackward",
];

// ---- Log ----

/// `EMU_DSHOW_TRACE=1` liga o log de cada chamada DirectShow.
fn trace_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("EMU_DSHOW_TRACE").is_ok())
}

fn log(msg: &str) {
    if trace_enabled() {
        eprintln!("[dshow] {msg}");
    }
}

// ---- Criação (integração com o `CoCreateInstance` do ole32) ----

/// Cria o FilterGraph para o `CoCreateInstance(CLSID_FilterGraph, ...)`.
///
/// Lê o `riid` pedido (arg 3 do `CoCreateInstance`) e só aceita
/// `IID_IGraphBuilder` / `IID_IFilterGraph2` / `IID_IFilterGraph` /
/// `IID_IUnknown` — qualquer outro `riid` devolve `(0, E_NOINTERFACE)`, o
/// comportamento correto do COM. Devolve `(this, hr)`; quem chama escreve o
/// `this` no `ppv` e devolve o `hr`. O `IFilterGraph2` tem vtable própria
/// (21 slots — 3 a mais que o `IGraphBuilder`).
pub fn create_filter_graph(ctx: &mut dyn HleContext) -> (Address, u32) {
    let mut riid = [0u8; 16];
    if let Ok(riid_ptr) = ctx.arg32(3) {
        if riid_ptr != 0 {
            let _ = ctx.memory_read_buf(riid_ptr, &mut riid);
        }
    }
    if riid == IID_IGRAPHBUILDER || riid == IID_IUNKNOWN || riid == IID_IFILTERGRAPH {
        log("CoCreateInstance(CLSID_FilterGraph) -> IGraphBuilder (S_OK)");
        (
            ctx.create_com("IGraphBuilder", IGRAPHBUILDER, &[0; 4]),
            S_OK,
        )
    } else if riid == IID_IFILTERGRAPH2 {
        log("CoCreateInstance(CLSID_FilterGraph) -> IFilterGraph2 (S_OK)");
        (
            ctx.create_com("IFilterGraph2", IFILTERGRAPH2, &[0; 4]),
            S_OK,
        )
    } else {
        log(&format!(
            "CoCreateInstance(CLSID_FilterGraph) riid={riid:02x?} -> E_NOINTERFACE"
        ));
        (0, E_NOINTERFACE)
    }
}

// ---- Despacho COM ----

/// Despacha um método COM DirectShow.
///
/// Devolve `(valor_em_eax, número_de_argumentos_explícitos)`, sem contar o
/// `this` — a mesma convenção do `crate::d3d8::dispatch`. Os slots 0–2
/// (`QueryInterface`/`AddRef`/`Release`) são comuns a todas as interfaces;
/// o resto vai para o handler da interface.
pub fn dispatch(
    m: &mut Machine,
    kind: &str,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => return Ok((query_interface(m, kind, this, args)?, 2)),
        1 => return Ok((this, 0)), // AddRef (sem refcount, como no D3D8)
        2 => return Ok((0, 0)),    // Release (no-op)
        _ => {}
    }
    let result = match kind {
        "IGraphBuilder" | "IFilterGraph2" => graph_builder(m, index, this, args)?,
        "IMediaControl" => media_control(m, index, this, args)?,
        "IMediaEvent" => media_event(m, index, this, args)?,
        "IMediaEventEx" => media_event_ex(m, index, this, args)?,
        "IVideoWindow" => video_window(m, index, this, args)?,
        "IBasicVideo" => basic_video(m, index, this, args)?,
        "IBasicAudio" => basic_audio(m, index, this, args)?,
        "IMediaSeeking" => media_seeking(m, index, this, args)?,
        "IMediaPosition" => media_position(m, index, this, args)?,
        _ => {
            log(&format!("kind desconhecido {kind} slot {index}"));
            S_OK
        }
    };
    Ok((result, method_nargs(kind, index)))
}

/// `IUnknown::QueryInterface(riid, ppvObject)` para objetos DirectShow.
///
/// Aceita `IID_IUnknown` e a interface primária do objeto (devolve o
/// próprio `this`), e cria um objeto novo com a vtable certa para as
/// interfaces que o grafo expõe (`IMediaControl`, `IMediaEvent`,
/// `IMediaEventEx`, `IVideoWindow`, `IBasicVideo`, `IMediaSeeking`).
/// Qualquer outro `riid` devolve `E_NOINTERFACE` (e escreve 0 no `ppv`).
fn query_interface(m: &mut Machine, kind: &str, this: Address, args: &[u32; 8]) -> EmuResult<u32> {
    let riid_ptr = args[0];
    let out = args[1];
    let mut guid = [0u8; 16];
    if riid_ptr != 0 {
        let _ = m.mem.read(riid_ptr, &mut guid);
    }
    // IID primária do próprio objeto (o grafo também é IFilterGraph; o
    // IMediaEventEx também é IMediaEvent).
    let primary: Option<[u8; 16]> = match kind {
        "IGraphBuilder" => Some(IID_IGRAPHBUILDER),
        "IFilterGraph2" => Some(IID_IFILTERGRAPH2),
        "IMediaControl" => Some(IID_IMEDIACONTROL),
        "IMediaEvent" => Some(IID_IMEDIAEVENT),
        "IMediaEventEx" => Some(IID_IMEDIAEVENTEX),
        "IVideoWindow" => Some(IID_IVIDEOWINDOW),
        "IBasicVideo" => Some(IID_IBASICVIDEO),
        "IBasicAudio" => Some(IID_IBASICAUDIO),
        "IMediaSeeking" => Some(IID_IMEDIASEEKING),
        _ => None,
    };
    let is_self = guid == IID_IUNKNOWN
        || primary.map(|p| guid == p).unwrap_or(false)
        || (kind == "IGraphBuilder" && guid == IID_IFILTERGRAPH)
        // O IFilterGraph2 é um superconjunto do IGraphBuilder/IFilterGraph
        // (os 18 primeiros slots são idênticos), então devolver o próprio
        // objeto é correto. O inverso não vale: o IGraphBuilder só tem 18
        // slots, e o IFilterGraph2 precisa de 21 — esse caso cai no `extra`
        // abaixo e cria um objeto próprio.
        || (kind == "IFilterGraph2"
            && (guid == IID_IGRAPHBUILDER || guid == IID_IFILTERGRAPH))
        || (kind == "IMediaEventEx" && guid == IID_IMEDIAEVENT);
    if is_self {
        if out != 0 {
            m.memory_write_u32(out, this)?;
        }
        log(&format!("{kind}::QueryInterface -> self (S_OK)"));
        return Ok(S_OK);
    }
    // Interfaces que o grafo expõe: cria um objeto próprio com a vtable
    // certa (a contagem de métodos importa: o jogo chama índices
    // específicos de cada interface).
    let extra: Option<(&'static str, &'static [&'static str])> = match guid {
        g if g == IID_IFILTERGRAPH2 => Some(("IFilterGraph2", IFILTERGRAPH2)),
        g if g == IID_IMEDIACONTROL => Some(("IMediaControl", IMEDIACONTROL)),
        g if g == IID_IMEDIAEVENT => Some(("IMediaEvent", IMEDIAEVENT)),
        g if g == IID_IMEDIAEVENTEX => Some(("IMediaEventEx", IMEDIAEVENTEX)),
        g if g == IID_IVIDEOWINDOW => Some(("IVideoWindow", IVIDEOWINDOW)),
        g if g == IID_IBASICVIDEO => Some(("IBasicVideo", IBASICVIDEO)),
        g if g == IID_IBASICAUDIO => Some(("IBasicAudio", IBASICAUDIO)),
        g if g == IID_IMEDIASEEKING => Some(("IMediaSeeking", IMEDIASEEKING)),
        g if g == IID_IMEDIAPOSITION => Some(("IMediaPosition", IMEDIAPOSITION)),
        _ => None,
    };
    if let Some((k, methods)) = extra {
        // O IMediaPosition guarda 12 slots (5 doubles + 2 LONGs) e nasce
        // com rate 1.0 e CanSeek OATRUE; os outros objetos usam 4 slots.
        let obj = if k == "IMediaPosition" {
            let obj = m.create_com_object(k, methods, vec![0; 12])?;
            dshow_f64_set(m, obj, 8, 1.0); // rate = 1.0
            m.com_set_data(obj, 10, 0xFFFF_FFFF); // canSeekForward = OATRUE
            m.com_set_data(obj, 11, 0xFFFF_FFFF); // canSeekBackward = OATRUE
            obj
        } else {
            m.create_com_object(k, methods, vec![0; 4])?
        };
        if out != 0 {
            m.memory_write_u32(out, obj)?;
        }
        log(&format!("{kind}::QueryInterface -> {k} (S_OK)"));
        return Ok(S_OK);
    }
    if out != 0 {
        m.memory_write_u32(out, 0)?;
    }
    log(&format!(
        "{kind}::QueryInterface riid={guid:02x?} -> E_NOINTERFACE"
    ));
    Ok(E_NOINTERFACE)
}

// ---- Contagem de argumentos (fonte única da verdade) ----

/// Número de argumentos explícitos (sem contar o `this`) de cada método.
///
/// **A contagem tem que estar exata**: é ela que o `call_com` usa para
/// limpar a pilha (`stdcall`) — um número errado desloca a pilha e o `ret`
/// do chamador pula para lixo. Definida uma só vez aqui (a partir dos
/// cabeçalhos DirectShow) e coberta por teste unitário.
pub fn method_nargs(kind: &str, index: usize) -> u32 {
    // IUnknown: QueryInterface=2, AddRef=0, Release=0 (todas as interfaces).
    if index == 0 {
        return 2;
    }
    if index == 1 || index == 2 {
        return 0;
    }
    match kind {
        "IGraphBuilder" => match index {
            3 => 2,  // AddFilter
            4 => 1,  // RemoveFilter
            5 => 1,  // EnumFilters
            6 => 2,  // FindFilterByName
            7 => 3,  // ConnectDirect
            8 => 1,  // Reconnect
            9 => 1,  // Disconnect
            10 => 0, // SetDefaultSyncSource
            11 => 2, // Connect
            12 => 1, // Render
            13 => 2, // RenderFile
            14 => 3, // AddSourceFilter
            15 => 1, // SetLogFile
            16 => 0, // Abort
            17 => 0, // ShouldOperationContinue
            _ => 0,
        },
        "IFilterGraph2" => match index {
            18 => 4, // AddSourceFilterForMoniker
            19 => 2, // ReconnectEx
            20 => 3, // RenderEx
            _ => method_nargs("IGraphBuilder", index),
        },
        "IMediaControl" => match index {
            3 => 1,  // GetTypeInfoCount
            4 => 3,  // GetTypeInfo
            5 => 5,  // GetIDsOfNames
            6 => 8,  // Invoke
            7 => 0,  // Run
            8 => 0,  // Pause
            9 => 0,  // Stop
            10 => 2, // GetState
            11 => 1, // RenderFile
            12 => 2, // AddSourceFilter
            13 => 1, // get_FilterCollection
            14 => 1, // get_RegFilterCollection
            15 => 0, // StopWhenReady
            _ => 0,
        },
        "IMediaEvent" | "IMediaEventEx" => match index {
            3 => 1,  // GetTypeInfoCount
            4 => 3,  // GetTypeInfo
            5 => 5,  // GetIDsOfNames
            6 => 8,  // Invoke
            7 => 1,  // GetEventHandle
            8 => 4,  // GetEvent
            9 => 2,  // WaitForCompletion
            10 => 1, // CancelDefaultHandling
            11 => 1, // RestoreDefaultHandling
            12 => 3, // FreeEventParams
            13 => 3, // SetNotifyWindow (Ex)
            14 => 1, // SetNotifyFlags (Ex)
            15 => 1, // GetNotifyFlags (Ex)
            _ => 0,
        },
        "IVideoWindow" => match index {
            3 => 1,  // GetTypeInfoCount
            4 => 3,  // GetTypeInfo
            5 => 5,  // GetIDsOfNames
            6 => 8,  // Invoke
            37 => 0, // SetWindowForeground
            38 => 5, // NotifyOwnerMessage
            39 => 4, // SetWindowPosition
            40 => 4, // GetWindowPosition
            41 => 2, // GetMinIdealImageSize
            42 => 2, // GetMaxIdealImageSize
            43 => 4, // GetRestorePosition
            _ => 1,  // todo put_/get_ tem 1 arg; HideCursor/IsCursorHidden também
        },
        "IBasicVideo" => match index {
            3 => 1,  // GetTypeInfoCount
            4 => 3,  // GetTypeInfo
            5 => 5,  // GetIDsOfNames
            6 => 8,  // Invoke
            28 => 4, // SetSourcePosition
            29 => 4, // GetSourcePosition
            30 => 0, // SetDefaultSourcePosition
            31 => 4, // SetDestinationPosition
            32 => 4, // GetDestinationPosition
            33 => 0, // SetDefaultDestinationPosition
            34 => 2, // GetVideoSize
            35 => 4, // GetVideoPaletteEntries
            36 => 2, // GetCurrentImage
            _ => 1,  // get_/put_ de 1 arg
        },
        "IBasicAudio" => match index {
            3 => 1, // GetTypeInfoCount
            4 => 3, // GetTypeInfo
            5 => 5, // GetIDsOfNames
            6 => 8, // Invoke
            _ => 1, // put_/get_Volume/Balance
        },
        "IMediaSeeking" => match index {
            13 => 4, // ConvertTimeFormat
            14 => 4, // SetPositions
            15 => 2, // GetPositions
            19 => 2, // GetAvailable
            _ => 1,  // o resto tem 1 arg
        },
        "IMediaPosition" => match index {
            3 => 1,  // GetTypeInfoCount
            4 => 3,  // GetTypeInfo
            5 => 5,  // GetIDsOfNames
            6 => 8,  // Invoke
            7 => 1,  // get_Duration
            8 => 2,  // put_CurrentPosition (REFTIME = double = 2 dwords)
            9 => 1,  // get_CurrentPosition
            10 => 2, // put_StopTime (double)
            11 => 1, // get_StopTime
            12 => 2, // put_PrerollTime (double)
            13 => 1, // get_PrerollTime
            14 => 2, // put_Rate (double)
            15 => 1, // get_Rate
            16 => 1, // CanSeekForward
            17 => 1, // CanSeekBackward
            _ => 0,
        },
        _ => 0,
    }
}

// ---- Utilitários ----

/// Lê uma string UTF-16 terminada em NUL do guest (para o nome do arquivo
/// do `RenderFile`). Devolve `String` lossy, no máximo 260 unidades.
fn read_utf16(m: &mut Machine, mut addr: Address) -> String {
    let mut units = Vec::new();
    for _ in 0..260 {
        let mut b = [0u8; 2];
        if m.mem.read(addr, &mut b).is_err() {
            break;
        }
        let u = u16::from_le_bytes(b);
        if u == 0 {
            break;
        }
        units.push(u);
        addr = addr.wrapping_add(2);
    }
    String::from_utf16_lossy(&units)
}

/// Escreve 0 no `*out` se o ponteiro for válido (getters que devolvem
/// "nada" — ex.: `get_FilterCollection`).
fn write_zero_out(m: &mut Machine, out: u32) {
    if out != 0 {
        let _ = m.memory_write_u32(out, 0);
    }
}

// ---- Handlers por interface (devolvem só o HRESULT; a contagem de args
// ---- vem de `method_nargs`, fonte única da verdade) ----

/// Métodos `IDispatch` (slots 3–6) comuns a `IMediaControl` /
/// `IMediaEvent` / `IVideoWindow` / `IBasicVideo`. O jogo não usa
/// `IDispatch` (chama os métodos direto na vtable), então é só no-op.
fn idispatch(m: &mut Machine, index: usize, args: &[u32; 8]) -> EmuResult<u32> {
    if index == 3 {
        // GetTypeInfoCount: *pctinfo = 0 (nenhuma informação de tipo).
        write_zero_out(m, args[0]);
    }
    Ok(S_OK)
}

/// `IGraphBuilder` (slots 3–17).
fn graph_builder(m: &mut Machine, index: usize, _this: Address, args: &[u32; 8]) -> EmuResult<u32> {
    match index {
        13 => {
            // RenderFile(lpcwstrFile, lpcwstrPlayList): finge que o vídeo
            // carregou. O nome do arquivo é logado para diagnóstico (qual
            // vídeo o jogo tentou tocar). A playlist tem que ser NULL (doc
            // MS: "Reserved. Must be NULL") — senão E_INVALIDARG.
            if args[1] != 0 {
                log("IGraphBuilder::RenderFile(playlist != NULL) -> E_INVALIDARG");
                return Ok(E_INVALIDARG);
            }
            let file = if args[0] != 0 {
                read_utf16(m, args[0])
            } else {
                String::new()
            };
            log(&format!("IGraphBuilder::RenderFile(\"{file}\") -> S_OK"));
            m.com_set_data(_this, 0, 1); // "arquivo carregado"
            Ok(S_OK)
        }
        5 => {
            // EnumFilters: sem filtros — devolve o enumerador nulo.
            write_zero_out(m, args[0]);
            Ok(S_OK)
        }
        6 => {
            // FindFilterByName: não achou (o grafo stub não tem filtros).
            write_zero_out(m, args[1]);
            Ok(E_FAIL)
        }
        _ => Ok(S_OK),
    }
}

/// `IMediaControl` (slots 3–15).
fn media_control(m: &mut Machine, index: usize, this: Address, args: &[u32; 8]) -> EmuResult<u32> {
    match index {
        3..=6 => idispatch(m, index, args),
        7 => {
            // Run: finge que a reprodução começou.
            log("IMediaControl::Run() -> S_OK");
            m.com_set_data(this, 0, STATE_RUNNING);
            Ok(S_OK)
        }
        8 => {
            // Pause.
            m.com_set_data(this, 0, 1); // State_Paused
            Ok(S_OK)
        }
        9 => {
            // Stop.
            m.com_set_data(this, 0, STATE_STOPPED);
            Ok(S_OK)
        }
        10 => {
            // GetState(msTimeout, *pfs): devolve o estado atual.
            let state = m.com_data(this, 0);
            if args[1] != 0 {
                m.memory_write_u32(args[1], state)?;
            }
            log(&format!("IMediaControl::GetState() -> {state} (S_OK)"));
            Ok(S_OK)
        }
        11 => {
            // RenderFile(BSTR strFilename) — versão IMediaControl.
            let file = if args[0] != 0 {
                read_utf16(m, args[0])
            } else {
                String::new()
            };
            log(&format!("IMediaControl::RenderFile(\"{file}\") -> S_OK"));
            Ok(S_OK)
        }
        13 | 14 => {
            // get_FilterCollection / get_RegFilterCollection: sem coleção.
            write_zero_out(m, args[0]);
            Ok(S_OK)
        }
        15 => {
            // StopWhenReady: a chamada da limpeza (0x4acacc) — sem ela o
            // jogo dereferenciava o pMC nulo. Aqui o objeto existe, então
            // só devolve S_OK.
            log("IMediaControl::StopWhenReady() -> S_OK");
            Ok(S_OK)
        }
        _ => Ok(S_OK),
    }
}

/// `IMediaEvent` (slots 3–12).
fn media_event(m: &mut Machine, index: usize, this: Address, args: &[u32; 8]) -> EmuResult<u32> {
    match index {
        3..=6 => idispatch(m, index, args),
        7 => {
            // GetEventHandle: sem handle de evento (o jogo usa
            // WaitForCompletion, não o handle).
            write_zero_out(m, args[0]);
            Ok(S_OK)
        }
        8 => {
            // GetEvent: fila FIFO com um único evento — o EC_COMPLETE do
            // "vídeo que terminou". A primeira chamada devolve EC_COMPLETE;
            // depois a fila está vazia e devolve E_ABORT (o comportamento
            // do Wine, filtergraph.c:9153). Sem o estado, um jogo que
            // drena a fila em loop nunca sairia do loop.
            if m.com_data(this, 0) == 0 {
                if args[0] != 0 {
                    m.memory_write_u32(args[0], EC_COMPLETE)?;
                }
                write_zero_out(m, args[1]);
                write_zero_out(m, args[2]);
                m.com_set_data(this, 0, 1);
                log("IMediaEvent::GetEvent() -> EC_COMPLETE (S_OK)");
                Ok(S_OK)
            } else {
                if args[0] != 0 {
                    m.memory_write_u32(args[0], 0)?;
                }
                Ok(E_ABORT)
            }
        }
        9 => {
            // WaitForCompletion(msTimeout, *pEvCode): o vídeo "terminou"
            // instantaneamente — o jogo sai do PlayCutscene sem hang.
            if args[1] != 0 {
                m.memory_write_u32(args[1], EC_COMPLETE)?;
            }
            log("IMediaEvent::WaitForCompletion() -> EC_COMPLETE (S_OK)");
            Ok(S_OK)
        }
        _ => Ok(S_OK),
    }
}

/// `IMediaEventEx` (slots 3–15): IMediaEvent + SetNotifyWindow/Flags.
fn media_event_ex(m: &mut Machine, index: usize, this: Address, args: &[u32; 8]) -> EmuResult<u32> {
    match index {
        15 => {
            // GetNotifyFlags: sem flags de notificação.
            write_zero_out(m, args[0]);
            Ok(S_OK)
        }
        3..=12 => media_event(m, index, this, args),
        _ => Ok(S_OK),
    }
}

/// `IVideoWindow` (slots 3–45).
fn video_window(m: &mut Machine, index: usize, _this: Address, args: &[u32; 8]) -> EmuResult<u32> {
    match index {
        3..=6 => idispatch(m, index, args),
        29 => {
            // put_Owner(hwnd): o jogo ancora o vídeo na janela dele.
            log(&format!(
                "IVideoWindow::put_Owner(hwnd=0x{:08x}) -> S_OK",
                args[0]
            ));
            Ok(S_OK)
        }
        39 => {
            // SetWindowPosition(Left, Top, Width, Height).
            log(&format!(
                "IVideoWindow::SetWindowPosition({}, {}, {}, {}) -> S_OK",
                args[0] as i32, args[1] as i32, args[2] as i32, args[3] as i32
            ));
            Ok(S_OK)
        }
        8 | 10 | 12 | 14 | 16 | 18 | 20 | 22 | 24 | 26 | 28 | 30 | 32 | 33 | 35 | 45 => {
            // get_* (e get_BorderColor/get_FullScreenMode/IsCursorHidden):
            // devolve 0 (janela sem dono, invisível, sem tamanho).
            write_zero_out(m, args[0]);
            Ok(S_OK)
        }
        40..=43 => {
            // GetWindowPosition / GetMinIdealImageSize /
            // GetMaxIdealImageSize / GetRestorePosition: 4 ou 2 outs, 0.
            for a in args.iter().take(4) {
                write_zero_out(m, *a);
            }
            Ok(S_OK)
        }
        _ => Ok(S_OK),
    }
}

/// `IBasicVideo` (slots 3–38).
fn basic_video(m: &mut Machine, index: usize, _this: Address, args: &[u32; 8]) -> EmuResult<u32> {
    match index {
        3..=6 => idispatch(m, index, args),
        10 => {
            // get_VideoWidth: 320 (o jogo pode usar para posicionar a
            // janela do vídeo; 0 poderia causar divisão por zero).
            if args[0] != 0 {
                m.memory_write_u32(args[0], 320)?;
            }
            Ok(S_OK)
        }
        11 => {
            // get_VideoHeight: 240.
            if args[0] != 0 {
                m.memory_write_u32(args[0], 240)?;
            }
            Ok(S_OK)
        }
        34 => {
            // GetVideoSize(*pWidth, *pHeight).
            if args[0] != 0 {
                m.memory_write_u32(args[0], 320)?;
            }
            if args[1] != 0 {
                m.memory_write_u32(args[1], 240)?;
            }
            Ok(S_OK)
        }
        29 | 32 => {
            // GetSourcePosition / GetDestinationPosition: 4 outs, 0.
            for a in args.iter().take(4) {
                write_zero_out(m, *a);
            }
            Ok(S_OK)
        }
        7 | 8 | 9 | 13 | 15 | 17 | 19 | 21 | 23 | 25 | 27 | 37 | 38 => {
            // demais get_*: 0.
            write_zero_out(m, args[0]);
            Ok(S_OK)
        }
        _ => Ok(S_OK),
    }
}

/// `IBasicAudio` (slots 3–10).
fn basic_audio(m: &mut Machine, index: usize, _this: Address, args: &[u32; 8]) -> EmuResult<u32> {
    match index {
        3..=6 => idispatch(m, index, args),
        8 => {
            // get_Volume: 0 = volume máximo (centésimos de dB; -10000 é
            // silêncio). O áudio está mudo por design, mas o valor
            // devolvido é o de "volume cheio" para não confundir o jogo.
            if args[0] != 0 {
                m.memory_write_u32(args[0], 0)?;
            }
            Ok(S_OK)
        }
        10 => {
            // get_Balance: 0 = centro.
            if args[0] != 0 {
                m.memory_write_u32(args[0], 0)?;
            }
            Ok(S_OK)
        }
        _ => Ok(S_OK),
    }
}

/// `IMediaSeeking` (slots 3–19).
fn media_seeking(m: &mut Machine, index: usize, _this: Address, args: &[u32; 8]) -> EmuResult<u32> {
    // Duração/posição: 0 (o vídeo "não tem" duração — consistente com o
    // WaitForCompletion instantâneo). São REFERENCE_TIME (i64, 8 bytes).
    let write_i64_zero = |m: &mut Machine, addr: u32| {
        if addr != 0 {
            let _ = m.memory_write_buf(addr, &0u64.to_le_bytes());
        }
    };
    match index {
        10 | 11 | 12 | 18 => {
            // GetDuration / GetStopPosition / GetCurrentPosition /
            // GetPreroll: *p = 0.
            write_i64_zero(m, args[0]);
            Ok(S_OK)
        }
        15 => {
            // GetPositions(*pCurrent, *pStop): 0, 0.
            write_i64_zero(m, args[0]);
            write_i64_zero(m, args[1]);
            Ok(S_OK)
        }
        19 => {
            // GetAvailable(*pEarliest, *pLatest): 0, 0.
            write_i64_zero(m, args[0]);
            write_i64_zero(m, args[1]);
            Ok(S_OK)
        }
        16 => {
            // GetRate(*pdRate): 1.0 (double).
            if args[0] != 0 {
                let _ = m.memory_write_buf(args[0], &1.0f64.to_le_bytes());
            }
            Ok(S_OK)
        }
        _ => Ok(S_OK),
    }
}

/// Lê um f64 guardado em 2 slots de dados do objeto COM.
fn dshow_f64_get(m: &Machine, this: Address, slot: usize) -> f64 {
    let lo = m.com_data(this, slot) as u64;
    let hi = m.com_data(this, slot + 1) as u64;
    f64::from_bits(lo | (hi << 32))
}

/// Guarda um f64 em 2 slots de dados do objeto COM.
fn dshow_f64_set(m: &mut Machine, this: Address, slot: usize, v: f64) {
    let bits = v.to_bits();
    m.com_set_data(this, slot, bits as u32);
    m.com_set_data(this, slot + 1, (bits >> 32) as u32);
}

/// `IMediaPosition`: duração/posição/rate guardados por objeto (REFTIME é
/// double). O grafo é um stub que "termina instantaneamente": duração 0,
/// posição 0, rate 1.0 por default; os setters guardam e os getters
/// devolvem (como o `IMediaSeeking`, que devolve 0/1.0).
///
/// Slots de dados (12): 0-1 duration (f64), 2-3 current (f64), 4-5 stop
/// (f64), 6-7 preroll (f64), 8-9 rate (f64, default 1.0), 10 canSeekForward
/// (OATRUE = -1), 11 canSeekBackward (OATRUE = -1).
fn media_position(m: &mut Machine, index: usize, this: Address, args: &[u32; 8]) -> EmuResult<u32> {
    // Um REFTIME passado por valor na pilha ocupa 2 dwords (low, high).
    let arg_f64 =
        |i: usize| -> f64 { f64::from_bits((args[i] as u64) | ((args[i + 1] as u64) << 32)) };
    let write_f64 = |m: &mut Machine, addr: u32, v: f64| {
        if addr != 0 {
            let _ = m.memory_write_buf(addr, &v.to_le_bytes());
        }
    };
    match index {
        3..=6 => idispatch(m, index, args),
        7 => {
            // get_Duration
            write_f64(m, args[0], dshow_f64_get(m, this, 0));
            Ok(S_OK)
        }
        8 => {
            // put_CurrentPosition
            let v = arg_f64(0);
            dshow_f64_set(m, this, 2, v);
            Ok(S_OK)
        }
        9 => {
            // get_CurrentPosition
            write_f64(m, args[0], dshow_f64_get(m, this, 2));
            Ok(S_OK)
        }
        10 => {
            // put_StopTime
            let v = arg_f64(0);
            dshow_f64_set(m, this, 4, v);
            Ok(S_OK)
        }
        11 => {
            // get_StopTime
            write_f64(m, args[0], dshow_f64_get(m, this, 4));
            Ok(S_OK)
        }
        12 => {
            // put_PrerollTime
            let v = arg_f64(0);
            dshow_f64_set(m, this, 6, v);
            Ok(S_OK)
        }
        13 => {
            // get_PrerollTime
            write_f64(m, args[0], dshow_f64_get(m, this, 6));
            Ok(S_OK)
        }
        14 => {
            // put_Rate
            let v = arg_f64(0);
            dshow_f64_set(m, this, 8, v);
            Ok(S_OK)
        }
        15 => {
            // get_Rate
            write_f64(m, args[0], dshow_f64_get(m, this, 8));
            Ok(S_OK)
        }
        16 => {
            // CanSeekForward: OATRUE (-1).
            if args[0] != 0 {
                m.memory_write_u32(args[0], m.com_data(this, 10))?;
            }
            Ok(S_OK)
        }
        17 => {
            // CanSeekBackward: OATRUE (-1).
            if args[0] != 0 {
                m.memory_write_u32(args[0], m.com_data(this, 11))?;
            }
            Ok(S_OK)
        }
        _ => Ok(S_OK),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Formata um GUID (bytes little-endian, como na memória do guest)
    /// como string canônica — valida a codificação dos GUIDs.
    fn guid_string(g: &[u8; 16]) -> String {
        let d1 = u32::from_le_bytes([g[0], g[1], g[2], g[3]]);
        let d2 = u16::from_le_bytes([g[4], g[5]]);
        let d3 = u16::from_le_bytes([g[6], g[7]]);
        let (b8, b9, b10, b11, b12, b13, b14, b15) =
            (g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15]);
        format!(
            "{d1:08x}-{d2:04x}-{d3:04x}-{b8:02x}{b9:02x}-{b10:02x}{b11:02x}{b12:02x}{b13:02x}{b14:02x}{b15:02x}"
        )
    }

    #[test]
    fn guids_decodificam_certo() {
        assert_eq!(
            guid_string(&CLSID_FILTER_GRAPH),
            "e436ebb3-524f-11ce-9f53-0020af0ba770"
        );
        assert_eq!(
            guid_string(&IID_IUNKNOWN),
            "00000000-0000-0000-c000-000000000046"
        );
        assert_eq!(
            guid_string(&IID_IFILTERGRAPH),
            "56a8689f-0ad4-11ce-b03a-0020af0ba770"
        );
        assert_eq!(
            guid_string(&IID_IFILTERGRAPH2),
            "36b73882-c2c8-11cf-8b46-00805f6cef60"
        );
        assert_eq!(
            guid_string(&IID_IGRAPHBUILDER),
            "56a868a9-0ad4-11ce-b03a-0020af0ba770"
        );
        assert_eq!(
            guid_string(&IID_IMEDIACONTROL),
            "56a868b1-0ad4-11ce-b03a-0020af0ba770"
        );
        assert_eq!(
            guid_string(&IID_IMEDIAEVENT),
            "56a868b6-0ad4-11ce-b03a-0020af0ba770"
        );
        assert_eq!(
            guid_string(&IID_IMEDIAEVENTEX),
            "56a868c0-0ad4-11ce-b03a-0020af0ba770"
        );
        assert_eq!(
            guid_string(&IID_IVIDEOWINDOW),
            "56a868b4-0ad4-11ce-b03a-0020af0ba770"
        );
        assert_eq!(
            guid_string(&IID_IBASICVIDEO),
            "56a868b5-0ad4-11ce-b03a-0020af0ba770"
        );
        assert_eq!(
            guid_string(&IID_IBASICAUDIO),
            "56a868b3-0ad4-11ce-b03a-0020af0ba770"
        );
        assert_eq!(
            guid_string(&IID_IMEDIASEEKING),
            "36b73880-c2c8-11cf-8b46-00805f6cef60"
        );
        assert_eq!(
            guid_string(&IID_IMEDIAPOSITION),
            "56a868b2-0ad4-11ce-b03a-0020af0ba770"
        );
    }

    #[test]
    fn tabelas_tem_o_tamanho_certo() {
        assert_eq!(IGRAPHBUILDER.len(), 18);
        assert_eq!(IFILTERGRAPH2.len(), 21);
        assert_eq!(IMEDIACONTROL.len(), 16);
        assert_eq!(IMEDIAEVENT.len(), 13);
        assert_eq!(IMEDIAEVENTEX.len(), 16);
        assert_eq!(IVIDEOWINDOW.len(), 46);
        assert_eq!(IBASICVIDEO.len(), 39);
        assert_eq!(IBASICAUDIO.len(), 11);
        assert_eq!(IMEDIASEEKING.len(), 20);
        assert_eq!(IMEDIAPOSITION.len(), 18);
    }

    #[test]
    fn nomes_nas_posicoes_criticas() {
        // Os slots que o jogo chama de fato têm que estar no índice certo.
        assert_eq!(IGRAPHBUILDER[13], "RenderFile");
        assert_eq!(IGRAPHBUILDER[14], "AddSourceFilter");
        assert_eq!(IMEDIACONTROL[7], "Run");
        assert_eq!(IMEDIACONTROL[10], "GetState");
        assert_eq!(IMEDIACONTROL[15], "StopWhenReady");
        assert_eq!(IMEDIAEVENT[9], "WaitForCompletion");
        assert_eq!(IMEDIAEVENT[8], "GetEvent");
        assert_eq!(IMEDIAEVENTEX[13], "SetNotifyWindow");
        assert_eq!(IVIDEOWINDOW[29], "put_Owner");
        assert_eq!(IVIDEOWINDOW[39], "SetWindowPosition");
        assert_eq!(IFILTERGRAPH2[18], "AddSourceFilterForMoniker");
        assert_eq!(IFILTERGRAPH2[20], "RenderEx");
        assert_eq!(IBASICAUDIO[7], "put_Volume");
        assert_eq!(IBASICAUDIO[8], "get_Volume");
    }

    #[test]
    fn iunknown_tem_2_0_0_em_todas_as_interfaces() {
        for kind in [
            "IGraphBuilder",
            "IFilterGraph2",
            "IMediaControl",
            "IMediaEvent",
            "IMediaEventEx",
            "IVideoWindow",
            "IBasicVideo",
            "IBasicAudio",
            "IMediaSeeking",
        ] {
            assert_eq!(method_nargs(kind, 0), 2, "{kind} QI");
            assert_eq!(method_nargs(kind, 1), 0, "{kind} AddRef");
            assert_eq!(method_nargs(kind, 2), 0, "{kind} Release");
        }
    }

    #[test]
    fn nargs_dos_metodos_do_caminho_da_cutscene() {
        // O caminho do PlayCutscene: RenderFile -> Run -> WaitForCompletion
        // -> StopWhenReady (limpeza). Um nargs errado aqui corrompe a pilha.
        assert_eq!(method_nargs("IGraphBuilder", 13), 2); // RenderFile
        assert_eq!(method_nargs("IMediaControl", 7), 0); // Run
        assert_eq!(method_nargs("IMediaControl", 10), 2); // GetState
        assert_eq!(method_nargs("IMediaControl", 15), 0); // StopWhenReady
        assert_eq!(method_nargs("IMediaEvent", 9), 2); // WaitForCompletion
        assert_eq!(method_nargs("IMediaEvent", 8), 4); // GetEvent
        assert_eq!(method_nargs("IMediaEvent", 7), 1); // GetEventHandle
        assert_eq!(method_nargs("IVideoWindow", 29), 1); // put_Owner
        assert_eq!(method_nargs("IVideoWindow", 39), 4); // SetWindowPosition
        assert_eq!(method_nargs("IVideoWindow", 38), 5); // NotifyOwnerMessage
        assert_eq!(method_nargs("IVideoWindow", 37), 0); // SetWindowForeground
    }

    #[test]
    fn nargs_das_outras_interfaces() {
        assert_eq!(method_nargs("IFilterGraph2", 18), 4); // AddSourceFilterForMoniker
        assert_eq!(method_nargs("IFilterGraph2", 19), 2); // ReconnectEx
        assert_eq!(method_nargs("IFilterGraph2", 20), 3); // RenderEx
        assert_eq!(method_nargs("IFilterGraph2", 13), 2); // RenderFile (herdado)
        assert_eq!(method_nargs("IMediaEventEx", 13), 3); // SetNotifyWindow
        assert_eq!(method_nargs("IMediaEventEx", 14), 1); // SetNotifyFlags
        assert_eq!(method_nargs("IMediaEventEx", 15), 1); // GetNotifyFlags
        assert_eq!(method_nargs("IBasicVideo", 34), 2); // GetVideoSize
        assert_eq!(method_nargs("IBasicVideo", 28), 4); // SetSourcePosition
        assert_eq!(method_nargs("IBasicVideo", 35), 4); // GetVideoPaletteEntries
        assert_eq!(method_nargs("IBasicAudio", 7), 1); // put_Volume
        assert_eq!(method_nargs("IBasicAudio", 10), 1); // get_Balance
        assert_eq!(method_nargs("IMediaSeeking", 13), 4); // ConvertTimeFormat
        assert_eq!(method_nargs("IMediaSeeking", 15), 2); // GetPositions
        assert_eq!(method_nargs("IMediaSeeking", 19), 2); // GetAvailable
        assert_eq!(method_nargs("IMediaSeeking", 10), 1); // GetDuration
        assert_eq!(method_nargs("IGraphBuilder", 7), 3); // ConnectDirect
        assert_eq!(method_nargs("IGraphBuilder", 14), 3); // AddSourceFilter
        assert_eq!(method_nargs("IMediaControl", 6), 8); // Invoke
    }
}
