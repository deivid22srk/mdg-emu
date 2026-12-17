//! DirectDraw mínimo (`ddraw.dll`, era DirectX 5–7).
//!
//! Os jogos de teste importam as funções flat de `ddraw.dll`
//! (`DirectDrawCreate`, `DirectDrawCreateEx`, `DirectDrawEnumerateExA` —
//! Batman via `video_vf.dll`/`graphicsetup.dll`); sem este módulo o boot
//! abortava com `UnimplementedImport`. Este é um **stub aproximado**,
//! documentado como tal:
//!
//! - `DirectDrawCreate` devolve um objeto `IDirectDraw` (v1, como na
//!   API real) e `DirectDrawCreateEx` o objeto da IID pedida
//!   (`IDirectDraw`/`2`/`3`/`4`/`7`); IID desconhecida é
//!   `E_NOINTERFACE`. O `QueryInterface` entre versões cria o objeto
//!   da versão pedida com a **vtable daquela versão** (ACHADO-054,
//!   Fase 6): os slots de `GetSurfaceFromDC` em diante deslocam entre
//!   v1–3 e v4/7, e `SetDisplayMode`/`WaitForVerticalBlank` mudam de
//!   aridade — aliasar a vtable do 7 para um chamador v2 chamaria o
//!   método errado. As versões do mesmo device partilham o estado
//!   (coop level/display mode) via objeto-raiz (`data[7]`).
//! - Só alguns métodos têm semântica: `QueryInterface`, `AddRef`/
//!   `Release` (refcount v2, como no resto do emulador),
//!   `SetCooperativeLevel`, `GetCaps` (estruturas zeradas + `dwSize`),
//!   `SetDisplayMode`, `GetMonitorFrequency`, `GetScanLine`,
//!   `GetVerticalBlankStatus`, `CreateSurface`/`DuplicateSurface`
//!   (superfície mínima), `CreateClipper`/`CreatePalette` (objetos
//!   mínimos) e `GetSurfaceFromDC` (v4/7). O resto dos slots devolve
//!   `E_NOTIMPL` (`0x80004001`) com a contagem de argumentos da
//!   assinatura real — quem chama um método não implementado falha de
//!   forma visível em vez de seguir com dados inventados.
//! - A superfície (`IDirectDrawSurface7`) aceita `Flip`/`Blt`/`BltFast`
//!   retornando `DD_OK` (nada é desenhado — o backend de vídeo é o D3D8)
//!   e responde `GetCaps`/`GetPixelFormat`/`GetSurfaceDesc` com valores
//!   básicos. `Lock` devolve `E_NOTIMPL` (não há framebuffer do guest
//!   para expor; fingir um `lpSurface` com offset incerto seria pior).
//!   QI da superfície para `IDirectDrawSurface`/`2`/`3`/`4` ainda é
//!   `E_NOINTERFACE` (parcial declarado: as vtables antigas da
//!   superfície têm inserções próprias e não foram modeladas).
//! - Os `DirectDrawEnumerate*` chamam o callback **uma vez** para o
//!   display primário virtual e devolvem `DD_OK`.
//!
//! Roteamento: o `call_com` em `lib.rs` desvia os kinds DirectDraw
//! para cá (mesmo padrão do `IMalloc` em `imalloc.rs`); o `d3d8.rs`
//! não foi tocado.

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;
use emu_api::{Address, EmuResult};

use crate::Machine;

/// Métodos de `IDirectDraw`/`IDirectDraw2`/`IDirectDraw3` na ordem da
/// vtable (IUnknown + 20): sem `GetSurfaceFromDC` (entrou no v4), logo
/// `GetVerticalBlankStatus` em diante fica um slot antes do v4/7.
pub const IDIRECTDRAW: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "Compact",
    "CreateClipper",
    "CreatePalette",
    "CreateSurface",
    "DuplicateSurface",
    "EnumDisplayModes",
    "EnumSurfaces",
    "FlipToGDI",
    "GetCaps",
    "GetDisplayMode",
    "GetFourCCCodes",
    "GetGDISurface",
    "GetMonitorFrequency",
    "GetScanLine",
    "GetVerticalBlankStatus",
    "Initialize",
    "RestoreAllSurfaces",
    "SetCooperativeLevel",
    "SetDisplayMode",
    "WaitForVerticalBlank",
];

