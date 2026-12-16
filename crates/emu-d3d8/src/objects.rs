//! Nomes dos métodos das interfaces D3D8 (na ordem da vtable COM).
//!
//! A ordem segue o layout canônico de `d3d8.h`. Índices relevantes são
//! indicados por comentário; o dispatcher (em `emu-core`) trata cada nome.

/// `IDirect3D8` (herda `IUnknown`, 3 métodos = `QueryInterface`/`AddRef`/`Release`).
pub const IDIRECT3D8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "RegisterSoftwareDevice",
    "GetAdapterCount",
    "GetAdapterIdentifier",
    "GetAdapterModeCount",
    "EnumAdapterModes",
    "GetAdapterDisplayMode",
    "CheckDeviceType",
    "CheckDeviceFormat",
    "CheckDeviceMultiSampleType",
    "CheckDepthStencilMatch",
    "GetDeviceCaps",
    "GetAdapterMonitor",
    "CreateDevice",
];

/// `IDirect3DDevice8` (índice 8 em diante é o "device" propriamente dito).
pub const IDIRECT3DDEVICE8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "TestCooperativeLevel",
    "GetAvailableTextureMem",
    "ResourceManagerDiscardBytes",
    "GetDirect3D",
    "GetDeviceCaps",
    "GetDisplayMode",
    "GetCreationParameters",
    "SetCursorProperties",
    "SetCursorPosition",
    "ShowCursor",
    "CreateAdditionalSwapChain",
    "Reset",
    "Present",
    "GetBackBuffer",
    "GetRasterStatus",
    "SetGammaRamp",
    "GetGammaRamp",
    "CreateTexture",
    "CreateVolumeTexture",
    "CreateCubeTexture",
    "CreateVertexBuffer",
    "CreateIndexBuffer",
    "CreateRenderTarget",
    "CreateDepthStencilSurface",
    "CreateImageSurface",
    "CopyRects",
    "UpdateTexture",
    "GetFrontBuffer",
    "SetRenderTarget",
    "GetRenderTarget",
    "GetDepthStencilSurface",
    "BeginScene",
    "EndScene",
    "Clear",
    "SetTransform",
    "GetTransform",
    "MultiplyTransform",
    "SetViewport",
    "GetViewport",
    "SetMaterial",
    "GetMaterial",
    "SetLight",
    "GetLight",
    "LightEnable",
    "GetLightEnable",
    "SetClipPlane",
    "GetClipPlane",
    "SetRenderState",
    "GetRenderState",
    "BeginStateBlock",
    "EndStateBlock",
    "ApplyStateBlock",
    "CaptureStateBlock",
    "DeleteStateBlock",
    "CreateStateBlock",
    "SetClipStatus",
    "GetClipStatus",
    "GetTexture",
    "SetTexture",
    "GetTextureStageState",
    "SetTextureStageState",
    "ValidateDevice",
    "GetInfo",
    "SetPaletteEntries",
    "GetPaletteEntries",
    "SetCurrentTexturePalette",
    "GetCurrentTexturePalette",
    "DrawPrimitive",
    "DrawIndexedPrimitive",
    "DrawPrimitiveUP",
    "DrawIndexedPrimitiveUP",
    "ProcessVertices",
    "CreateVertexShader",
    "SetVertexShader",
    "GetVertexShader",
    "DeleteVertexShader",
    "SetVertexShaderConstant",
    "GetVertexShaderConstant",
    "GetVertexShaderDeclaration",
    "GetVertexShaderFunction",
    "SetStreamSource",
    "GetStreamSource",
    "SetIndices",
    "GetIndices",
    "CreatePixelShader",
    "SetPixelShader",
    "GetPixelShader",
    "DeletePixelShader",
    "SetPixelShaderConstant",
    "GetPixelShaderConstant",
    "GetPixelShaderFunction",
    "DrawRectPatch",
    "DrawTriPatch",
    "DeletePatch",
];

/// `IDirect3DSurface8`.
pub const IDIRECT3DSURFACE8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetDevice",
    "SetPrivateData",
    "GetPrivateData",
    "FreePrivateData",
    "GetContainer",
    "GetDesc",
    "LockRect",
    "UnlockRect",
];

