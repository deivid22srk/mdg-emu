//! Dispatch dos métodos COM do Direct3D 8 (M6).
//!
//! O `Direct3DCreate8` (em `emu-d3d8`) cria o `IDirect3D8`; cada método COM é
//! resolvido aqui. O `this` e os argumentos vêm da pilha (ABI real do D3D8:
//! `__stdcall`, com `this` como primeiro argumento) — a detecção fica em
//! `Machine::call_com`, que também trata o caso `__thiscall` dos PEs de teste.
//!
//! Nesta fase o objetivo é **passar o boot do jogo**: reportar um adaptador,
//! um dispositivo HAL, criar o device, `Clear`/`BeginScene`/`EndScene`/`Present`
//! e os estados mais comuns. O pipeline fixo de verdade é o M7.

use emu_api::gpu::{BufferDesc, BufferUsage, GpuCommand, GpuResource, Primitive};
use emu_api::memory::GuestMemory;
use emu_api::{Address, EmuError, EmuResult};

use crate::{HleContext, Machine};

/// Aloca o buffer de guest que guarda o conteúdo real de um vertex/index buffer.
///
/// Devolve `(endereço_no_guest, id_do_recurso_GPU, tem_GPU)`:
/// - `endereço_no_guest` é para onde `Lock` aponta e onde o jogo escreve;
/// - `id_do_recurso_GPU` é o `GpuResource` criado no backend (0 se não houver);
/// - `tem_GPU` indica se o id é válido (para não emitir `Draw` sem recurso).
///
/// Segue o mesmo padrão do buffer de `LockRect`: aloca no heap do guest via
/// [`Machine::guest_alloc`], que já mapeia a região como leitura/escrita.
fn alloc_resource_buffer(
    m: &mut Machine,
    len: u32,
    usage: BufferUsage,
) -> (Address, u32, bool) {
    let size = len.max(4);
    let addr = m.guest_alloc(size, 16);
    let gpu = m
        .gpu
        .as_mut()
        .and_then(|g| {
            g.create_buffer(BufferDesc {
                size: size as u64,
                usage,
                dynamic: false,
            })
            .ok()
        })
        .map(|r| r.0);
    match gpu {
        Some(id) => (addr, id, true),
        None => (addr, 0, false),
    }
}

/// Traduz o `D3DPRIMITIVETYPE` (1..=6) para [`Primitive`].
fn primitive_from_d3d(value: u32) -> Option<Primitive> {
    match value {
        1 => Some(Primitive::PointList),
        2 => Some(Primitive::LineList),
        3 => Some(Primitive::LineStrip),
        4 => Some(Primitive::TriangleList),
        5 => Some(Primitive::TriangleStrip),
        6 => Some(Primitive::TriangleFan),
        _ => None,
    }
}

/// Número de vértices cobertos por `prim_count` primitivas deste tipo.
///
/// `DrawPrimitive` recebe `PrimitiveCount` (não a contagem de vértices), então
/// para um `GpuCommand::Draw` precisamos converter (como o D3D8 define).
fn vertex_count_for(primitive: Primitive, prim_count: u32) -> u32 {
    match primitive {
        Primitive::PointList => prim_count,
        Primitive::LineList => prim_count.saturating_mul(2),
        Primitive::LineStrip => prim_count.saturating_add(1),
        Primitive::TriangleList => prim_count.saturating_mul(3),
        Primitive::TriangleStrip | Primitive::TriangleFan => prim_count.saturating_add(2),
    }
}

/// Dispatcher de um método COM D3D8.
///
/// Devolve `(valor_em_eax, número_de_argumentos_explícitos)`, **sem contar o
/// `this`**. É a contagem que o `call_com` usa para limpar a pilha (a ABI real
/// do D3D8 empilha o `this` como primeiro argumento).
pub fn dispatch(
    m: &mut Machine,
    kind: &str,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match kind {
        "IDirect3D8" => idirect3d8(m, index, this, args),
        "IDirect3DDevice8" => device8(m, index, this, args),
        "IDirect3DSurface8" => surface8(m, index, this, args),
        "IDirect3DTexture8" => texture8(m, index, this, args),
        "IDirect3DSwapChain8" => swap_chain8(m, index, this, args),
        "IDirect3DCubeTexture8" => cube_texture8(m, index, this, args),
        // O layout da volume texture é idêntico ao da textura 2D em todos
        // os slots (só mudam os nomes dos métodos 12–15); o handler da
        // textura 2D já limpa a pilha com as contagens certas.
        "IDirect3DVolumeTexture8" => texture8(m, index, this, args),
        // Vertex/index buffers compartilham a mesma vtable (10 slots: IUnknown
        // + GetDevice/Set/Get/FreePrivateData/GetType + Lock/Unlock).
        "IDirect3DVertexBuffer8" => resource_buffer8(m, "vertex", index, this, args),
        "IDirect3DIndexBuffer8" => resource_buffer8(m, "index", index, this, args),
        "IDirectSound8" => idirect_sound8(m, index, this, args),
        "IDirectSoundBuffer8" => idirect_sound_buffer8(m, index, this, args),
        "IDirectSoundNotify8" => idirect_sound_notify8(m, index, this, args),
        "IDirectSound3DBuffer8" => idirect_sound_3d_buffer8(m, index, this, args),
        "IDirectSound3DListener8" => idirect_sound_3d_listener8(m, index, this, args),
        "IKsPropertySet" => iks_property_set(m, index, this, args),
        "EAXPropertySet" => eax_property_set(m, index, this, args),
        "IDirectInput8" => idirect_input8(m, index, this, args),
        "IDirectInputDevice8" => idirect_input_device8(m, index, this, args),
        _ => Ok((0, 0)),
    }
}

/// `EAXPropertySet`: objeto de efeitos 3D do DirectSound (no-op; áudio mudo).
///
/// As contagens de argumentos importam: o engine chama índices além dos 6 do
/// `IKsPropertySet`; se a limpeza da pilha estiver errada, o fluxo salta para
/// lixo. Índice 8 recebe 2 args, índice 9 recebe 3 (conforme os `push` antes de
/// `0x56d186` e `0x56d1ac`).
fn eax_property_set(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args),
        1 => Ok((this, 0)),
        2 => Ok((0, 0)),
        3 => {
            // Set(guidPropSet, dwPropID, pInstanceData, cbInstanceData, pPropData, cbPropData)
            Ok((0, 6))
        }
        4 => {
            // Get(...) com pcbReturned
            let out = args[6];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
            }
            Ok((0x8000_4004, 7)) // E_NOTIMPL
        }
        5 => {
            let out = args[2];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
            }
            Ok((0, 3))
        }
        // Índice 8: 2 args.
        8 => Ok((0, 2)),
        // Índice 9: 4 args (o engine limpa o `this` sozinho via `popl %edi`;
        // o valor extra acerta o alinhamento).
        9 => Ok((0, 4)),
        // Demais: sem argumentos conhecidos.
        _ => Ok((0, 0)),
    }
}

/// `IDirectInput8`: cria dispositivos no-op (a entrada vem da plataforma).
fn idirect_input8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args),
        1 => Ok((this, 0)),
        2 => Ok((0, 0)),
        // CreateDevice(rguid, ppDevice, pUnkOuter)
        3 => {
            let out = args[1];
            let dev = m.create_com_object(
                "IDirectInputDevice8",
                crate::IDIRECTINPUTDEVICE8,
                vec![0; 4],
            )?;
            if out != 0 {
                m.memory_write_u32(out, dev)?;
            }
            Ok((0, 3))
        }
        // EnumDevices(dwDevType, callback, pvRef, dwFlags)
        4 => {
            // Sem dispositivos enumerados; devolve sucesso.
            Ok((0, 4))
        }
        // GetDeviceStatus(rguidInstance)
        5 => Ok((0x8007_0000, 1)), // DIERR_NOTFOUND
        // RunControlPanel / Initialize
        6 | 7 => Ok((0, 2)),
        // FindDevice
        8 => Ok((0x8007_0000, 2)), // DIERR_NOTFOUND
        // EnumDevicesBySemantics
        9 => Ok((0, 4)),
        // ConfigureDevices
        10 => Ok((0, 4)),
        _ => Ok((0, 0)),
    }
}