/// Métodos de `IDirectDraw4`/`IDirectDraw7` na ordem da vtable
/// (IUnknown + 21; o 7 não acrescentou métodos ao device).
pub const IDIRECTDRAW7: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "Compact",
    "CreateClipper",
    "CreatePalette",
    "CreateSurface",
    "DuplicateSurface",
    "EnumDisplayModes",
    "EnumSurfaces",
    "FlipToGDI",
    "GetCaps",
    "GetDisplayMode",
    "GetFourCCCodes",
    "GetGDISurface",
    "GetMonitorFrequency",
    "GetScanLine",
    "GetSurfaceFromDC",
    "GetVerticalBlankStatus",
    "Initialize",
    "RestoreAllSurfaces",
    "SetCooperativeLevel",
    "SetDisplayMode",
    "WaitForVerticalBlank",
];

/// Métodos de `IDirectDrawSurface7` na ordem da vtable (IUnknown + 35).
pub const IDIRECTDRAWSURFACE7: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "AddAttachedSurface",
    "AddOverlayDirtyRect",
    "Blt",
    "BltBatch",
    "BltFast",
    "DeleteAttachedSurface",
    "EnumAttachedSurfaces",
    "EnumOverlayZOrders",
    "Flip",
    "GetAttachedSurface",
    "GetBltStatus",
    "GetCaps",
    "GetClipper",
    "GetColorKey",
    "GetDC",
    "GetFlipStatus",
    "GetOverlayPosition",
    "GetPalette",
    "GetPixelFormat",
    "GetSurfaceDesc",
    "Initialize",
    "IsLost",
    "Lock",
    "ReleaseDC",
    "Restore",
    "SetClipper",
    "SetColorKey",
    "SetOverlayPosition",
    "SetPalette",
    "StartSecureMode",
    "StopSecureMode",
    "Unlock",
    "UpdateOverlay",
    "UpdateOverlayDisplay",
    "UpdateOverlayZOrder",
];

/// Métodos mínimos de `IDirectDrawClipper`/`IDirectDrawPalette`: só
/// IUnknown (o resto dos slots é `E_NOTIMPL` pelo caminho padrão).
pub const IDIRECTDRAWCLIPPER: &[&str] = &["QueryInterface", "AddRef", "Release"];
pub const IDIRECTDRAWPALETTE: &[&str] = &["QueryInterface", "AddRef", "Release"];