/// `IDirect3DSwapChain8`.
pub const IDIRECT3DSWAPCHAIN8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "Present",
    "GetBackBuffer",
];

/// `IDirect3DCubeTexture8`.
///
/// Layout real do `d3d8.h`: `IDirect3DBaseTexture8` (0–13: `GetDevice`,
/// `SetPrivateData`, `GetPrivateData`, `FreePrivateData`, `SetPriority`,
/// `GetPriority`, `PreLoad`, `GetType`, `SetLOD`, `GetLOD`, `GetLevelCount`)
/// mais `GetLevelDesc`, `GetCubeMapSurface`, `LockRect`, `UnlockRect` e
/// `AddDirtyRect` (14–18).
///
/// NÃO é o layout D3D9 nem o da superfície: uma versão anterior desta
/// tabela tinha `GetContainer` no slot 7 e só 16 entradas, o que
/// deslocava todos os métodos — o jogo chamava `GetLevelCount` no slot 13
/// e caía no `LockRect` (args lixo, limpeza de pilha errada) e o
/// `LockRect` real (slot 16) apontava para o terminador 0.
pub const IDIRECT3DCUBETEXTURE8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetDevice",
    "SetPrivateData",
    "GetPrivateData",
    "FreePrivateData",
    "SetPriority",
    "GetPriority",
    "PreLoad",
    "GetType",
    "SetLOD",
    "GetLOD",
    "GetLevelCount",
    "GetLevelDesc",
    "GetCubeMapSurface",
    "LockRect",
    "UnlockRect",
    "AddDirtyRect",
];

/// `IDirect3DVolumeTexture8`.
///
/// Mesmo base 0–13 da textura 2D + `GetLevelDesc`, `GetVolumeLevel`,
/// `LockBox`, `UnlockBox`, `AddDirtyBox` (14–18). Ver o comentário de
/// `IDIRECT3DCUBETEXTURE8` sobre a tabela antiga (16 entradas, deslocada).
pub const IDIRECT3DVOLUMETEXTURE8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetDevice",
    "SetPrivateData",
    "GetPrivateData",
    "FreePrivateData",
    "SetPriority",
    "GetPriority",
    "PreLoad",
    "GetType",
    "SetLOD",
    "GetLOD",
    "GetLevelCount",
    "GetLevelDesc",
    "GetVolumeLevel",
    "LockBox",
    "UnlockBox",
    "AddDirtyBox",
];

/// `IDirect3DVolume8` (sub-recurso de `IDirect3DVolumeTexture8`).
///
/// Layout real do `d3d8.h`: `QueryInterface`/`AddRef`/`Release` +
/// `GetDevice`, `SetPrivateData`, `GetPrivateData`, `FreePrivateData`,
/// `GetContainer`, `GetDesc`, `LockBox`, `UnlockBox` (11 entradas).
/// É uma interface distinta de `IDirect3DSurface8` (mesmo tamanho, mas
/// `GetDesc` devolve `D3DVOLUME_DESC` e os slots 9–10 são
/// `LockBox`/`UnlockBox`, não `LockRect`/`UnlockRect`).
pub const IDIRECT3DVOLUME8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetDevice",
    "SetPrivateData",
    "GetPrivateData",
    "FreePrivateData",
    "GetContainer",
    "GetDesc",
    "LockBox",
    "UnlockBox",
];

/// `IDirect3DTexture8`.
///
/// Layout real do `d3d8.h` (19 entradas): `IDirect3DBaseTexture8` (0–13)
/// mais `GetLevelDesc`, `GetSurfaceLevel`, `LockRect`, `UnlockRect` e
/// `AddDirtyRect` (14–18). Ver o comentário de `IDIRECT3DCUBETEXTURE8`.
pub const IDIRECT3DTEXTURE8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetDevice",
    "SetPrivateData",
    "GetPrivateData",
    "FreePrivateData",
    "SetPriority",
    "GetPriority",
    "PreLoad",
    "GetType",
    "SetLOD",
    "GetLOD",
    "GetLevelCount",
    "GetLevelDesc",
    "GetSurfaceLevel",
    "LockRect",
    "UnlockRect",
    "AddDirtyRect",
];