/// `IDirectInputDevice8`: dispositivo no-op.
fn idirect_input_device8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args),
        1 => Ok((this, 0)),
        2 => Ok((0, 0)),
        // GetCapabilities(pCaps)
        3 => {
            let out = args[0];
            if out != 0 {
                let _ = m.memory_write_buf(out, &[0u8; 44]);
            }
            Ok((0, 1))
        }
        // EnumObjects
        4 => Ok((0, 4)),
        // GetProperty(, , pPropData, , )
        5 => Ok((0, 4)),
        // SetProperty
        6 => Ok((0, 5)),
        // Acquire / Unacquire
        7 | 8 => Ok((0, 0)),
        // GetDeviceState(cbData, pvData): zera o estado (nenhum botão).
        9 => {
            let size = args[0];
            let out = args[1];
            if out != 0 && size > 0 && size < 1024 {
                let zeros = vec![0u8; size as usize];
                let _ = m.memory_write_buf(out, &zeros);
            }
            Ok((0, 2))
        }
        // GetDeviceData
        10 => Ok((0, 4)),
        // SetDataFormat(lpdiDataFormat) — 1 arg.
        11 => Ok((0, 1)),
        // SetEventNotification(hEvent) — 1 arg.
        12 => Ok((0, 1)),
        // SetCooperativeLevel(hwnd, dwFlags) — 2 args.
        13 => Ok((0, 2)),
        // GetObjectInfo / GetDeviceInfo
        14 | 15 => Ok((0x8007_0001, 4)), // DIERR_OBJECTNOTFOUND
        16 | 17 => Ok((0, 2)),
        // CreateEffect(rguid, pEffect, ppEffect, pUnkOuter) — 4 args.
        18 => Ok((0x8000_4005, 4)), // E_NOTIMPL
        // EnumEffects(callback, pvRef, dwEffType) — 3 args.
        19 => Ok((0, 3)),
        // GetEffectInfo(pdei, rguid) — 2 args.
        20 => Ok((0x8007_0001, 2)), // DIERR_OBJECTNOTFOUND
        // GetForceFeedbackState(pdwOut) — 1 arg.
        21 => {
            let out = args[0];
            if out != 0 {
                let _ = m.memory_write_u32(out, 0);
            }
            Ok((0, 1))
        }
        // SendForceFeedbackCommand(dwFlags) — 1 arg.
        22 => Ok((0, 1)),
        // EnumCreatedEffectObjects(callback, pvRef, fl) — 3 args.
        23 => Ok((0, 3)),
        // Escape(pesc) — 1 arg.
        24 => Ok((0, 1)),
        // Poll() — **sem argumentos**. Tratar como 4 desloca a pilha do guest
        // (`this` empilhado em `0x51b4c6`); no Madagascar isso corrompia o frame
        // e causava o write em `0x129cc` (`0x51b5ad`).
        25 => Ok((0, 0)),
        // SendDeviceData(cbObjectData, rgdod, pdwInOut, fl) — 4 args.
        26 => Ok((0, 4)),
        // Demais
        _ => Ok((0, 0)),
    }
}

/// `IKsPropertySet`: `Set`/`Get` devolvem `E_NOTIMPL`; `QuerySupport` = 0.
fn iks_property_set(
    m: &mut Machine,
    index: usize,
    this: Address,
    _args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, _args),
        1 => Ok((this, 0)),
        2 => Ok((0, 0)),
        // Set(guidPropSet, dwPropID, pInstanceData, cbInstanceData, pPropData, cbPropData)
        3 => Ok((0x8000_4004, 6)), // E_NOTIMPL
        // Get(guidPropSet, dwPropID, pInstanceData, cbInstanceData, pPropData, cbPropData, pcbReturned)
        4 => Ok((0x8000_4004, 7)), // E_NOTIMPL
        // QuerySupport(guidPropSet, dwPropID, pSupport) -> 0 (nada suportado)
        5 => {
            let out = _args[2];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
            }
            Ok((0, 3))
        }
        _ => Ok((0, 0)),
    }
}

/// `IDirectSound3DListener8`: setters/getters 3D (no-op).
fn idirect_sound_3d_listener8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args),
        1 => Ok((this, 0)),
        2 => Ok((0, 0)),
        // GetAllParameters(pParams)
        3 => {
            let out = args[0];
            if out != 0 {
                let zeros = vec![0u8; 64];
                let _ = m.memory_write_buf(out, &zeros);
            }
            Ok((0, 1))
        }
        // Get* (pValue / pVector)
        4..=9 => {
            let out = args[0];
            if out != 0 {
                let zeros = vec![0u8; 12];
                let _ = m.memory_write_buf(out, &zeros);
            }
            Ok((0, 1))
        }
        // SetAllParameters(pcDs3dListener)
        10 => Ok((0, 1)),
        // SetDistanceFactor(fValue, dwApply)
        11 => Ok((0, 2)),
        // SetDopplerFactor(fValue, dwApply)
        12 => Ok((0, 2)),
        // SetOrientation(fXFront, fYFront, fZFront, fXTop, fYTop, fZTop, dwApply)
        13 => Ok((0, 7)),
        // SetPosition(fX, fY, fZ, dwApply)
        14 => Ok((0, 4)),
        // SetRolloffFactor(fValue, dwApply)
        15 => Ok((0, 2)),
        // SetVelocity(fX, fY, fZ, dwApply)
        16 => Ok((0, 4)),
        // CommitDeferredSettings
        17 => Ok((0, 0)),
        _ => Ok((0, 0)),
    }
}

/// `IDirectSoundNotify8`: só `IUnknown` e `SetNotificationPositions` (no-op).
fn idirect_sound_notify8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args),
        1 => Ok((this, 0)),
        2 => Ok((0, 0)),
        // SetNotificationPositions(dwPositionNotifies, pcPositionNotifies)
        3 => Ok((0, 2)),
        _ => Ok((0, 0)),
    }
}

/// `IDirectSound3DBuffer8`: setters/getters 3D (no-op; áudio mudo).
fn idirect_sound_3d_buffer8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args),
        1 => Ok((this, 0)),
        2 => Ok((0, 0)),
        // GetAllParameters(pParams)
        3 => {
            let out = args[0];
            if out != 0 {
                let zeros = vec![0u8; 64];
                let _ = m.memory_write_buf(out, &zeros);
            }
            Ok((0, 1))
        }
        // Get* (pValue): ConeOutsideVolume/Position(3 floats)/Velocity(3) etc.
        4 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
            }
            Ok((0, 1))
        }
        // GetConeOrientation/GetPosition/GetVelocity(pVector): 3 floats
        5..=11 => {
            let out = args[0];
            if out != 0 {
                let zeros = vec![0u8; 12];
                let _ = m.memory_write_buf(out, &zeros);
            }
            Ok((0, 1))
        }
        // SetAllParameters(pParams)
        12 => Ok((0, 1)),
        // SetConeOutsideVolume(lValue)
        13 => Ok((0, 1)),
        // SetConeOrientation(pVector)
        14 => Ok((0, 1)),
        // SetConeAngles(dwInside, dwOutside)
        15 => Ok((0, 2)),
        // SetMaxDistance / SetMinDistance(fValue)
        16 | 17 => Ok((0, 1)),
        // SetMode(dwMode)
        18 => Ok((0, 1)),
        // SetPosition / SetVelocity(pVector)
        19 | 20 => Ok((0, 1)),
        _ => Ok((0, 0)),
    }
}

