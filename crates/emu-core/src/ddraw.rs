//! DirectDraw mínimo (`ddraw.dll`, era DirectX 7).
//!
//! Os jogos de teste importam as funções flat de `ddraw.dll`
//! (`DirectDrawCreate`, `DirectDrawCreateEx`, `DirectDrawEnumerateExA` —
//! Batman via `video_vf.dll`/`graphicsetup.dll`); sem este módulo o boot
//! abortava com `UnimplementedImport`. Este é um **stub aproximado**,
//! documentado como tal:
//!
//! - `DirectDrawCreate`/`DirectDrawCreateEx` devolvem um objeto COM
//!   `IDirectDraw7` mínimo (kind `"IDirectDraw7"`). O `lpGUID` é ignorado
//!   (NULL ou qualquer GUID = display primário — só existe um).
//! - Só alguns métodos têm semântica: `QueryInterface` (só `IID_IUnknown`
//!   e `IID_IDirectDraw7`/`IID_IDirectDraw4`), `AddRef`/`Release`
//!   (refcount v2, como no resto do emulador), `SetCooperativeLevel`,
//!   `GetCaps` (estruturas zeradas + `dwSize`), `SetDisplayMode`,
//!   `GetMonitorFrequency`, `GetScanLine`, `GetVerticalBlankStatus`,
//!   `CreateSurface`/`DuplicateSurface` (superfície mínima),
//!   `CreateClipper`/`CreatePalette` (objetos mínimos) e
//!   `GetSurfaceFromDC`. O resto dos slots devolve `E_NOTIMPL`
//!   (`0x80004001`) com a contagem de argumentos da assinatura real
//!   quando conhecida — quem chama um método não implementado falha de
//!   forma visível em vez de seguir com dados inventados.
//! - A superfície (`IDirectDrawSurface7`) aceita `Flip`/`Blt`/`BltFast`
//!   retornando `DD_OK` (nada é desenhado — o backend de vídeo é o D3D8)
//!   e responde `GetCaps`/`GetPixelFormat`/`GetSurfaceDesc` com valores
//!   básicos. `Lock` devolve `E_NOTIMPL` (não há framebuffer do guest
//!   para expor; fingir um `lpSurface` com offset incerto seria pior).
//! - Os `DirectDrawEnumerate*` chamam o callback **uma vez** para o
//!   display primário virtual e devolvem `DD_OK`.
//!
//! Roteamento: o `call_com` em `lib.rs` desvia os kinds
//! `"IDirectDraw7"`/`"IDirectDrawSurface7"`/`"IDirectDrawClipper"`/
//! `"IDirectDrawPalette"` para cá (mesmo padrão do `IMalloc` em
//! `imalloc.rs`); o `d3d8.rs` não foi tocado.

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;
use emu_api::{Address, EmuResult};

use crate::Machine;

/// Métodos de `IDirectDraw7` na ordem da vtable (IUnknown + 21).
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
/// IID_IDirectDraw7 = {15E65EC0-3B9C-11D2-B92F-00609794B28B} (bytes LE).
pub const IID_IDIRECTDRAW7: [u8; 16] = [
    0xC0, 0x5E, 0xE6, 0x15, 0x9C, 0x3B, 0xD2, 0x11, 0xB9, 0x2F, 0x00, 0x60, 0x97, 0x94, 0xB2, 0x8B,
];
/// IID_IDirectDraw4 = {9C59509A-39BD-11D1-8C4A-00A0C9052843} (bytes LE).
/// Aceito no objeto: a vtable 7 é prefixo-compatível para os slots que
/// implementamos e jogos DX4/DX5 costumam pedir o 4 via QI.
const IID_IDIRECTDRAW4: [u8; 16] = [
    0x9A, 0x09, 0x59, 0x9C, 0xBD, 0x39, 0xD1, 0x11, 0x8C, 0x4A, 0x00, 0xA0, 0xC9, 0x05, 0x28, 0x43,
];
/// IID_IDirectDrawSurface7 = {06675A80-3B9C-11D2-B92F-00609794B28B} (LE).
pub const IID_IDIRECTDRAWSURFACE7: [u8; 16] = [
    0x80, 0x5A, 0x67, 0x06, 0x9C, 0x3B, 0xD2, 0x11, 0xB9, 0x2F, 0x00, 0x60, 0x97, 0x94, 0xB2, 0x8B,
];

