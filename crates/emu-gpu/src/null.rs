//! Backend de GPU nulo: aceita todos os comandos e não renderiza nada.
//!
//! Usado por testes de CPU/HLE e como fallback quando não há Vulkan.

use emu_api::gpu::{
    BufferDesc, Extent2D, GpuBackend, GpuCommand, GpuPipeline, GpuResource, PipelineKey,
    TextureDesc,
};
use emu_api::EmuResult;

/// GPU nula.
#[derive(Default)]
pub struct NullGpu {
    next: u32,
    extent: Extent2D,
}

impl NullGpu {
    /// Cria a GPU nula.
    pub fn new() -> Self {
        Self::default()
    }
}

impl GpuBackend for NullGpu {
    fn init(&mut self) -> EmuResult<String> {
        Ok("null".into())
    }

    fn create_texture(&mut self, _desc: TextureDesc) -> EmuResult<GpuResource> {
        let r = GpuResource(self.next);
        self.next += 1;
        Ok(r)
    }

    fn create_buffer(&mut self, _desc: BufferDesc) -> EmuResult<GpuResource> {
        let r = GpuResource(self.next);
        self.next += 1;
        Ok(r)
    }

    fn create_pipeline(&mut self, _key: &PipelineKey) -> EmuResult<GpuPipeline> {
        let p = GpuPipeline(self.next);
        self.next += 1;
        Ok(p)
    }

    fn submit(&mut self, _cmd: GpuCommand) -> EmuResult<()> {
        Ok(())
    }

    /// Sem render: nem materializa o comando (zero alocação).
    fn update_buffer_ref(
        &mut self,
        _buffer: GpuResource,
        _offset: u64,
        _data: &[u8],
    ) -> EmuResult<()> {
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn update_texture_ref(
        &mut self,
        _texture: GpuResource,
        _mip: u32,
        _offset: (u32, u32),
        _extent: Extent2D,
        _data: &[u8],
        _row_pitch: u32,
        _layer: u32,
        _offset_z: u32,
        _extent_depth: u32,
    ) -> EmuResult<()> {
        Ok(())
    }

    fn flush(&mut self) -> EmuResult<()> {
        Ok(())
    }

    fn resize(&mut self, extent: Extent2D) -> EmuResult<()> {
        self.extent = extent;
        Ok(())
    }

    fn readback(&mut self) -> EmuResult<Vec<u8>> {
        let n = (self.extent.width as usize) * (self.extent.height as usize) * 4;
        Ok(vec![0u8; n])
    }

    fn destroy(&mut self, _res: GpuResource) -> EmuResult<()> {
        Ok(())
    }

    fn name(&self) -> &'static str {
        "null"
    }
}