/// `IUnknown::QueryInterface(riid, ppvObject)`.
///
/// O engine pede várias interfaces (3D buffer, `IKsPropertySet`, etc.). Se
/// devolvêssemos sempre o mesmo objeto, o engine chamaria métodos com contagem
/// de argumentos diferente e **desbalancearia a pilha**. Então só aceitamos
/// `IID_IUnknown` e a interface "primária" do objeto; o resto vira
/// `E_NOINTERFACE`.
fn query_interface(m: &mut Machine, this: Address, args: &[u32; 8]) -> EmuResult<(u32, u32)> {
    let riid = args[0];
    let out = args[1];
    // Lê o GUID (16 bytes) pedido.
    let mut guid = [0u8; 16];
    if riid != 0 {
        let _ = m.mem.read(riid, &mut guid);
    }
    // IID_IUnknown = {00000000-0000-0000-C000-000000000046}.
    const IID_IUNKNOWN: [u8; 16] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x46,
    ];
    let kind = m.com_kind(this).unwrap_or_default();
    // IIDs extras (nomes corretos conforme d3d8/dsound headers).
    // IDirectSound3DBuffer = {279AFA86-4981-11CE-A521-0020AF0BE560}
    const IID_DS3DBUFFER: [u8; 16] = [
        0x86, 0xFA, 0x9A, 0x27, 0x81, 0x49, 0xCE, 0x11, 0xA5, 0x21, 0x00, 0x20, 0xAF, 0x0B, 0xE5,
        0x60,
    ];
    // IKsPropertySet = {31EFAC30-515C-11D0-A9AA-00AA0061BE93}
    const IID_IKSPROPERTYSET: [u8; 16] = [
        0x30, 0xAC, 0xEF, 0x31, 0x5C, 0x51, 0xD0, 0x11, 0xA9, 0xAA, 0x00, 0xAA, 0x00, 0x61, 0xBE,
        0x93,
    ];
    // IDirectSound3DListener = {279AFA84-4981-11CE-A521-0020AF0BE560}
    const IID_DS3DLISTENER: [u8; 16] = [
        0x84, 0xFA, 0x9A, 0x27, 0x81, 0x49, 0xCE, 0x11, 0xA5, 0x21, 0x00, 0x20, 0xAF, 0x0B, 0xE5,
        0x60,
    ];
    // IID do objeto EAX DirectSound = {651B9AD0-0FC7-4AA9-9538-D89931010741}
    const IID_EAX: [u8; 16] = [
        0xD0, 0x9A, 0x1B, 0x65, 0xC7, 0x0F, 0xA9, 0x4A, 0x95, 0x38, 0xD8, 0x99, 0x31, 0x01, 0x07,
        0x41,
    ];
    // Interfaces extras: devolvemos um objeto próprio com a vtable certa (a
    // contagem de métodos importa: o engine chama índices específicos).
    //
    // O engine (em `0x56cf90`) faz `QueryInterface` no buffer para
    // `IDirectSound3DListener` (279AFA84) e, em seguida, nesse objeto para
    // `IKsPropertySet` (31EFAC30). Se **qualquer** QI falhar, a criação do
    // recurso falha e o jogo crasha. Então aceitamos essas interfaces.
    let extra: Option<(&'static str, &'static [&'static str])> = {
        let ds_object = matches!(
            kind.as_str(),
            "IDirectSound8"
                | "IDirectSoundBuffer8"
                | "IDirectSound3DBuffer8"
                | "IDirectSound3DListener8"
        );
        if ds_object && guid == IID_IKSPROPERTYSET {
            Some(("IKsPropertySet", crate::IKSPROPERTYSET))
        } else if kind == "IDirectSoundBuffer8" && guid == IID_DS3DBUFFER {
            Some(("IDirectSound3DBuffer8", crate::IDIRECTSOUND3DBUFFER8))
        } else if (kind == "IDirectSoundBuffer8" || kind == "IDirectSound8")
            && guid == IID_DS3DLISTENER
        {
            Some(("IDirectSound3DListener8", crate::IDIRECTSOUND3DLISTENER8))
        } else {
            None
        }
    };
    if let Some((k, methods)) = extra {
        let obj = m.create_com_object(k, methods, vec![0; 4])?;
        if out != 0 {
            m.memory_write_u32(out, obj)?;
        }
        return Ok((0, 2));
    }
    if m.hle_trace || m.trace {
        eprintln!(
            "         QI kind={kind} riid={guid:02x?} accepted={}",
            guid == IID_IUNKNOWN
        );
    }
    // IIDs primárias que implementamos (bytes little-endian).
    let primary: Option<[u8; 16]> = match kind.as_str() {
        "IDirectSound8" => Some([
            0x93, 0x7E, 0x0A, 0xC5, 0x95, 0xF3, 0x34, 0x48, 0x9E, 0xF6, 0x7F, 0xA9, 0x9D, 0xE5,
            0x09, 0x66,
        ]),
        "IDirectSoundBuffer8" => Some([
            0x49, 0xA4, 0x25, 0x68, 0x24, 0x75, 0x82, 0x4D, 0x92, 0x00, 0x50, 0xDC, 0x1E, 0x6A,
            0xA8, 0xB1,
        ]),
        // O objeto de efeitos EAX responde ao próprio IID dele e ao
        // `IKsPropertySet` (que é a vtable que usamos).
        "EAXPropertySet" => {
            if guid == IID_EAX || guid == IID_IKSPROPERTYSET {
                Some(guid)
            } else {
                None
            }
        }
        _ => None,
    };
    let accept = guid == IID_IUNKNOWN || primary.is_some_and(|p| p == guid) || riid == 0;
    if accept {
        if out != 0 {
            m.memory_write_u32(out, this)?;
        }
        Ok((0, 2)) // S_OK
    } else {
        if out != 0 {
            m.memory_write_u32(out, 0)?;
        }
        Ok((0x8000_4002, 2)) // E_NOINTERFACE
    }
}

/// `IDirectSound8`: só o suficiente para o engine (o áudio ainda é mudo).
fn idirect_sound8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args), // QueryInterface(riid, ppv)
        1 => Ok((this, 0)),                  // AddRef
        2 => Ok((0, 0)),                     // Release
        // CreateSoundBuffer(pDesc, ppBuffer, pUnkOuter)
        3 => {
            let out = args[1];
            let buf = m.create_com_object(
                "IDirectSoundBuffer8",
                crate::IDIRECTSOUNDBUFFER8,
                vec![0; 4],
            )?;
            if out != 0 {
                m.memory_write_u32(out, buf)?;
            }
            Ok((0, 3))
        }
        // GetCaps(pCaps)
        4 => {
            let out = args[0];
            if out != 0 {
                let zeros = vec![0u8; 96];
                let _ = m.memory_write_buf(out, &zeros);
            }
            Ok((0, 1))
        }
        // DuplicateSoundBuffer(pOriginal, ppDuplicate)
        5 => {
            let out = args[1];
            let buf = m.create_com_object(
                "IDirectSoundBuffer8",
                crate::IDIRECTSOUNDBUFFER8,
                vec![0; 4],
            )?;
            if out != 0 {
                m.memory_write_u32(out, buf)?;
            }
            Ok((0, 2))
        }
        // SetCooperativeLevel(hwnd, level)
        6 => Ok((0, 2)),
        7 => Ok((0, 0)), // Compact
        // GetSpeakerConfig(pConfig)
        8 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
            }
            Ok((0, 1))
        }
        9 => Ok((0, 1)),  // SetSpeakerConfig
        10 => Ok((0, 1)), // Initialize
        11 => Ok((0, 1)), // VerifyCertification
        _ => Ok((0, 0)),
    }
}