const S_OK: u32 = 0;
const DD_OK: u32 = 0;
const E_NOINTERFACE: u32 = 0x8000_0402;
const E_NOTIMPL: u32 = 0x8000_4001;
const E_POINTER: u32 = 0x8000_4003;

/// Slots de `data` do `IDirectDraw7`: [0]=hwnd do SetCooperativeLevel,
/// [1]=flags, [2]=largura do SetDisplayMode, [3]=altura, [4]=bpp.

/// Cria um objeto `IDirectDraw7` no registro COM (display primário virtual).
pub fn create_direct_draw(ctx: &mut dyn HleContext) -> Address {
    ctx.create_com("IDirectDraw7", IDIRECTDRAW7, &[0; 8])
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
pub fn enumerate(
    ctx: &mut dyn HleContext,
    wide: bool,
    _ex: bool,
) -> EmuResult<u32> {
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

/// `IUnknown::QueryInterface` mínimo: aceita IUnknown + a IID primária
/// do kind (e `riid == 0`, a leniência usada no resto do emulador);
/// qualquer outra IID é `E_NOINTERFACE` com `*ppv = NULL`.
fn query_interface(m: &mut Machine, kind: &str, this: Address, args: &[u32; 8]) -> EmuResult<(u32, u32)> {
    let riid = args[0];
    let out = args[1];
    let mut guid = [0u8; 16];
    if riid != 0 {
        let _ = m.mem.read(riid, &mut guid);
    }
    let primary_ok = match kind {
        "IDirectDraw7" => guid == IID_IDIRECTDRAW7 || guid == IID_IDIRECTDRAW4,
        "IDirectDrawSurface7" => guid == IID_IDIRECTDRAWSURFACE7,
        _ => false,
    };
    let accept = riid == 0 || guid == IID_IUNKNOWN || primary_ok;
    if accept {
        if let Some(o) = m.com.objects.iter_mut().find(|o| o.this == this) {
            o.refcount = o.refcount.saturating_add(1);
        }
        if out != 0 {
            m.memory_write_u32(out, this)?;
        }
        Ok((S_OK, 2))
    } else {
        if out != 0 {
            m.memory_write_u32(out, 0)?;
        }
        Ok((E_NOINTERFACE, 2))
    }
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
    match kind {
        "IDirectDraw7" => dispatch_ddraw7(m, index, this, args),
        "IDirectDrawSurface7" => dispatch_surface7(m, index, this, args),
        _ => Ok((E_NOTIMPL, 0)),
    }
}

fn dispatch_ddraw7(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        // CreateClipper(dwFlags, ppClipper, pUnkOuter) -> objeto mínimo.
        4 => {
            let out = args[1];
            if out == 0 {
                return Ok((E_POINTER, 3));
            }
            let obj = m.create_com_object("IDirectDrawClipper", IDIRECTDRAWCLIPPER, vec![0; 4])?;
            m.memory_write_u32(out, obj)?;
            Ok((DD_OK, 3))
        }
        // CreatePalette(dwFlags, lpDDColorKey?, ppPalette, pUnkOuter): assinatura
        // real (flags, GUID*, ppPalette, pUnk) = 4 args.
        5 => {
            let out = args[2];
            if out == 0 {
                return Ok((E_POINTER, 4));
            }
            let obj = m.create_com_object("IDirectDrawPalette", IDIRECTDRAWPALETTE, vec![0; 4])?;
            m.memory_write_u32(out, obj)?;
            Ok((DD_OK, 4))
        }
        // CreateSurface(lpDesc, ppSurface, pUnkOuter)
        6 => {
            let out = args[1];
            if out == 0 {
                return Ok((E_POINTER, 3));
            }
            let surf = create_surface(m, args[0], this)?;
            m.memory_write_u32(out, surf)?;
            Ok((DD_OK, 3))
        }
        // DuplicateSurface(lpSurface, ppSurface)
        7 => {
            let src = args[0];
            let out = args[1];
            if out == 0 {
                return Ok((E_POINTER, 2));
            }
            let (w, h) = (m.com_data(src, 1), m.com_data(src, 2));
            let surf = m.create_com_object(
                "IDirectDrawSurface7",
                IDIRECTDRAWSURFACE7,
                vec![this, w, h, 0, 0, 0, 0, 0],
            )?;
            m.memory_write_u32(out, surf)?;
            Ok((DD_OK, 2))
        }
        // GetCaps(lpDDCaps, lpDDHELCaps): zera os dois DDCAPS (108 bytes
        // cada) e carimba dwSize — caps "vazios" são o que o stub promete.
        11 => {
            for &ptr in &[args[0], args[1]] {
                if ptr != 0 {
                    let _ = m.memory_write_buf(ptr, &[0u8; 108]);
                    let _ = m.memory_write_u32(ptr, 108);
                }
            }
            Ok((DD_OK, 2))
        }
        // GetGDISurface(ppSurface): superfície primária mínima.
        14 => {
            let out = args[0];
            if out == 0 {
                return Ok((E_POINTER, 1));
            }
            let surf = create_surface(m, 0, this)?;
            m.memory_write_u32(out, surf)?;
            Ok((DD_OK, 1))
        }
        // GetMonitorFrequency(lpdwFrequency): 60 Hz fictício.
        15 => {
            if args[0] != 0 {
                m.memory_write_u32(args[0], 60)?;
            }
            Ok((DD_OK, 1))
        }
        // GetScanLine(lpdwScanLine): linha 0 (sempre no blank).
        16 => {
            if args[0] != 0 {
                m.memory_write_u32(args[0], 0)?;
            }
            Ok((DD_OK, 1))
        }
        // GetSurfaceFromDC(hdc, ppSurface)
        17 => {
            let out = args[1];
            if out == 0 {
                return Ok((E_POINTER, 2));
            }
            let surf = create_surface(m, 0, this)?;
            m.memory_write_u32(out, surf)?;
            Ok((DD_OK, 2))
        }
        // GetVerticalBlankStatus(lpbIsInVB)
        18 => {
            if args[0] != 0 {
                m.memory_write_u32(args[0], 0)?;
            }
            Ok((DD_OK, 1))
        }
        // SetCooperativeLevel(hwnd, dwFlags)
        21 => {
            m.com_set_data(this, 0, args[0]);
            m.com_set_data(this, 1, args[1]);
            Ok((DD_OK, 2))
        }
        // SetDisplayMode(width, height, bpp, refresh, flags)
        22 => {
            m.com_set_data(this, 2, args[0]);
            m.com_set_data(this, 3, args[1]);
            m.com_set_data(this, 4, args[2]);
            Ok((DD_OK, 5))
        }
        // Slots restantes com assinatura conhecida: E_NOTIMPL com a
        // contagem certa para não desbalancear a pilha do chamador.
        3 => Ok((E_NOTIMPL, 0)),             // Compact()
        8 => Ok((E_NOTIMPL, 4)),             // EnumDisplayModes(flags, desc, ctx, cb)
        9 => Ok((E_NOTIMPL, 4)),             // EnumSurfaces(flags, desc, ctx, cb)
        10 => Ok((E_NOTIMPL, 0)),            // FlipToGDI()
        12 => Ok((E_NOTIMPL, 1)),            // GetDisplayMode(desc)
        13 => Ok((E_NOTIMPL, 2)),            // GetFourCCCodes(count, codes)
        19 => Ok((E_NOTIMPL, 1)),            // Initialize(guid)
        20 => Ok((DD_OK, 0)),                // RestoreAllSurfaces() — nada a restaurar
        23 => Ok((DD_OK, 0)),                // WaitForVerticalBlank() — retorno imediato
        _ => Ok((E_NOTIMPL, 0)),
    }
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