/// IID_IUnknown = {00000000-0000-0000-C000-000000000046}.
const IID_IUNKNOWN: [u8; 16] = [
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];
/// IID_IDirectDraw = {6C14DB80-A733-11CE-A521-0020AF0BE560} (LE).
pub const IID_IDIRECTDRAW: [u8; 16] = [
    0x80, 0xDB, 0x14, 0x6C, 0x33, 0xA7, 0xCE, 0x11, 0xA5, 0x21, 0x00, 0x20, 0xAF, 0x0B, 0xE5, 0x60,
];
/// IID_IDirectDraw2 = {B3A6F3E0-2B43-11CF-A2DE-00AA00B93356} (LE).
pub const IID_IDIRECTDRAW2: [u8; 16] = [
    0xE0, 0xF3, 0xA6, 0xB3, 0x43, 0x2B, 0xCF, 0x11, 0xA2, 0xDE, 0x00, 0xAA, 0x00, 0xB9, 0x33, 0x56,
];
/// IID_IDirectDraw3 = {618F8AD4-8B7A-11D0-8FCC-00C04FD9189D} (LE).
pub const IID_IDIRECTDRAW3: [u8; 16] = [
    0xD4, 0x8A, 0x8F, 0x61, 0x7A, 0x8B, 0xD0, 0x11, 0x8F, 0xCC, 0x00, 0xC0, 0x4F, 0xD9, 0x18, 0x9D,
];
/// IID_IDirectDraw4 = {9C59509A-39BD-11D1-8C4A-00C04FD930C5} (LE).
pub const IID_IDIRECTDRAW4: [u8; 16] = [
    0x9A, 0x09, 0x59, 0x9C, 0xBD, 0x39, 0xD1, 0x11, 0x8C, 0x4A, 0x00, 0xC0, 0x4F, 0xD9, 0x30, 0xC5,
];
/// IID_IDirectDraw7 = {15E65EC0-3B9C-11D2-B92F-00609797EA5B} (LE).
pub const IID_IDIRECTDRAW7: [u8; 16] = [
    0xC0, 0x5E, 0xE6, 0x15, 0x9C, 0x3B, 0xD2, 0x11, 0xB9, 0x2F, 0x00, 0x60, 0x97, 0x97, 0xEA, 0x5B,
];
/// IID_IDirectDrawSurface7 = {06675A80-3B9B-11D2-B92F-00609797EA5B} (LE).
pub const IID_IDIRECTDRAWSURFACE7: [u8; 16] = [
    0x80, 0x5A, 0x67, 0x06, 0x9B, 0x3B, 0xD2, 0x11, 0xB9, 0x2F, 0x00, 0x60, 0x97, 0x97, 0xEA, 0x5B,
];
// GUIDs errados que este módulo aceitava antes da Fase 6 (caudas
// trocadas). Continuam aceitos no QI para não quebrar quem quer que
// tenha sido compilado contra eles; os canônicos acima são os reais.
const IID_IDIRECTDRAW4_LEGACY: [u8; 16] = [
    0x9A, 0x09, 0x59, 0x9C, 0xBD, 0x39, 0xD1, 0x11, 0x8C, 0x4A, 0x00, 0xA0, 0xC9, 0x05, 0x28, 0x43,
];
const IID_IDIRECTDRAW7_LEGACY: [u8; 16] = [
    0xC0, 0x5E, 0xE6, 0x15, 0x9C, 0x3B, 0xD2, 0x11, 0xB9, 0x2F, 0x00, 0x60, 0x97, 0x94, 0xB2, 0x8B,
];
const IID_IDIRECTDRAWSURFACE7_LEGACY: [u8; 16] = [
    0x80, 0x5A, 0x67, 0x06, 0x9C, 0x3B, 0xD2, 0x11, 0xB9, 0x2F, 0x00, 0x60, 0x97, 0x94, 0xB2, 0x8B,
];

/// `(kind, tabela)` do device para uma IID, se for uma versão
/// conhecida de `IDirectDraw*` (ou `IUnknown`, que cai no v7).
pub fn device_kind_for_iid(guid: &[u8; 16]) -> Option<(&'static str, &'static [&'static str])> {
    match *guid {
        g if g == IID_IDIRECTDRAW => Some(("IDirectDraw", IDIRECTDRAW)),
        g if g == IID_IDIRECTDRAW2 => Some(("IDirectDraw2", IDIRECTDRAW)),
        g if g == IID_IDIRECTDRAW3 => Some(("IDirectDraw3", IDIRECTDRAW)),
        g if g == IID_IDIRECTDRAW4 || g == IID_IDIRECTDRAW4_LEGACY => {
            Some(("IDirectDraw4", IDIRECTDRAW7))
        }
        g if g == IID_IDIRECTDRAW7 || g == IID_IDIRECTDRAW7_LEGACY => {
            Some(("IDirectDraw7", IDIRECTDRAW7))
        }
        _ => None,
    }
}

fn is_device_kind(kind: &str) -> bool {
    matches!(
        kind,
        "IDirectDraw" | "IDirectDraw2" | "IDirectDraw3" | "IDirectDraw4" | "IDirectDraw7"
    )
}

/// Aridade (sem o `this`) dos métodos cuja assinatura muda entre
/// versões: v1–3 `SetDisplayMode(w,h,bpp)`/`WaitForVerticalBlank(flags)`;
/// v4/7 ganham `refresh/flags` e o `hEvent`.
fn device_nargs(kind: &str, method: &str) -> u32 {
    let old = matches!(kind, "IDirectDraw" | "IDirectDraw2" | "IDirectDraw3");
    match method {
        "QueryInterface" => 2,
        "AddRef" | "Release" | "Compact" | "FlipToGDI" | "RestoreAllSurfaces" => 0,
        "CreateClipper" | "CreateSurface" | "GetGDISurface" => 3,
        "CreatePalette" | "EnumDisplayModes" | "EnumSurfaces" => 4,
        "DuplicateSurface" | "GetCaps" | "GetFourCCCodes" | "SetCooperativeLevel" => 2,
        "GetDisplayMode"
        | "GetMonitorFrequency"
        | "GetScanLine"
        | "GetVerticalBlankStatus"
        | "Initialize" => 1,
        "GetSurfaceFromDC" => 2,
        "SetDisplayMode" => {
            if old {
                3
            } else {
                5
            }
        }
        "WaitForVerticalBlank" => {
            if old {
                1
            } else {
                2
            }
        }
        _ => 0,
    }
}

const S_OK: u32 = 0;
const DD_OK: u32 = 0;
const E_NOINTERFACE: u32 = 0x8000_0402;
const E_NOTIMPL: u32 = 0x8000_4001;
const E_POINTER: u32 = 0x8000_4003;

/// Slots de `data` do `IDirectDraw7`: [0]=hwnd do SetCooperativeLevel,
/// [1]=flags, [2]=largura do SetDisplayMode, [3]=altura, [4]=bpp.

/// Cria o objeto do device na versão pedida (display primário
/// virtual). `data[7]` guarda o objeto-raiz que partilha o estado
/// entre versões (0 = ele próprio é a raiz).
pub fn create_direct_draw_kind(
    ctx: &mut dyn HleContext,
    kind: &'static str,
    methods: &'static [&'static str],
) -> Address {
    ctx.create_com(kind, methods, &[0; 8])
}