/// `IDirectSoundBuffer8`: buffer de áudio mudo (só responde ao engine).
fn idirect_sound_buffer8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args),
        1 => Ok((this, 0)),
        2 => Ok((0, 0)),
        // GetCaps(pCaps)
        3 => {
            let out = args[0];
            if out != 0 {
                let zeros = vec![0u8; 20];
                let _ = m.memory_write_buf(out, &zeros);
            }
            Ok((0, 1))
        }
        // GetCurrentPosition(pPlay, pWrite)
        4 => {
            let p = args[0];
            let w = args[1];
            // Posição de reprodução fixa em 0: o engine usa esse valor para
            // saber quanto do buffer já tocou. Avançar a posição faz o
            // decodificador de áudio do jogo escrever num buffer de destino que
            // ainda não é criado corretamente (fault em address ~0x3c00), então
            // mantemos 0 (áudio mudo) até implementar o buffer de reprodução.
            if p != 0 {
                m.memory_write_u32(p, 0)?;
            }
            if w != 0 {
                m.memory_write_u32(w, 0)?;
            }
            Ok((0, 2))
        }
        // GetFormat(pFormat, size, pSizeWritten)
        5 => {
            let out = args[0];
            if out != 0 {
                let zeros = vec![0u8; 18];
                let _ = m.memory_write_buf(out, &zeros);
            }
            Ok((0, 3))
        }
        // GetVolume / GetPan / GetFrequency (pValue)
        6..=8 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
            }
            Ok((0, 1))
        }
        // GetStatus(pStatus)
        9 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
            }
            Ok((0, 1))
        }
        10 => Ok((0, 3)), // Initialize
        // Lock(dwOffset, dwBytes, pp1, pdw1, pp2, pdw2, flags)
        11 => {
            let flags = args[6];
            let p1 = args[2];
            let s1 = args[3];
            let p2 = args[4];
            let s2 = args[5];
            let want = args[1];
            // Buffer de áudio **reutilizável**: antes cada `Lock` alocava 4 KiB
            // novos no heap do guest; com áudio ativo isso esgotava o heap
            // (`sem memória para objeto COM`). Mantemos um buffer único, grande
            // o bastante para o bloco pedido, e o devolvemos sempre.
            let need = want.max(0x40);
            if m.d3d8_audio_capacity < need {
                let block = m.guest_alloc(need, 16);
                if block == 0 {
                    return Err(EmuError::Internal(
                        "sem memória para o buffer de áudio".into(),
                    ));
                }
                m.d3d8_audio_buffer = block;
                m.d3d8_audio_capacity = need;
            }
            let block = m.d3d8_audio_buffer;
            if p1 != 0 {
                m.memory_write_u32(p1, block)?;
            }
            if s1 != 0 {
                m.memory_write_u32(s1, want)?;
            }
            if p2 != 0 {
                m.memory_write_u32(p2, 0)?;
            }
            if s2 != 0 {
                m.memory_write_u32(s2, 0)?;
            }
            let _ = flags;
            Ok((0, 7))
        }
        // Play(dwReserved1, dwPriority, dwFlags)
        12 => Ok((0, 3)),
        // SetCurrentPosition(dwNewPosition)
        13 => Ok((0, 1)),
        // SetFormat(pcfxFormat)
        14 => Ok((0, 1)),
        // SetVolume(lVolume)
        15 => Ok((0, 1)),
        // SetPan(lPan)
        16 => Ok((0, 1)),
        // SetFrequency(dwFrequency)
        17 => Ok((0, 1)),
        // Stop
        18 => Ok((0, 0)),
        // Unlock(pvAudioPtr1, dwAudioBytes1, pvAudioPtr2, dwAudioBytes2)
        19 => Ok((0, 4)),
        // Restore
        20 => Ok((0, 0)),
        _ => Ok((0, 0)),
    }
}

fn idirect3d8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        // IUnknown
        0 => query_interface(m, this, args), // QueryInterface(riid, ppv)
        1 => Ok((this, 0)),                  // AddRef
        2 => Ok((0, 0)),                     // Release
        // RegisterSoftwareDevice(pInit)
        3 => Ok((0, 1)),
        // GetAdapterCount -> 1
        4 => Ok((1, 0)),
        // GetAdapterIdentifier(adapter, flags, *out)
        5 => {
            let out = args[2];
            if out != 0 {
                // D3DADAPTER_IDENTIFIER8: Description[512] + Driver/Version...
                let desc = b"mdg-emu Display";
                m.memory_write_buf(out.wrapping_add(4), desc)?;
            }
            Ok((0, 3)) // S_OK
        }
        // GetAdapterModeCount(adapter) -> 1 modo
        6 => Ok((1, 1)),
        // EnumAdapterModes(adapter, mode, *out)
        7 => {
            let out = args[2];
            if out != 0 {
                let (w, h) = m.display_size();
                m.memory_write_u32(out, w)?; // Width
                m.memory_write_u32(out + 4, h)?; // Height
                m.memory_write_u32(out + 8, 60)?; // RefreshRate
                m.memory_write_u32(out + 12, 22)?; // D3DFMT_X8R8G8B8
            }
            Ok((0, 3))
        }
        // GetAdapterDisplayMode(adapter, *out)
        8 => {
            let out = args[1];
            if out != 0 {
                let (w, h) = m.display_size();
                m.memory_write_u32(out, w)?;
                m.memory_write_u32(out + 4, h)?;
                m.memory_write_u32(out + 8, 60)?;
                m.memory_write_u32(out + 12, 22)?;
            }
            Ok((0, 2))
        }
        // CheckDeviceType(adapter, type, adapterfmt, backbufferfmt, windowed)
        9 => Ok((0, 5)),
        // CheckDeviceFormat(adapter, type, adapterfmt, usage, rtype, rfmt)
        10 => Ok((0, 6)),
        // CheckDeviceMultiSampleType(adapter, type, fmt, windowed, mstype)
        11 => Ok((0, 5)),
        // CheckDepthStencilMatch(adapter, type, adapterfmt, rtf, dsf)
        12 => Ok((0, 5)),
        // GetDeviceCaps(adapter, type, *caps)
        13 => {
            let caps = args[2];
            if caps != 0 {
                let zeros = vec![0u8; 256];
                let _ = m.memory_write_buf(caps, &zeros);
                // D3DCAPS8: DeviceType (0x00), AdapterOrdinal (0x04), Caps (0x08).
                // D3DDEVTYPE_HAL = 1.
                m.memory_write_u32(caps, 1)?;
                // Caps2 (0x0c): o engine só adiciona o modo janela (índice 0,
                // sem troca de modo) se o dispositivo puder renderizar em
                // janela — D3DCAPS2_CANRENDERWINDOWED (0x0008_0000).
                m.memory_write_u32(caps + 0x0c, 0x0008_0000)?;
                // MaxTextureWidth/Height (0x58/0x5c no D3DCAPS8).
                m.memory_write_u32(caps + 0x58, 4096)?;
                m.memory_write_u32(caps + 0x5c, 4096)?;
            }
            Ok((0, 3))
        }
        // GetAdapterMonitor(adapter) -> 1
        14 => Ok((1, 1)),
        // CreateDevice(adapter, type, hwnd, flags, *params, **device)
        15 => {
            let out = args[5];
            let device =
                m.create_com_object("IDirect3DDevice8", emu_d3d8::IDIRECT3DDEVICE8, vec![0; 16])?;
            if out != 0 {
                m.memory_write_u32(out, device)?;
            }
            Ok((0, 6))
        }
        _ => Ok((0, 0)),
    }
}

/// Apresenta o quadro atual (o mesmo caminho do `IDirect3DDevice8::Present`).
///
/// Usado tanto pelo `Present` do device (índice 15) quanto pelo `Present` da
/// swap chain (`IDirect3DSwapChain8`, índice 3): quando o jogo tem um renderer
/// (swap chain), o frame handler chama `swapchain->Present` em vez de
/// `dev->Present`, e o contador de frames/presents tem que andar do mesmo jeito.
fn do_present(m: &mut Machine) {
    m.present_pending = true;
    m.frames += 1;
    m.counters.present += 1;
    if let Some(gpu) = m.gpu.as_mut() {
        let _ = gpu.submit(emu_api::gpu::GpuCommand::Present);
    }
}

