//! `emu-gpu` — carregador Vulkan, alocador, pipelines e swapchain.
//!
//! Dois backends implementam [`emu_api::gpu::GpuBackend`]:
//! - [`null::NullGpu`] — no-op, para testes de CPU/HLE sem GPU.
//! - [`vulkan::VulkanGpu`] — Vulkan 1.1 core + WSI, via `ash`.
//!
//! A camada D3D8 (`emu-d3d8`) só conhece o trait, nunca o Vulkan.

#![deny(unsafe_op_in_unsafe_fn)]

pub mod android_driver;
pub mod astc;
pub mod null;
pub mod spirv;
pub mod vulkan;

pub use null::NullGpu;
pub use vulkan::{
    default_pipeline_cache_path, DeviceCapabilities, SurfaceKind, VulkanConfig, VulkanGpu,
};
