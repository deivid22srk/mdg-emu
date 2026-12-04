//! Dispatch dos métodos COM do Direct3D 8 (M6).
//!
//! O `Direct3DCreate8` (em `emu-d3d8`) cria o `IDirect3D8`; cada método COM é
//! resolvido aqui. O `this` vem de `ecx` e os argumentos da pilha.
//!
//! Nesta fase o objetivo é **passar o boot do jogo**: reportar um adaptador,
//! um dispositivo HAL, criar o device, `Clear`/`BeginScene`/`EndScene`/`Present`
//! e os estados mais comuns. O pipeline fixo de verdade é o M7.

use emu_api::{Address, EmuResult};

use crate::{HleContext, Machine};

/// Dispatcher de um método COM D3D8.
///
/// Devolve `(valor_em_eax, número_de_argumentos_limpos)`.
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
        _ => Ok((0, 4)),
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
        0 => Ok((this, 3)), // QueryInterface
        1 => Ok((this, 3)), // AddRef
        2 => Ok((0, 3)),    // Release
        // RegisterSoftwareDevice
        3 => Ok((0, 4)),
        // GetAdapterCount -> 1
        4 => Ok((1, 4)),
        // GetAdapterIdentifier(adapter, flags, *out) -> enche a struct
        5 => {
            let out = args[1];
            if out != 0 {
                // D3DADAPTER_IDENTIFIER8: Description[512] + ... (preencher zeros
                // e o driver name). Deixamos zerado, mas com descrição ASCII.
                let desc = b"mdg-emu Display";
                m.memory_write_buf(out.wrapping_add(4), desc)?;
                // VendorId/DeviceId em offsets altos ficam 0.
            }
            Ok((0, 5)) // S_OK
        }
        // GetAdapterModeCount -> 1 modo
        6 => Ok((1, 5)),
        // EnumAdapterModes(adapter, mode, *out) -> enche D3DDISPLAYMODE
        7 => {
            let out = args[2];
            if out != 0 {
                let (w, h) = m.display_size();
                m.memory_write_u32(out, w)?; // Width
                m.memory_write_u32(out + 4, h)?; // Height
                m.memory_write_u32(out + 8, 60)?; // RefreshRate
                m.memory_write_u32(out + 12, 22)?; // D3DFMT_X8R8G8B8
            }
            Ok((0, 5))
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
            Ok((0, 4))
        }
        // CheckDeviceType -> D3D_OK
        9 => Ok((0, 6)),
        // CheckDeviceFormat -> D3D_OK (aceita tudo; conversão na camada GPU)
        10 => Ok((0, 8)),
        // CheckDeviceMultiSampleType -> D3D_OK
        11 => Ok((0, 7)),
        // CheckDepthStencilMatch -> D3D_OK
        12 => Ok((0, 7)),
        // GetDeviceCaps(adapter, type, *caps): D3DCAPS8 é grande; preenche
        // campos essenciais (DeviceType, MaxTextureWidth/Height, NumSimultaneousRTs).
        13 => {
            let caps = args[2];
            if caps != 0 {
                // Zero a struct inteira (conservador). O tamanho típico ~ 200 B.
                let zeros = vec![0u8; 256];
                let _ = m.memory_write_buf(caps, &zeros);
                // DeviceType=1 (HAL) no offset 0.
                m.memory_write_u32(caps, 1)?;
                // MaxTextureWidth/Height em offsets conhecidos (~0x30/0x34).
                m.memory_write_u32(caps + 0x30, 4096)?;
                m.memory_write_u32(caps + 0x34, 4096)?;
            }
            Ok((0, 5))
        }
        // GetAdapterMonitor -> 1
        14 => Ok((1, 4)),
        // CreateDevice(adapter, type, hwnd, flags, *params, **device)
        15 => {
            let params = args[4];
            let out = args[5];
            let device =
                m.create_com_object("IDirect3DDevice8", emu_d3d8::IDIRECT3DDEVICE8, vec![0; 16])?;
            if out != 0 {
                m.memory_write_u32(out, device)?;
            }
            let _ = params;
            Ok((0, 7))
        }
        _ => Ok((0, 4)),
    }
}