fn device8(m: &mut Machine, index: usize, this: Address, args: &[u32; 8]) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args), // QueryInterface
        1 => Ok((this, 0)),                  // AddRef
        2 => Ok((0, 0)),                     // Release
        // TestCooperativeLevel
        3 => Ok((0, 0)),
        // GetAvailableTextureMem -> 64 MB livres
        4 => Ok((64 * 1024 * 1024, 0)),
        // ResourceManagerDiscardBytes(bytes)
        5 => Ok((0, 1)),
        // GetDirect3D(**ppD3D): devolve o IDirect3D8 (guardado em data[0])
        6 => {
            let d3d = m.com_data(this, 0);
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, d3d)?;
            }
            Ok((0, 1))
        }
        // GetDeviceCaps(*caps)
        7 => {
            let caps = args[0];
            if caps != 0 {
                let zeros = vec![0u8; 256];
                let _ = m.memory_write_buf(caps, &zeros);
                m.memory_write_u32(caps, 1)?;
                // Mesmos Caps2/MaxTexture usados no IDirect3D8::GetDeviceCaps.
                m.memory_write_u32(caps + 0x0c, 0x0008_0000)?;
                m.memory_write_u32(caps + 0x58, 4096)?;
                m.memory_write_u32(caps + 0x5c, 4096)?;
            }
            Ok((0, 1))
        }
        // GetDisplayMode(*mode)
        8 => {
            let out = args[0];
            if out != 0 {
                let (w, h) = m.display_size();
                m.memory_write_u32(out, w)?;
                m.memory_write_u32(out + 4, h)?;
                m.memory_write_u32(out + 8, 60)?;
                m.memory_write_u32(out + 12, 22)?;
            }
            Ok((0, 1))
        }
        // GetCreationParameters(pParameters)
        9 => Ok((0, 1)),
        // SetCursorProperties(XHotSpot, YHotSpot, pCursorBitmap)
        10 => Ok((0, 3)),
        // SetCursorPosition(X, Y, Flags)
        11 => Ok((0, 3)),
        // ShowCursor(bShow)
        12 => Ok((0, 1)),
        // CreateAdditionalSwapChain(pParams, ppSwapChain)
        13 => {
            let out = args[1];
            let chain = m.create_com_object(
                "IDirect3DSwapChain8",
                emu_d3d8::IDIRECT3DSWAPCHAIN8,
                vec![this, 0, 0, 0],
            )?;
            if out != 0 {
                m.memory_write_u32(out, chain)?;
            }
            Ok((0, 2))
        }
        // Reset(pParams)
        14 => Ok((0, 1)),
        // Present(src, dst, hwnd): apresenta o quadro atual.
        15 => {
            do_present(m);
            Ok((0, 3))
        }
        // GetBackBuffer(backbuffer, type, **surface)
        16 => {
            let out = args[2];
            let surf =
                m.create_com_object("IDirect3DSurface8", emu_d3d8::IDIRECT3DSURFACE8, vec![0; 4])?;
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 3))
        }
        // GetRasterStatus(pRasterStatus)
        17 => Ok((0, 1)),
        // SetGammaRamp(flags, pRamp)
        18 => Ok((0, 2)),
        // GetGammaRamp(pRamp)
        19 => Ok((0, 1)),
        // CreateTexture(w, h, levels, usage, format, pool, **tex)
        20 => {
            let out = args[6];
            let tex =
                m.create_com_object("IDirect3DTexture8", emu_d3d8::IDIRECT3DTEXTURE8, vec![0; 8])?;
            if out != 0 {
                m.memory_write_u32(out, tex)?;

                // O carregador D3D8 do RenderWare usa CreateTexture como
                // construtor de um registro inline: além de ppTexture em +0,
                // o registro mantém a superfície nível-0 em +0x0c. Identifica-
                // se pelo par de sentinelas escrito pelo construtor; chamadas
                // normais recebem apenas ppTexture e não têm esse padrão.
                let renderware_record = m.mem.read_u32(out + 0x18).unwrap_or(0) == 0xff
                    && m.mem.read_u32(out + 0x0c).unwrap_or(0) == 0;
                if renderware_record {
                    let width = args[0].max(64);
                    let height = args[1].max(64);
                    let surface = m.create_com_object(
                        "IDirect3DSurface8",
                        emu_d3d8::IDIRECT3DSURFACE8,
                        vec![width, height, 0, 0],
                    )?;
                    m.memory_write_u32(out + 0x0c, surface)?;
                }
            }
            Ok((0, 7))
        }
        // CreateVolumeTexture(w, h, depth, levels, usage, format, pool, **tex)
        21 => {
            let out = args[7];
            let tex = m.create_com_object(
                "IDirect3DVolumeTexture8",
                emu_d3d8::IDIRECT3DVOLUMETEXTURE8,
                vec![0; 8],
            )?;
            if out != 0 {
                m.memory_write_u32(out, tex)?;
            }
            Ok((0, 8))
        }
        // CreateCubeTexture(edge, levels, usage, format, pool, **tex)
        22 => {
            let out = args[5];
            let tex = m.create_com_object(
                "IDirect3DCubeTexture8",
                emu_d3d8::IDIRECT3DCUBETEXTURE8,
                vec![0; 8],
            )?;
            if out != 0 {
                m.memory_write_u32(out, tex)?;
            }
            Ok((0, 6))
        }
        // CreateVertexBuffer(len, usage, fvf, pool, **vb)
        23 => {
            let len = args[0];
            let fvf = args[2];
            let out = args[4];
            // Buffer de guest que guarda a cópia "real" dos vértices (o
            // `Lock` devolve um ponteiro para dentro dele e o jogo escreve
            // direto ali). O `GpuResource` correspondente fica em `data[3]`.
            let (addr, gpu, has_gpu) = alloc_resource_buffer(m, len, BufferUsage::Vertex);
            let res = m.create_com_object(
                "IDirect3DVertexBuffer8",
                RESOURCE_BUFFER8_METHODS,
                vec![addr, len, fvf, gpu, if has_gpu { 1 } else { 0 }],
            )?;
            if out != 0 {
                m.memory_write_u32(out, res)?;
            }
            Ok((0, 5))
        }
        // CreateIndexBuffer(len, usage, format, pool, **ib)
        24 => {
            let len = args[0];
            let format = args[2];
            let out = args[4];
            let (addr, gpu, has_gpu) = alloc_resource_buffer(m, len, BufferUsage::Index);
            let res = m.create_com_object(
                "IDirect3DIndexBuffer8",
                RESOURCE_BUFFER8_METHODS,
                vec![addr, len, format, gpu, if has_gpu { 1 } else { 0 }],
            )?;
            if out != 0 {
                m.memory_write_u32(out, res)?;
            }
            Ok((0, 5))
        }
        // CreateRenderTarget(w, h, format, multisample, **surface)
        25 => {
            let out = args[4];
            let surf =
                m.create_com_object("IDirect3DSurface8", emu_d3d8::IDIRECT3DSURFACE8, vec![0; 4])?;
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 5))
        }
        // CreateDepthStencilSurface(w, h, format, multisample, **surface)
        26 => {
            let out = args[4];
            let surf =
                m.create_com_object("IDirect3DSurface8", emu_d3d8::IDIRECT3DSURFACE8, vec![0; 4])?;
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 5))
        }
        // CreateImageSurface(w, h, format, **surface)
        27 => {
            let out = args[3];
            let surf =
                m.create_com_object("IDirect3DSurface8", emu_d3d8::IDIRECT3DSURFACE8, vec![0; 4])?;
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 4))
        }
        // CopyRects(pSourceRects, nRects, pDestSurface, pDestRects)
        28 => Ok((0, 4)),
        // UpdateTexture(pSourceTexture, pDestTexture)
        29 => Ok((0, 2)),
        // GetFrontBuffer(pDestSurface). O engine (RenderWare) usa como *getter*:
        // passa o endereço de uma global e depois libera o que ficou lá.
        30 => {
            let out = args[0];
            if out != 0 {
                if m.com.by_this(out).is_some() {
                    // `out` já é uma superfície: copiaria o front buffer nela.
                } else {
                    let surf = m.create_com_object(
                        "IDirect3DSurface8",
                        emu_d3d8::IDIRECT3DSURFACE8,
                        vec![0; 4],
                    )?;
                    m.memory_write_u32(out, surf)?;
                }
            }
            Ok((0, 1))
        }
        // SetRenderTarget(pRenderTarget, pNewZStencil). O engine aqui chama
        // este slot como **getter de superfície** (passa o endereço de uma
        // global e libera o resultado). Detectamos pelo argumento: se `args[0]`
        // não é um objeto COM, tratamos como out-param e devolvemos uma nova
        // superfície (e limpamos 1 arg); senão é o `SetRenderTarget` real.
        31 => {
            let a0 = args[0];
            if a0 != 0 && m.com.by_this(a0).is_none() {
                let surf = m.create_com_object(
                    "IDirect3DSurface8",
                    emu_d3d8::IDIRECT3DSURFACE8,
                    vec![0; 4],
                )?;
                m.memory_write_u32(a0, surf)?;
                Ok((0, 1))
            } else {
                Ok((0, 2))
            }
        }
        // GetRenderTarget(ppRenderTarget)
        32 => {
            let out = args[0];
            let surface =
                m.create_com_object("IDirect3DSurface8", emu_d3d8::IDIRECT3DSURFACE8, vec![0; 4])?;
            if out != 0 {
                m.memory_write_u32(out, surface)?;
            }
            Ok((0, 1))
        }
        // GetDepthStencilSurface(ppZStencil)
        33 => {
            let out = args[0];
            let surface =
                m.create_com_object("IDirect3DSurface8", emu_d3d8::IDIRECT3DSURFACE8, vec![0; 4])?;
            if out != 0 {
                m.memory_write_u32(out, surface)?;
            }
            Ok((0, 1))
        }
        // BeginScene
        34 => {
            m.counters.begin_scene += 1;
            Ok((0, 0))
        }
        // EndScene
        35 => {
            m.counters.end_scene += 1;
            Ok((0, 0))
        }
        // Clear(count, pRects, flags, color, z, stencil)
        36 => {
            m.counters.clear += 1;
            let flags = args[2];
            let color = args[3];
            let clear_color = if (flags & 1) != 0 {
                // D3DCOLOR é ARGB (u32).
                let a = ((color >> 24) & 0xFF) as f32 / 255.0;
                let r = ((color >> 16) & 0xFF) as f32 / 255.0;
                let g = ((color >> 8) & 0xFF) as f32 / 255.0;
                let b = (color & 0xFF) as f32 / 255.0;
                emu_api::gpu::ClearColor { r, g, b, a }
            } else {
                emu_api::gpu::ClearColor {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 1.0,
                }
            };
            m.last_clear = Some(clear_color);
            if let Some(gpu) = m.gpu.as_mut() {
                let cmd = emu_api::gpu::GpuCommand::Clear {
                    color: clear_color,
                    depth: None,
                    stencil: None,
                };
                let _ = gpu.submit(cmd);
            }
            Ok((0, 6))
        }
        // SetTransform(state, pMatrix)
        37 => Ok((0, 2)),
        // GetTransform(state, pMatrix)
        38 => Ok((0, 2)),
        // MultiplyTransform(state, pMatrix)
        39 => Ok((0, 2)),
        // SetViewport(pViewport)
        40 => Ok((0, 1)),
        // GetViewport(pViewport)
        41 => Ok((0, 1)),
        // SetMaterial(pMaterial)
        42 => Ok((0, 1)),
        // GetMaterial(pMaterial)
        43 => Ok((0, 1)),
        // SetLight(index, pLight)
        44 => Ok((0, 2)),
        // GetLight(index, pLight)
        45 => Ok((0, 2)),
        // LightEnable(index, enable)
        46 => Ok((0, 2)),
        // GetLightEnable(index, pEnable)
        47 => Ok((0, 2)),
        // SetClipPlane(index, pPlane)
        48 => Ok((0, 2)),
        // GetClipPlane(index, pPlane)
        49 => Ok((0, 2)),
        // SetRenderState(state, value)
        50 => Ok((0, 2)),
        // GetRenderState(state, pValue)
        51 => Ok((0, 2)),
        // BeginStateBlock
        52 => Ok((0, 0)),
        // EndStateBlock(pStateBlock)
        53 => Ok((0, 1)),
        // ApplyStateBlock(token)
        54 => Ok((0, 1)),
        // CaptureStateBlock(token)
        55 => Ok((0, 1)),
        // DeleteStateBlock(token)
        56 => Ok((0, 1)),
        // CreateStateBlock(type, pStateBlock)
        57 => Ok((0, 2)),
        // SetClipStatus(pClipStatus)
        58 => Ok((0, 1)),
        // GetClipStatus(pClipStatus)
        59 => Ok((0, 1)),
        // GetTexture(stage, **tex)
        60 => {
            let out = args[1];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
            }
            Ok((0, 2))
        }
        // SetTexture(stage, pTexture)
        61 => Ok((0, 2)),
        // GetTextureStageState(stage, type, pValue)
        62 => Ok((0, 3)),
        // SetTextureStageState(stage, type, value)
        63 => Ok((0, 3)),
        // ValidateDevice(pNumPasses)
        64 => Ok((0, 1)),
        // GetInfo(devInfoID, pDevInfoStruct, devInfoStructSize)
        65 => Ok((0, 3)),
        // SetPaletteEntries(paletteNumber, pEntries)
        66 => Ok((0, 2)),
        // GetPaletteEntries(paletteNumber, pEntries)
        67 => Ok((0, 2)),
        // SetCurrentTexturePalette(paletteNumber)
        68 => Ok((0, 1)),
        // GetCurrentTexturePalette(pPaletteNumber)
        69 => Ok((0, 1)),
        // DrawPrimitive(type, startVertex, primitiveCount)
        70 => {
            m.counters.draws += 1;
            m.counters.draw_slot70 += 1;
            m.counters.primitives += args[2] as u64;
            emit_draw(m, args[0], args[1], args[2], false, 0);
            Ok((0, 3))
        }
        // DrawIndexedPrimitive(type, minIndex, numVertices, startIndex, primCount)
        71 => {
            m.counters.draws += 1;
            m.counters.draw_slot71 += 1;
            m.counters.primitives += args[4] as u64;
            emit_draw(m, args[0], args[3], args[4], true, args[2]);
            Ok((0, 5))
        }
        // DrawPrimitiveUP(type, primitiveCount, pVertexData, stride)
        72 => {
            m.counters.draws += 1;
            m.counters.draw_slot72 += 1;
            m.counters.primitives += args[1] as u64;
            Ok((0, 4))
        }
        // DrawIndexedPrimitiveUP(type, minVertexIndex, numVertices, primCount,
        // pIndexData, indexFormat, pVertexData, stride)
        73 => {
            m.counters.draws += 1;
            m.counters.draw_slot73 += 1;
            m.counters.primitives += args[3] as u64;
            Ok((0, 8))
        }
        // ProcessVertices
        74 => Ok((0, 5)),
        // CreateVertexShader(pDecl, pFunc, **shader, usage)
        75 => {
            let out = args[2];
            if out != 0 {
                m.memory_write_u32(out, 1)?; // handle 1 (fixo, será tratado no M11)
            }
            Ok((0, 4))
        }
        // SetVertexShader(handle)
        76 => Ok((0, 1)),
        // GetVertexShader(pHandle)
        77 => Ok((0, 1)),
        // DeleteVertexShader(handle)
        78 => Ok((0, 1)),
        // SetVertexShaderConstant(reg, pData, count)
        79 => Ok((0, 3)),
        // GetVertexShaderConstant(reg, pData, count)
        80 => Ok((0, 3)),
        // GetVertexShaderDeclaration(handle, pData, pSize)
        81 => Ok((0, 3)),
        // GetVertexShaderFunction(handle, pData, pSize)
        82 => Ok((0, 3)),
        // SetStreamSource(stream, pStreamData, stride)
        83 => {
            let vb = args[1];
            let stride = args[2];
            // `pStreamData == NULL` (0) desliga o stream.
            if vb == 0 {
                m.stream_source = None;
            } else {
                m.stream_source = Some(crate::StreamSource { vb, stride });
            }
            Ok((0, 3))
        }
        // GetStreamSource(stream, ppStreamData, pStride)
        84 => {
            let out = args[1];
            let stride_out = args[2];
            let (vb, stride) = m
                .stream_source
                .map(|ss| (ss.vb, ss.stride))
                .unwrap_or((0, 0));
            if out != 0 {
                m.memory_write_u32(out, vb)?;
            }
            if stride_out != 0 {
                m.memory_write_u32(stride_out, stride)?;
            }
            Ok((0, 3))
        }
        // SetIndices(pIndexData, baseVertexIndex)
        85 => {
            let ib = args[0];
            let base_vertex = args[1];
            if ib == 0 {
                m.index_buffer = None;
            } else {
                m.index_buffer = Some(crate::IndexSource { ib, base_vertex });
            }
            Ok((0, 2))
        }
        // GetIndices(ppIndexData, pBaseVertexIndex)
        86 => {
            let out = args[0];
            let base_out = args[1];
            let (ib, base) = m
                .index_buffer
                .map(|is| (is.ib, is.base_vertex))
                .unwrap_or((0, 0));
            if out != 0 {
                m.memory_write_u32(out, ib)?;
            }
            if base_out != 0 {
                m.memory_write_u32(base_out, base)?;
            }
            Ok((0, 2))
        }
        // CreatePixelShader(pFunc, **shader)
        87 => {
            let out = args[1];
            if out != 0 {
                m.memory_write_u32(out, 1)?;
            }
            Ok((0, 2))
        }
        // SetPixelShader(handle)
        88 => Ok((0, 1)),
        // GetPixelShader(pHandle)
        89 => Ok((0, 1)),
        // DeletePixelShader(handle)
        90 => Ok((0, 1)),
        // SetPixelShaderConstant(reg, pData, count)
        91 => Ok((0, 3)),
        // GetPixelShaderConstant(reg, pData, count)
        92 => Ok((0, 3)),
        // GetPixelShaderFunction(handle, pData, pSize)
        93 => Ok((0, 3)),
        // DrawRectPatch / DrawTriPatch
        94 | 95 => Ok((0, 3)),
        // DeletePatch(handle)
        96 => Ok((0, 2)),
        // CreateQuery(type, **query)
        97 => Ok((0, 3)),
        _ => Ok((0, 0)),
    }
}

