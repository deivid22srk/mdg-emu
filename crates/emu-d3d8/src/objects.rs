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
    "CreateQuery",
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

/// `IDirect3DTexture8`.
pub const IDIRECT3DTEXTURE8: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetDevice",
    "SetPrivateData",
    "GetPrivateData",
    "FreePrivateData",
    "GetContainer",
    "GetLevelCount",
    "SetLOD",
    "GetLOD",
    "GetLevelDesc",
    "GetSurfaceLevel",
    "LockRect",
    "UnlockRect",
    "AddDirtyRect",
];

#[cfg(test)]
mod tests {
    use super::IDIRECT3DDEVICE8;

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
        assert_eq!(IDIRECT3DDEVICE8.len(), 98);
    }
}