/// `DirectDrawCreate`: objeto `IDirectDraw` (v1), como na API real —
/// quem quer v2/3/7 faz `QueryInterface`.
pub fn create_direct_draw(ctx: &mut dyn HleContext) -> Address {
    create_direct_draw_kind(ctx, "IDirectDraw", IDIRECTDRAW)
}

/// Enumeração mínima de dispositivos DirectDraw: chama o callback uma
/// vez (display primário) e devolve `DD_OK`.
///
/// - `DirectDrawEnumerateExA`: `(lpCallback, lpContext, dwFlags)`;
///   callback `(char* nome, char* desc, GUID* guid, void* ctx, HMONITOR)`.
/// - `DirectDrawEnumerateExW`: idem com strings UTF-16.
/// - `DirectDrawEnumerateA/W`: `(lpCallback, lpContext)`; callback sem
///   o `HMONITOR` — passamos os 5 args de qualquer jeito (o host
///   restaura `esp` após o `call_guest`, então um slot a mais é inócuo).
///
/// O retorno do callback segue o contrato real: `DDENUMRET_OK` (1)
/// continua, `DDENUMRET_CANCEL` (0) para — com um só dispositivo só
/// importa para não chamar duas vezes.
pub fn enumerate(ctx: &mut dyn HleContext, wide: bool, _ex: bool) -> EmuResult<u32> {
    let callback = ctx.arg32(0)?;
    let context = ctx.arg32(1)?;
    if callback == 0 {
        return Ok(E_POINTER);
    }
    let name_ptr = if wide {
        write_wide(ctx, "Primary Display Driver")
    } else {
        ctx.guest_write_str("Primary Display Driver")
    };
    let desc_ptr = if wide {
        write_wide(ctx, "Primary Display Driver")
    } else {
        ctx.guest_write_str("Primary Display Driver")
    };
    if name_ptr == 0 || desc_ptr == 0 {
        return Ok(E_POINTER);
    }
    // GUID NULL = dispositivo primário (o contrato do ddraw.h).
    let _ret = ctx.call_guest(callback, &[name_ptr, desc_ptr, 0, context, 0])?;
    Ok(DD_OK)
}

fn write_wide(ctx: &mut dyn HleContext, s: &str) -> Address {
    let bytes: Vec<u8> = s
        .encode_utf16()
        .chain(std::iter::once(0u16))
        .flat_map(|w| w.to_le_bytes())
        .collect();
    let addr = ctx.guest_alloc(bytes.len() as u32, 2);
    if addr != 0 {
        let _ = ctx.memory_write_buf(addr, &bytes);
    }
    addr
}

/// Objeto-raiz do device (partilha coop level/display mode entre as
/// versões obtidas por QI): `data[7]` != 0 aponta para a raiz.
fn device_root(m: &Machine, this: Address) -> Address {
    let root = m.com.data(this, 7);
    if root != 0 {
        root
    } else {
        this
    }
}