fn surface8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args), // QueryInterface
        1 => Ok((this, 0)),                  // AddRef
        2 => Ok((0, 0)),                     // Release
        // GetDevice(**ppDevice)
        3 => Ok((0, 1)),
        // SetPrivateData(refguid, pData, size, flags)
        4 => Ok((0, 4)),
        // GetPrivateData(refguid, pData, pSize)
        5 => Ok((0, 3)),
        // FreePrivateData(refguid)
        6 => Ok((0, 1)),
        // GetContainer(riid, ppContainer)
        7 => Ok((0, 2)),
        // GetDesc(pDesc)
        8 => Ok((0, 1)),
        // LockRect(pLockedRect, pRect, flags)
        9 => {
            let out = args[0];
            if out != 0 {
                // D3DLOCKED_RECT { Pitch, pBits }. O backend ainda não tem
                // armazenamento de textura por objeto; reservar pelo menos o
                // tamanho do nível zero para o parser poder copiar os pixels.
                let width = m.com_data(this, 0).max(1);
                let height = m.com_data(this, 1).max(1);
                let pitch = width.saturating_mul(4);
                // O chunk pode sobrescrever dimensions da superfície depois
                // do CreateTexture (o HRESULT da API não carrega width/height
                // neste wrapper); manter reserva suficiente para 1024² ARGB.
                let size = pitch
                    .saturating_mul(height)
                    .clamp(4 * 1024 * 1024, 64 * 1024 * 1024);
                if m.d3d8_lockrect_capacity < size {
                    let bits = m.guest_alloc(size, 16);
                    if bits == 0 {
                        return Err(EmuError::Internal(
                            "sem memória para o buffer temporário de LockRect".into(),
                        ));
                    }
                    m.d3d8_lockrect_buffer = bits;
                    m.d3d8_lockrect_capacity = size;
                }
                let bits = m.d3d8_lockrect_buffer;
                m.memory_write_u32(out, pitch)?;
                m.memory_write_u32(out + 4, bits)?;
            }
            Ok((0, 3))
        }
        // UnlockRect
        10 => Ok((0, 0)),
        _ => Ok((0, 0)),
    }
}