fn device8(m: &mut Machine, index: usize, this: Address, args: &[u32; 8]) -> EmuResult<(u32, u32)> {
    match index {
        0 => Ok((this, 3)), // QueryInterface
        1 => Ok((this, 3)), // AddRef
        2 => Ok((0, 3)),    // Release
        // TestCooperativeLevel -> D3D_OK
        3 => Ok((0, 3)),
        // GetAvailableTextureMem -> 64 MB livres
        4 => Ok((64 * 1024 * 1024, 3)),
        // ResourceManagerDiscardBytes
        5 => Ok((0, 4)),
        // GetDirect3D(pThis, **ppD3D): devolve o IDirect3D8 (guardado em data[0])
        6 => {
            let d3d = m.com_data(this, 0);
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, d3d)?;
            }
            Ok((0, 4))
        }
        // GetDeviceCaps(pThis, *caps)
        7 => {
            let caps = args[0];
            if caps != 0 {
                let zeros = vec![0u8; 256];
                let _ = m.memory_write_buf(caps, &zeros);
                m.memory_write_u32(caps, 1)?;
            }
            Ok((0, 4))
        }
        // GetDisplayMode(pThis, *mode)
        8 => {
            let out = args[0];
            if out != 0 {
                let (w, h) = m.display_size();
                m.memory_write_u32(out, w)?;
                m.memory_write_u32(out + 4, h)?;
                m.memory_write_u32(out + 8, 60)?;
                m.memory_write_u32(out + 12, 22)?;
            }
            Ok((0, 4))
        }
        // GetCreationParameters
        9 => Ok((0, 4)),
        10 => Ok((0, 6)), // SetCursorProperties
        11 => Ok((0, 5)), // SetCursorPosition
        12 => Ok((0, 4)), // ShowCursor
        13 => Ok((0, 7)), // CreateAdditionalSwapChain
        14 => Ok((0, 6)), // GetSwapChain
        15 => Ok((1, 4)), // GetNumberOfSwapChains
        16 => Ok((0, 5)), // Reset
        // Present(pThis, src, dst, hwnd): apresenta o quadro atual.
        17 => {
            m.present_pending = true;
            m.frames += 1;
            if let Some(gpu) = m.gpu.as_mut() {
                // Executa a limpeza pendente e apresenta (o front-end D3D8 na
                // Fase de boot só precisa de Clear; o desenho real vem no M7).
                let _ = gpu.submit(emu_api::gpu::GpuCommand::Present);
            }
            Ok((0, 7))
        }
        // GetBackBuffer(pThis, swapchain, index, type, **surface)
        18 => {
            let out = args[3];
            let surf =
                m.create_com_object("IDirect3DSurface8", emu_d3d8::IDIRECT3DSURFACE8, vec![0; 4])?;
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 7))
        }
        19..=21 => Ok((0, 4)), // GetRasterStatus/Set/GetGammaRamp
        // CreateTexture(pThis, w, h, levels, usage, format, pool, **tex)
        22 => {
            let out = args[6];
            let tex =
                m.create_com_object("IDirect3DTexture8", emu_d3d8::IDIRECT3DTEXTURE8, vec![0; 8])?;
            if out != 0 {
                m.memory_write_u32(out, tex)?;
            }
            Ok((0, 9))
        }
        23 => Ok((0, 10)), // CreateVolumeTexture
        24 => Ok((0, 11)), // CreateCubeTexture
        // CreateVertexBuffer(pThis, len, usage, fvf, pool, **vb)
        25 => {
            let out = args[4];
            let res = m.create_com_object(
                "IDirect3DVertexBuffer8",
                &[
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
                ],
                vec![0; 4],
            )?;
            if out != 0 {
                m.memory_write_u32(out, res)?;
            }
            Ok((0, 7))
        }
        // CreateIndexBuffer
        26 => {
            let out = args[4];
            let res = m.create_com_object(
                "IDirect3DIndexBuffer8",
                &[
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
                ],
                vec![0; 4],
            )?;
            if out != 0 {
                m.memory_write_u32(out, res)?;
            }
            Ok((0, 7))
        }
        27 => Ok((0, 8)), // CreateRenderTarget
        28 => Ok((0, 8)), // CreateDepthStencilSurface
        29 => Ok((0, 8)), // CreateImageSurface
        30 => Ok((0, 8)), // CopyRects
        31 => Ok((0, 5)), // UpdateTexture
        32 => Ok((0, 5)), // GetFrontBuffer
        33 => Ok((0, 5)), // SetRenderTarget
        34 => Ok((0, 5)), // GetRenderTarget
        35 => Ok((0, 4)), // GetDepthStencilSurface
        36 => Ok((0, 3)), // BeginScene
        37 => Ok((0, 3)), // EndScene
        // Clear(pThis, Count, pRects, Flags, Color, Z, Stencil)
        // args: [0]=Count, [1]=pRects, [2]=Flags, [3]=Color, [4]=Z, [5]=Stencil.
        38 => {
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
            Ok((0, 7))
        }
        39..=51 => Ok((0, 5)), // SetTransform..GetClipPlane (aprox)
        52 => Ok((0, 5)),      // SetRenderState
        53 => Ok((0, 5)),      // GetRenderState
        54 => Ok((0, 4)),      // BeginStateBlock
        55 => Ok((0, 4)),      // EndStateBlock
        56..=60 => Ok((0, 4)), // state blocks
        61 => Ok((0, 4)),      // SetClipStatus
        62 => Ok((0, 4)),      // GetClipStatus
        // GetTexture(pThis, stage, **tex)
        63 => {
            let out = args[1];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
            }
            Ok((0, 4))
        }
        64 => Ok((0, 5)), // SetTexture
        65 => Ok((0, 5)), // GetTextureStageState
        66 => Ok((0, 6)), // SetTextureStageState
        67 => Ok((0, 5)), // ValidateDevice
        68 => Ok((0, 5)), // GetInfo
        69..=71 => Ok((0, 4)),
        72 => Ok((0, 4)), // DrawPrimitive (no-op no boot)
        73 => Ok((0, 7)), // DrawIndexedPrimitive
        74 => Ok((0, 7)), // DrawPrimitiveUP
        75 => Ok((0, 8)), // DrawIndexedPrimitiveUP
        76 => Ok((0, 7)), // ProcessVertices
        // CreateVertexShader(pThis, *decl, *code, **shader, usage)
        77 => {
            let out = args[2];
            if out != 0 {
                m.memory_write_u32(out, 1)?; // handle 1 (fixo, será tratado no M11)
            }
            Ok((0, 6))
        }
        78 => Ok((0, 4)), // SetVertexShader
        79 => Ok((0, 4)), // GetVertexShader
        80 => Ok((0, 4)), // DeleteVertexShader
        81 => Ok((0, 6)), // SetVertexShaderConstant
        82 => Ok((0, 6)), // GetVertexShaderConstant
        83 => Ok((0, 5)), // GetVertexShaderDeclaration
        84 => Ok((0, 5)), // GetVertexShaderFunction
        85 => Ok((0, 6)), // SetStreamSource
        86 => Ok((0, 6)), // GetStreamSource
        87 => Ok((0, 5)), // SetIndices
        88 => Ok((0, 5)), // GetIndices
        89 => {
            // CreatePixelShader
            let out = args[2];
            if out != 0 {
                m.memory_write_u32(out, 1)?;
            }
            Ok((0, 5))
        }
        90 => Ok((0, 4)), // SetPixelShader
        91 => Ok((0, 4)), // GetPixelShader
        92 => Ok((0, 4)), // DeletePixelShader
        93 => Ok((0, 7)), // SetPixelShaderConstant
        94 => Ok((0, 6)), // GetPixelShaderConstant
        95 => Ok((0, 5)), // GetPixelShaderFunction
        96..=99 => Ok((0, 5)),
        100 => Ok((0, 6)), // CreateQuery
        _ => Ok((0, 4)),
    }
}