#[cfg(test)]
mod tests {
    use super::{
        IDIRECT3DCUBETEXTURE8, IDIRECT3DDEVICE8, IDIRECT3DSWAPCHAIN8, IDIRECT3DTEXTURE8,
        IDIRECT3DVOLUME8, IDIRECT3DVOLUMETEXTURE8,
    };

    #[test]
    fn device8_slots_seguem_d3d8_e_nao_d3d9() {
        assert_eq!(IDIRECT3DDEVICE8[13], "CreateAdditionalSwapChain");
        assert_eq!(IDIRECT3DDEVICE8[14], "Reset");
        assert_eq!(IDIRECT3DDEVICE8[15], "Present");
        assert_eq!(IDIRECT3DDEVICE8[16], "GetBackBuffer");
        assert_eq!(IDIRECT3DDEVICE8[20], "CreateTexture");
        assert_eq!(IDIRECT3DDEVICE8[34], "BeginScene");
        assert_eq!(IDIRECT3DDEVICE8[36], "Clear");
        assert_eq!(IDIRECT3DDEVICE8[50], "SetRenderState");
        assert_eq!(IDIRECT3DDEVICE8[70], "DrawPrimitive");
        // 97 entradas (0–96, termina em `DeletePatch`): o `CreateQuery`
        // do slot 97 era um fantasma D3D9 (não existe no D3D8).
        assert_eq!(IDIRECT3DDEVICE8.len(), 97);
        assert_eq!(IDIRECT3DDEVICE8[96], "DeletePatch");
        assert_eq!(IDIRECT3DSWAPCHAIN8[3], "Present");
        assert_eq!(IDIRECT3DSWAPCHAIN8[4], "GetBackBuffer");
        assert_eq!(IDIRECT3DSWAPCHAIN8.len(), 5);
        // Texturas: o layout D3D8 tem a base (0–13) com SetPriority/
        // GetPriority/PreLoad/GetType — não o layout antigo (16 entradas,
        // GetContainer no slot 7) que deslocava LockRect para fora da tabela.
        assert_eq!(IDIRECT3DTEXTURE8[7], "SetPriority");
        assert_eq!(IDIRECT3DTEXTURE8[10], "GetType");
        assert_eq!(IDIRECT3DTEXTURE8[13], "GetLevelCount");
        assert_eq!(IDIRECT3DTEXTURE8[14], "GetLevelDesc");
        assert_eq!(IDIRECT3DTEXTURE8[15], "GetSurfaceLevel");
        assert_eq!(IDIRECT3DTEXTURE8[16], "LockRect");
        assert_eq!(IDIRECT3DTEXTURE8[17], "UnlockRect");
        assert_eq!(IDIRECT3DTEXTURE8[18], "AddDirtyRect");
        assert_eq!(IDIRECT3DTEXTURE8.len(), 19);
        assert_eq!(IDIRECT3DCUBETEXTURE8[15], "GetCubeMapSurface");
        assert_eq!(IDIRECT3DCUBETEXTURE8[16], "LockRect");
        assert_eq!(IDIRECT3DCUBETEXTURE8.len(), 19);
        assert_eq!(IDIRECT3DVOLUMETEXTURE8[15], "GetVolumeLevel");
        assert_eq!(IDIRECT3DVOLUMETEXTURE8[16], "LockBox");
        assert_eq!(IDIRECT3DVOLUMETEXTURE8.len(), 19);
        // Volume (sub-recurso): GetDesc no slot 8, LockBox/UnlockBox em 9–10.
        assert_eq!(IDIRECT3DVOLUME8[7], "GetContainer");
        assert_eq!(IDIRECT3DVOLUME8[8], "GetDesc");
        assert_eq!(IDIRECT3DVOLUME8[9], "LockBox");
        assert_eq!(IDIRECT3DVOLUME8[10], "UnlockBox");
        assert_eq!(IDIRECT3DVOLUME8.len(), 11);
    }
}