/// `IDirect3DSwapChain8`: `QueryInterface`/`AddRef`/`Release`/`Present`/
/// `GetBackBuffer`.
///
/// Criado por `CreateAdditionalSwapChain` (device, índice 13). O jogo
/// (Madagascar, `0x4e8c90`) chama `GetBackBuffer(0, 0, &backbuffer)` logo
/// após criar a swap chain e guarda o resultado; o frame handler
/// (`0x4e9690`) chama `Present(0, 0, 0, 0)` na swap chain quando ela existe
/// (e `dev->Present` quando não existe).
///
/// Layout de `data`: `[0]` = device que criou a swap chain.
fn swap_chain8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args), // QueryInterface
        1 => Ok((this, 0)),                  // AddRef
        2 => Ok((0, 0)),                     // Release
        // Present(pSourceRect, pDestRect, hDestWindowOverride, pDirtyRegion):
        // mesmo caminho do Present do device (conta o frame).
        3 => {
            do_present(m);
            Ok((0, 4))
        }
        // GetBackBuffer(BackBuffer, Type, **ppBackBuffer)
        4 => {
            let out = args[2];
            let surf = m.create_com_object(
                "IDirect3DSurface8",
                emu_d3d8::IDIRECT3DSURFACE8,
                vec![0; 4],
            )?;
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 3))
        }
        _ => Ok((0, 0)),
    }
}

/// Métodos de `IDirect3DVertexBuffer8` / `IDirect3DIndexBuffer8`.
///
/// Os 10 primeiros são o layout D3D8 (`GetType`=7, `Lock`=8, `Unlock`=9).
/// O jogo (RenderWare, `0x57ccd7`/`0x57cd72`) também chama `Lock`/`Unlock`
/// nos índices 11/12 — o layout D3D9, em que o recurso tem 3 métodos a
/// mais (`SetPriority`/`GetPriority`/`PreLoad`) e `GetType` vai para 10.
/// A vtable carrega os dois layouts (o `dispatch` aceita ambos), senão
/// `[vtable+0x2c]` lia 0 (o terminador) e o jogo saltava para o endereço 0.
const RESOURCE_BUFFER8_METHODS: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetDevice",
    "SetPrivateData",
    "GetPrivateData",
    "FreePrivateData",
    "GetType",
    "Lock",
    "Unlock",
    "GetType",
    "Lock",
    "Unlock",
];

/// `IDirect3DVertexBuffer8` / `IDirect3DIndexBuffer8`: a vtable é idêntica
/// (`GetDevice`...`Lock`/`Unlock`); só muda o tipo de recurso.
///
/// Layout de `data` (definido em `CreateVertexBuffer`/`CreateIndexBuffer`):
/// - `[0]` = endereço do buffer de guest (conteúdo real);
/// - `[1]` = tamanho em bytes;
/// - `[2]` = FVF (vertex) ou formato de índice (index);
/// - `[3]` = `GpuResource` no backend (0 = sem backend);
/// - `[4]` = 1 se o `GpuResource` é válido.
fn resource_buffer8(
    m: &mut Machine,
    kind: &str,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args), // QueryInterface
        1 => Ok((this, 0)),                  // AddRef
        2 => Ok((0, 0)),                     // Release
        // GetDevice(**ppDevice) — não rastreamos o device por buffer.
        3 => Ok((0, 1)),
        // SetPrivateData / GetPrivateData / FreePrivateData
        4..=6 => Ok((0, 1)),
        // GetType -> D3DRTYPE_VERTEXBUFFER (6) / D3DRTYPE_INDEXBUFFER (7).
        // Índice 10 é o `GetType` do layout D3D9 (ver RESOURCE_BUFFER8_METHODS).
        7 | 10 => Ok((if kind == "vertex" { 6 } else { 7 }, 0)),
        // Lock(offset, size, **ppbData, flags). Índice 11 é o `Lock` do
        // layout D3D9 (o jogo o usa em 0x57ccd7).
        8 | 11 => {
            let offset = args[0];
            let size = args[1];
            let out = args[2];
            let base = m.com_data(this, 0);
            let len = m.com_data(this, 1);
            if out != 0 {
                if base != 0 {
                    // Aponta para dentro do buffer real do guest.
                    let ptr = base.wrapping_add(offset.min(len));
                    m.memory_write_u32(out, ptr)?;
                } else {
                    m.memory_write_u32(out, 0)?;
                }
            }
            // Ignora `size`/`flags`: o buffer é sempre mapeado inteiro.
            let _ = size;
            Ok((0, 4))
        }
        // Unlock() — synca o conteúdo para a GPU via UpdateBuffer.
        // Índice 12 é o `Unlock` do layout D3D9.
        9 | 12 => {
            let gpu = m.com_data(this, 3);
            // `data[4]` é a fonte da verdade (GpuResource(0) é válido).
            let has_gpu = m.com_data(this, 4) != 0;
            let base = m.com_data(this, 0);
            let len = m.com_data(this, 1);
            if has_gpu && base != 0 && len > 0 {
                let mut data = vec![0u8; len as usize];
                let _ = m.mem.read(base, &mut data);
                if let Some(backend) = m.gpu.as_mut() {
                    let _ = backend.submit(GpuCommand::UpdateBuffer {
                        buffer: GpuResource(gpu),
                        offset: 0,
                        data,
                    });
                    m.counters.draw_update_buf += 1;
                }
            }
            Ok((0, 0))
        }
        // Slots extras (não existem na vtable D3D8; defensivo).
        _ => Ok((0, 0)),
    }
}