/// `IUnknown::QueryInterface`: no device, qualquer versão
/// `IDirectDraw`/`2`/`3`/`4`/`7` é aceita e devolve um objeto com a
/// vtable daquela versão ligado à mesma raiz (a própria versão e
/// `IUnknown` devolvem `this`). Na superfície só
/// `IDirectDrawSurface7` (as antigas são parcial declarado).
/// `riid == 0` mantém a leniência do resto do emulador. Outra IID é
/// `E_NOINTERFACE` com `*ppv = NULL`.
fn query_interface(
    m: &mut Machine,
    kind: &str,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    let riid = args[0];
    let out = args[1];
    let mut guid = [0u8; 16];
    if riid != 0 {
        let _ = m.mem.read(riid, &mut guid);
    }
    let self_ok = riid == 0
        || guid == IID_IUNKNOWN
        || (kind == "IDirectDrawSurface7"
            && (guid == IID_IDIRECTDRAWSURFACE7 || guid == IID_IDIRECTDRAWSURFACE7_LEGACY))
        || (is_device_kind(kind) && device_kind_for_iid(&guid).map(|(k, _)| k) == Some(kind));
    if self_ok {
        if let Some(o) = m.com.objects.iter_mut().find(|o| o.this == this) {
            o.refcount = o.refcount.saturating_add(1);
        }
        if out != 0 {
            m.memory_write_u32(out, this)?;
        }
        return Ok((S_OK, 2));
    }
    if is_device_kind(kind) {
        if let Some((k, methods)) = device_kind_for_iid(&guid) {
            let root = device_root(m, this);
            let obj = m.create_com_object(k, methods, vec![0, 0, 0, 0, 0, 0, 0, root])?;
            if out != 0 {
                m.memory_write_u32(out, obj)?;
            }
            return Ok((S_OK, 2));
        }
    }
    if out != 0 {
        m.memory_write_u32(out, 0)?;
    }
    Ok((E_NOINTERFACE, 2))
}

/// Refcount v2 (espelho do handler central em `d3d8::dispatch` e do
/// `imalloc::dispatch`): `Release` só decrementa, nunca remove.
fn addref_release(m: &mut Machine, index: usize, this: Address) -> Option<(u32, u32)> {
    let o = m.com.objects.iter_mut().find(|o| o.this == this)?;
    if index == 1 {
        o.refcount = o.refcount.saturating_add(1);
    } else {
        o.refcount = o.refcount.saturating_sub(1);
    }
    Some((o.refcount, 0))
}

/// Cria o objeto-superfície mínimo a partir de um `DDSURFACEDESC2*`
/// (lê só os campos iniciais estáveis: dwHeight@8, dwWidth@12).
fn create_surface(m: &mut Machine, desc: u32, parent: Address) -> EmuResult<Address> {
    let (width, height) = if desc != 0 {
        (
            m.memory_read_u32(desc + 12).unwrap_or(0),
            m.memory_read_u32(desc + 8).unwrap_or(0),
        )
    } else {
        (0, 0)
    };
    let surf = m.create_com_object(
        "IDirectDrawSurface7",
        IDIRECTDRAWSURFACE7,
        vec![parent, width, height, 0, 0, 0, 0, 0],
    )?;
    Ok(surf)
}

/// Despacha um método DirectDraw. Mesmo contrato do `dispatch` de
/// `d3d8.rs`: devolve `(valor_em_eax, nº de args a limpar)`.
pub fn dispatch(
    m: &mut Machine,
    kind: &str,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => return query_interface(m, kind, this, args),
        1 | 2 => {
            if let Some(r) = addref_release(m, index, this) {
                return Ok(r);
            }
            return Ok((0, 0));
        }
        _ => {}
    }
    if is_device_kind(kind) {
        dispatch_device(m, kind, index, this, args)
    } else if kind == "IDirectDrawSurface7" {
        dispatch_surface7(m, index, this, args)
    } else {
        Ok((E_NOTIMPL, 0))
    }
}

