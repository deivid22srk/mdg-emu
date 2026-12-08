//! `emu-d3d8` — Direct3D 8 sobre o `GpuBackend`.
//!
//! Esta primeira versão (M6) cria os objetos COM (`IDirect3D8`,
//! `IDirect3DDevice8`) e responde às chamadas mais usadas no boot:
//! `GetAdapterCount`, `CheckDeviceType`, `GetDeviceCaps`, `CreateDevice`,
//! `Clear`, `BeginScene`/`EndScene`, `Present`, `SetRenderState`,
//! `GetBackBuffer`, `CreateTexture` (básica), `Release`.

#![forbid(unsafe_code)]

pub mod objects;

pub use objects::{
    IDIRECT3D8, IDIRECT3DCUBETEXTURE8, IDIRECT3DDEVICE8, IDIRECT3DSURFACE8,
    IDIRECT3DSWAPCHAIN8, IDIRECT3DTEXTURE8, IDIRECT3DVOLUME8, IDIRECT3DVOLUMETEXTURE8,
};

/// Deslocamento do campo `id` dentro de um objeto COM (`this` 32 bits).
pub const COM_ID_OFFSET: u32 = 0;

/// Quantidade de adaptadores que reportamos.
pub const ADAPTER_COUNT: u32 = 1;

/// D3DADAPTER_IDENTIFIER8 vazio mas válido.
pub const DEVICE_TYPE_HAL: u32 = 1; // D3DDEVTYPE_HAL