#[allow(unused_variables)]
fn surface8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => Ok((this, 3)),
        1 => Ok((this, 3)),
        2 => Ok((0, 3)),     // Release
        3 => Ok((0, 4)),     // GetDevice
        4..=7 => Ok((0, 5)), // SetPrivateData etc.
        8 => Ok((0, 4)),     // GetDesc
        9 => Ok((this, 7)),  // LockRect (M7 trará o ponteiro real)
        10 => Ok((0, 4)),    // UnlockRect
        _ => Ok((0, 4)),
    }
}

#[allow(unused_variables)]
fn texture8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => Ok((this, 3)),
        1 => Ok((this, 3)),
        2 => Ok((0, 3)), // Release
        3 => Ok((0, 4)), // GetDevice
        4..=8 => Ok((0, 5)),
        9 => Ok((0, 4)), // GetLevelCount -> 1
        10 => Ok((0, 4)),
        11 => Ok((0, 4)),
        // GetLevelDesc
        12 => {
            let out = args[1];
            if out != 0 {
                let zeros = vec![0u8; 32];
                let _ = m.memory_write_buf(out, &zeros);
                m.memory_write_u32(out + 20, 21)?; // D3DFMT_A8R8G8B8
            }
            Ok((0, 4))
        }
        // GetSurfaceLevel
        13 => {
            let out = args[2];
            let surf =
                m.create_com_object("IDirect3DSurface8", emu_d3d8::IDIRECT3DSURFACE8, vec![0; 4])?;
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 5))
        }
        // LockRect
        14 => Ok((this, 6)),
        // UnlockRect
        15 => Ok((0, 4)),
        _ => Ok((0, 4)),
    }
}