/// Dispatch do device por **nome** do método: o mesmo método vive em
/// slots diferentes no v1–3 e no v4/7 (ver `IDIRECTDRAW`), então o
/// índice sozinho não identifica a operação.
fn dispatch_device(
    m: &mut Machine,
    kind: &str,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    let table: &[&str] = if matches!(kind, "IDirectDraw" | "IDirectDraw2" | "IDirectDraw3") {
        IDIRECTDRAW
    } else {
        IDIRECTDRAW7
    };
    let Some(&method) = table.get(index) else {
        return Ok((E_NOTIMPL, 0));
    };
    let nargs = device_nargs(kind, method);
    let root = device_root(m, this);
    let result = match method {
        // CreateClipper(dwFlags, ppClipper, pUnkOuter) -> objeto mínimo.
        "CreateClipper" => {
            let out = args[1];
            if out == 0 {
                return Ok((E_POINTER, nargs));
            }
            let obj = m.create_com_object("IDirectDrawClipper", IDIRECTDRAWCLIPPER, vec![0; 4])?;
            m.memory_write_u32(out, obj)?;
            DD_OK
        }
        // CreatePalette(dwFlags, lpColorTable, ppPalette, pUnkOuter).
        "CreatePalette" => {
            let out = args[2];
            if out == 0 {
                return Ok((E_POINTER, nargs));
            }
            let obj = m.create_com_object("IDirectDrawPalette", IDIRECTDRAWPALETTE, vec![0; 4])?;
            m.memory_write_u32(out, obj)?;
            DD_OK
        }
        // CreateSurface(lpDesc, ppSurface, pUnkOuter)
        "CreateSurface" => {
            let out = args[1];
            if out == 0 {
                return Ok((E_POINTER, nargs));
            }
            let surf = create_surface(m, args[0], root)?;
            m.memory_write_u32(out, surf)?;
            DD_OK
        }
        // DuplicateSurface(lpSurface, ppSurface)
        "DuplicateSurface" => {
            let src = args[0];
            let out = args[1];
            if out == 0 {
                return Ok((E_POINTER, nargs));
            }
            let (w, h) = (m.com_data(src, 1), m.com_data(src, 2));
            let surf = m.create_com_object(
                "IDirectDrawSurface7",
                IDIRECTDRAWSURFACE7,
                vec![root, w, h, 0, 0, 0, 0, 0],
            )?;
            m.memory_write_u32(out, surf)?;
            DD_OK
        }
        // GetCaps(lpDDCaps, lpDDHELCaps): zera os dois DDCAPS (108 bytes
        // cada) e carimba dwSize — caps "vazios" são o que o stub promete.
        "GetCaps" => {
            for &ptr in &[args[0], args[1]] {
                if ptr != 0 {
                    let _ = m.memory_write_buf(ptr, &[0u8; 108]);
                    let _ = m.memory_write_u32(ptr, 108);
                }
            }
            DD_OK
        }
        // GetGDISurface(ppSurface): superfície primária mínima.
        "GetGDISurface" => {
            let out = args[0];
            if out == 0 {
                return Ok((E_POINTER, nargs));
            }
            let surf = create_surface(m, 0, root)?;
            m.memory_write_u32(out, surf)?;
            DD_OK
        }
        // GetMonitorFrequency(lpdwFrequency): 60 Hz fictício.
        "GetMonitorFrequency" => {
            if args[0] != 0 {
                m.memory_write_u32(args[0], 60)?;
            }
            DD_OK
        }
        // GetScanLine(lpdwScanLine): linha 0 (sempre no blank).
        "GetScanLine" => {
            if args[0] != 0 {
                m.memory_write_u32(args[0], 0)?;
            }
            DD_OK
        }
        // GetSurfaceFromDC(hdc, ppSurface) — só v4/7.
        "GetSurfaceFromDC" => {
            let out = args[1];
            if out == 0 {
                return Ok((E_POINTER, nargs));
            }
            let surf = create_surface(m, 0, root)?;
            m.memory_write_u32(out, surf)?;
            DD_OK
        }
        // GetVerticalBlankStatus(lpbIsInVB)
        "GetVerticalBlankStatus" => {
            if args[0] != 0 {
                m.memory_write_u32(args[0], 0)?;
            }
            DD_OK
        }
        // SetCooperativeLevel(hwnd, dwFlags) — estado na raiz.
        "SetCooperativeLevel" => {
            m.com_set_data(root, 0, args[0]);
            m.com_set_data(root, 1, args[1]);
            DD_OK
        }
        // SetDisplayMode(w, h, bpp[, refresh, flags]) — estado na raiz.
        "SetDisplayMode" => {
            m.com_set_data(root, 2, args[0]);
            m.com_set_data(root, 3, args[1]);
            m.com_set_data(root, 4, args[2]);
            DD_OK
        }
        "RestoreAllSurfaces" | "WaitForVerticalBlank" => DD_OK,
        // Compact/Enum*/FlipToGDI/GetDisplayMode/GetFourCCCodes/
        // Initialize: E_NOTIMPL com a aridade real.
        _ => E_NOTIMPL,
    };
    Ok((result, nargs))
}