/// Emite um [`GpuCommand::Draw`] se houver stream source válido.
///
/// - `start_vertex`: primeiro vértice (draw não-indexado) ou `StartIndex`
///   (indexado).
/// - `prim_count`: número de primitivas — é daqui que sai a contagem de
///   vértices/índices do draw, como o D3D8 define. O `NumVertices` do
///   `DrawIndexedPrimitive` é só uma dica de faixa e não é usado.
/// - `indexed`: `DrawIndexedPrimitive` — o `BaseVertexIndex` do
///   `SetIndices` vai para `vertex_offset` (não é somado ao `StartIndex`).
fn emit_draw(
    m: &mut Machine,
    prim_type: u32,
    start_vertex: u32,
    prim_count: u32,
    indexed: bool,
    _num_vertices: u32,
) {
    m.counters.draw_emit += 1;
    let Some(primitive) = primitive_from_d3d(prim_type) else {
        m.counters.draw_drop_bad_prim += 1;
        return;
    };
    let Some(ss) = m.stream_source else {
        m.counters.draw_drop_no_stream += 1;
        return; // sem `SetStreamSource` válido, nada a desenhar
    };
    if ss.vb == 0 {
        m.counters.draw_drop_vb_zero += 1;
        return;
    }
    let vb_gpu = m.com_data(ss.vb, 3);
    // A flag `data[4]` é a fonte da verdade: um `GpuResource(0)` é válido
    // (o `NullGpu` começa em 0). Só não emite se o backend faltou na criação.
    if m.com_data(ss.vb, 4) == 0 {
        m.counters.draw_drop_no_gpu_res += 1;
        return;
    }
    // FVF e stride: o backend precisa deles para montar o vertex input.
    // `data[2]` do vb é o FVF do `CreateVertexBuffer`; o stride vem do
    // `SetStreamSource` (o jogo usa 28 para FVF 0x144).
    let fvf = m.com_data(ss.vb, 2);
    let stride = ss.stride;

    let mut index_res: Option<GpuResource> = None;
    let mut index_format = 0u32;
    let mut base_vertex = 0i32;
    if indexed {
        if let Some(is) = m.index_buffer.filter(|is| is.ib != 0) {
            if m.com_data(is.ib, 4) != 0 {
                index_res = Some(GpuResource(m.com_data(is.ib, 3)));
            }
            // `data[2]` do ib é o formato do `CreateIndexBuffer`
            // (101 = 16 bits, 102 = 32 bits).
            index_format = m.com_data(is.ib, 2);
            base_vertex = is.base_vertex as i32;
        }
    }

    let vertex_count = vertex_count_for(primitive, prim_count).max(1);
    let (first_vertex, first_index, vertex_offset) = if indexed {
        (0, start_vertex, base_vertex)
    } else {
        (start_vertex, 0, 0)
    };

    if indexed && index_res.is_none() {
        m.counters.draw_submit_no_ib += 1;
    }

    let cmd = GpuCommand::Draw {
        vertex_buffer: GpuResource(vb_gpu),
        index_buffer: index_res,
        vertex_count,
        first_vertex,
        first_index,
        vertex_offset,
        index_format,
        primitive,
        fvf,
        stride,
    };
    // Amostra única do conteúdo do vertex buffer no primeiro draw
    // submetido: responde se os dados são zeros ou vértices reais
    // (o `Unlock` faz o upload via `UpdateBuffer`, mas o backend pode
    // ignorá-lo — ver `vulkan.rs`). Calculada antes do empréstimo do
    // backend, porque `com_data`/`mem.read` tomam `&m`.
    let first_sample = if m.counters.draw_submits == 0 && m.gpu.is_some() {
        let base = m.com_data(ss.vb, 0);
        let len = m.com_data(ss.vb, 1);
        let fvf = m.com_data(ss.vb, 2);
        let vb = ss.vb;
        let stride = ss.stride;
        let mut head = vec![0u8; len.min(64) as usize];
        let _ = m.mem.read(base, &mut head);
        let nonzero = head.iter().any(|b| *b != 0);
        Some((vb, len, fvf, stride, nonzero, head))
    } else {
        None
    };
    if let Some((vb, len, fvf, stride, nonzero, head)) = first_sample {
        m.counters.draw_first_vb_nonzero = nonzero as u64;
        eprintln!(
            "[drawpath] first submit: vb={vb:#010x} len={len} fvf={fvf:#06x} stride={stride} nonzero={nonzero} head={head:02x?}",
        );
    }
    if let Some(gpu) = m.gpu.as_mut() {
        m.counters.draw_submits += 1;
        let _ = gpu.submit(cmd);
    } else {
        m.counters.draw_drop_no_gpu += 1;
    }
}

fn texture8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args), // QueryInterface
        1 => Ok((this, 0)),                  // AddRef
        2 => Ok((0, 0)),                     // Release
        // GetDevice(**ppDevice)
        3 => Ok((0, 1)),
        // SetPrivateData(refguid, pData, size, flags)
        4 => Ok((0, 4)),
        // GetPrivateData(refguid, pData, pSize)
        5 => Ok((0, 3)),
        // FreePrivateData(refguid)
        6 => Ok((0, 1)),
        // GetContainer(riid, ppContainer)
        7 => Ok((0, 2)),
        // GetLevelCount -> 1
        8 => Ok((1, 0)),
        // SetLOD(value)
        9 => Ok((0, 1)),
        // GetLOD -> 0
        10 => Ok((0, 0)),
        // GetLevelDesc(level, *out)
        11 => {
            let out = args[1];
            if out != 0 {
                let zeros = vec![0u8; 32];
                let _ = m.memory_write_buf(out, &zeros);
                m.memory_write_u32(out + 20, 21)?; // D3DFMT_A8R8G8B8
            }
            Ok((0, 2))
        }
        // GetSurfaceLevel(level, **surface)
        12 => {
            let out = args[1];
            let surf =
                m.create_com_object("IDirect3DSurface8", emu_d3d8::IDIRECT3DSURFACE8, vec![0; 4])?;
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 2))
        }
        // LockRect(level, pLockedRect, pRect, flags)
        13 => Ok((0, 4)),
        // UnlockRect(level)
        14 => Ok((0, 1)),
        // AddDirtyRect(pDirtyRect)
        15 => Ok((0, 1)),
        _ => Ok((0, 0)),
    }
}

/// `IDirect3DCubeTexture8`: igual a `IDirect3DTexture8`, exceto os slots
/// 12–15, cujas assinaturas diferem (a face do cubo é um argumento extra):
/// - `GetCubeMapSurface(face, level, **surface)` — 3 args, out em `args[2]`;
/// - `LockRect(face, level, pLockedRect, pRect, flags)` — 5 args (no-op);
/// - `UnlockRect(face, level)` — 2 args;
/// - `AddDirtyRect(face, pDirtyRect)` — 2 args.
///
/// Os demais slots (0–11) são idênticos aos da textura 2D e delegam para
/// [`texture8`]. Usar o handler da textura 2D direto aqui quebraria a
/// limpeza da pilha nos slots 12–15 (a contagem de argumentos difere).
fn cube_texture8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        // GetCubeMapSurface(face, level, **surface)
        12 => {
            let out = args[2];
            let surf = m.create_com_object(
                "IDirect3DSurface8",
                emu_d3d8::IDIRECT3DSURFACE8,
                vec![0; 4],
            )?;
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 3))
        }
        // LockRect(face, level, pLockedRect, pRect, flags) — no-op.
        13 => Ok((0, 5)),
        // UnlockRect(face, level)
        14 => Ok((0, 2)),
        // AddDirtyRect(face, pDirtyRect)
        15 => Ok((0, 2)),
        _ => texture8(m, index, this, args),
    }
}