fn dispatch_surface7(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        // Blt(lpDestRect, lpSrcSurface, lpSrcRect, dwFlags, lpFX)
        5 => Ok((DD_OK, 5)),
        // BltFast(x, y, lpSrcSurface, lpSrcRect, dwFlags)
        7 => Ok((DD_OK, 5)),
        // Flip(lpTargetSurface) — assinatura real de 1 arg no Surface7.
        11 => Ok((DD_OK, 1)),
        // GetCaps(lpDDSCaps): DDSCAPS (24 bytes) zerado.
        14 => {
            if args[0] != 0 {
                let _ = m.memory_write_buf(args[0], &[0u8; 24]);
            }
            Ok((DD_OK, 1))
        }
        // GetPixelFormat(lpDDPixelFormat): RGB 32bpp plausível
        // (dwSize=32, DDPF_RGB=0x40, máscaras 0x00FF0000/0x0000FF00/0x000000FF).
        21 => {
            let ptr = args[0];
            if ptr != 0 {
                let mut fmt = [0u8; 32];
                fmt[0..4].copy_from_slice(&32u32.to_le_bytes());
                fmt[4..8].copy_from_slice(&0x40u32.to_le_bytes());
                fmt[12..16].copy_from_slice(&32u32.to_le_bytes());
                fmt[16..20].copy_from_slice(&0x00FF_0000u32.to_le_bytes());
                fmt[20..24].copy_from_slice(&0x0000_FF00u32.to_le_bytes());
                fmt[24..28].copy_from_slice(&0x0000_00FFu32.to_le_bytes());
                m.memory_write_buf(ptr, &fmt)?;
            }
            Ok((DD_OK, 1))
        }
        // GetSurfaceDesc(lpDesc): zera até o dwSize que o chamador
        // declarou (limitado a 124) e preenche os campos iniciais
        // estáveis (dwSize/dwFlags/dwHeight/dwWidth/lPitch).
        22 => {
            let ptr = args[0];
            if ptr != 0 {
                let declared = m.memory_read_u32(ptr).unwrap_or(0);
                let size = if (28..=124).contains(&declared) {
                    declared
                } else {
                    124
                };
                let buf = vec![0u8; size as usize];
                m.memory_write_buf(ptr, &buf)?;
                let (w, h) = (m.com_data(this, 1), m.com_data(this, 2));
                let (w, h) = (if w == 0 { 640 } else { w }, if h == 0 { 480 } else { h });
                m.memory_write_u32(ptr, 124)?;
                m.memory_write_u32(ptr + 4, 0x1 | 0x8 | 0x10 | 0x1000)?; // DDSD_CAPS|HEIGHT|WIDTH|PIXELFORMAT-ish
                m.memory_write_u32(ptr + 8, h)?;
                m.memory_write_u32(ptr + 12, w)?;
                m.memory_write_u32(ptr + 16, w.saturating_mul(4))?;
            }
            Ok((DD_OK, 1))
        }
        // IsLost(): superfície nunca se perde neste stub.
        24 => Ok((DD_OK, 0)),
        // Lock(...) — sem framebuffer do guest para entregar: E_NOTIMPL
        // explícito (4 args) em vez de um ponteiro inventado.
        25 => Ok((E_NOTIMPL, 4)),
        // Restore(): nada a restaurar.
        27 => Ok((DD_OK, 0)),
        // Unlock(lpRect)
        34 => Ok((DD_OK, 1)),
        // Restante: E_NOTIMPL (contagem desconhecida para vários slots —
        // 0 é o que o caminho padrão do emulador usa).
        _ => Ok((E_NOTIMPL, 0)),
    }
}
