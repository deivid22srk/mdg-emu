//! Contrato da camada de GPU.
//!
//! A camada D3D8 **só fala com este trait**: um fluxo de comandos
//! independente de API. Isso permite um backend Vulkan real e um backend
//! "nulo" para testes de CPU/HLE, e garante que só existe um lugar onde a
//! tradução para Vulkan acontece.

use crate::EmuResult;

/// Dimensões 2D.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Extent2D {
    pub width: u32,
    pub height: u32,
}

/// Handle de recurso de GPU (opaco para quem não é o backend).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GpuResource(pub u32);

/// Handle de pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GpuPipeline(pub u32);

/// Formato de textura/superfície no vocabulário do emulador.
///
/// A camada D3D8 mapeia os formatos de D3D8 para cá; o backend GPU decide como
/// representar cada um (nativo ou convertido na CPU).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureFormat {
    A8R8G8B8,
    X8R8G8B8,
    R5G6B5,
    X1R5G5B5,
    A1R5G5B5,
    A4R4G4B4,
    A8,
    L8,
    A8L8,
    P8,
    Dxt1,
    Dxt3,
    Dxt5,
    V8U8,
    D16,
    D24S8,
}

/// Uso de um buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BufferUsage {
    Vertex,
    Index,
    Constant,
}

/// Uso de uma textura.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureUsage {
    Sampled,
    RenderTarget,
    DepthStencil,
}

/// Descrição de textura.
#[derive(Debug, Clone, Copy)]
pub struct TextureDesc {
    pub format: TextureFormat,
    pub extent: Extent2D,
    pub levels: u32,
    pub usage: TextureUsage,
    /// Número de faces (1 ou 6 para cubemap).
    pub faces: u32,
    /// Profundidade da imagem 3D (nº de fatias do volume; 1 para
    /// texturas 2D e cubos — o cubo usa `faces`, não `depth`).
    pub depth: u32,
}

/// Descrição de buffer.
#[derive(Debug, Clone, Copy)]
pub struct BufferDesc {
    pub size: u64,
    pub usage: BufferUsage,
    pub dynamic: bool,
}

/// Grau de precisão de blending/alpha (espelha o que o D3D8 pede).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Blend {
    Zero,
    One,
    SrcAlpha,
    InvSrcAlpha,
    SrcColor,
    InvSrcColor,
    DstAlpha,
    InvDstAlpha,
    DstColor,
    InvDstColor,
}

/// Cor de limpeza.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClearColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

/// Retângulo de viewport.
#[derive(Debug, Clone, Copy)]
pub struct Viewport {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub min_depth: f32,
    pub max_depth: f32,
}

/// `sampler_state` padrão do D3D8: MAG/MIN = D3DTEXF_POINT (1),
/// ADDRESSU/V = D3DTADDRESS_WRAP (1).
pub const SAMPLER_STATE_DEFAULT: u32 = 1 | (1 << 8) | (1 << 16) | (1 << 24);

/// Um comando de desenho/estado no fluxo independente de API.
#[derive(Debug, Clone)]
pub enum GpuCommand {
    /// Limpa a superfície de renderização atual. Cada alvo só é limpo
    /// se o `Option` correspondente for `Some`: `color` = `D3DCLEAR_TARGET`,
    /// `depth` = `D3DCLEAR_ZBUFFER` (valor em [0,1]), `stencil` =
    /// `D3DCLEAR_STENCIL`. Um Clear só de depth/stencil não apaga a cor.
    Clear {
        color: Option<ClearColor>,
        depth: Option<f32>,
        stencil: Option<u32>,
    },
    /// Define o alvo de renderização.
    SetRenderTarget(GpuResource),
    /// Define o viewport.
    SetViewport(Viewport),
    /// Define o pipeline (estado fixo compilado / shader).
    SetPipeline(GpuPipeline),
    /// Faz upload de dados para uma textura.
    ///
    /// `layer` é a face do cubo (0..=5) ou 0 para 2D/volume;
    /// `offset`/`extent` descrevem o retângulo 2D dentro da face/fatia
    /// e `offset_z`/`extent_depth` a faixa de fatias do volume
    /// (0/1 para 2D e cubo). Os dados são fatia-major: `extent_depth`
    /// fatias de `extent.height` linhas com `row_pitch` bytes cada.
    UpdateTexture {
        texture: GpuResource,
        mip: u32,
        offset: (u32, u32),
        extent: Extent2D,
        data: Vec<u8>,
        row_pitch: u32,
        layer: u32,
        offset_z: u32,
        extent_depth: u32,
    },
    /// Faz upload de dados para um buffer.
    UpdateBuffer {
        buffer: GpuResource,
        offset: u64,
        data: Vec<u8>,
    },
    /// Blit de pixels do guest para o render target corrente (ex.: o
    /// `CopyRects` do player de vídeo do Bob Esponja copia o frame Bink
    /// decodificado direto para o backbuffer). É um draw diferido como os
    /// outros: o backend vira um quad texturizado em `pending_draws`
    /// (ordem preservada com o Clear e os draws do frame). `data` são os
    /// pixels do retângulo de origem (BGRA8, `row_pitch` por linha);
    /// `extent` é o tamanho do retângulo (e da textura temporária);
    /// `dst_rect` é o retângulo no render target (coordenadas de tela).
    BlitToRenderTarget {
        data: Vec<u8>,
        row_pitch: u32,
        extent: Extent2D,
        dst_rect: (u32, u32, u32, u32),
    },
    /// Habilita/desabilita estados simples de blending.
    SetBlend {
        enable: bool,
        src: Blend,
        dst: Blend,
    },
    /// Faz um desenho.
    ///
    /// `vertex_count` é o número de vértices (draw não-indexado) ou de
    /// índices (draw indexado) — derivado de `PrimitiveCount` e do tipo de
    /// primitiva, como o D3D8 define. `first_vertex` só vale no draw
    /// não-indexado; `first_index`/`vertex_offset` só no indexado
    /// (`StartIndex`/`BaseVertexIndex` do `SetIndices`). `index_format` é
    /// o formato D3D do índice (101 = 16 bits, 102 = 32 bits). `fvf` é o
    /// FVF do vertex buffer (`data[2]` do vb) e `stride` o stride do
    /// stream (`SetStreamSource`) — o backend precisa dos dois para
    /// montar o vertex input (o HLE nunca submete `SetPipeline`).
    /// `texture` é a textura ligada no stage 0 (`SetTexture`); `None` =
    /// sem textura (o draw usa só a cor difusa). `transform` é a matriz
    /// combinada world × view × projection (row-major, vetores-linha)
    /// para vértices NÃO-transformados (FVF 0x102, XYZ+TEX1): o backend
    /// aplica `clip = M × (x, y, z, 1)` na CPU e usa NDC = xyz/w (com
    /// y invertido para o NDC do Vulkan). `None` = vértices já
    /// pré-transformados (FVF 0x144, XYZRHW) — o backend usa a conversão
    /// tela→NDC de sempre. `world_view` é a matriz world × view
    /// (row-major) para a geração de coordenadas de textura do stage 0
    /// (`D3DTSS_TEXCOORDINDEX` ≠ passthrough: normal/posição/vetor de
    /// reflexão/esfera em espaço de câmera); `None` = passthrough (o
    /// TCI não gera coords). `texcoord_index` é o valor bruto do
    /// `D3DTSS_TEXCOORDINDEX` do stage 0 (0 = passthrough; o modo TCI
    /// vive nos bits 16+). `local_viewer` é o `D3DRS_LOCALVIEWER`
    /// (só importa para o vetor de reflexão).
    Draw {
        vertex_buffer: GpuResource,
        index_buffer: Option<GpuResource>,
        texture: Option<GpuResource>,
        vertex_count: u32,
        first_vertex: u32,
        first_index: u32,
        vertex_offset: i32,
        index_format: u32,
        primitive: Primitive,
        fvf: u32,
        stride: u32,
        transform: Option<[f32; 16]>,
        world_view: Option<[f32; 16]>,
        texcoord_index: u32,
        local_viewer: bool,
        /// Estado do sampler do stage 0 empacotado: MAGFILTER (bits 0-7),
        /// MINFILTER (8-15), ADDRESSU (16-23), ADDRESSV (24-31) — valores
        /// D3DTEXF_*/D3DTADDRESS_* crus do `SetTextureStageState`.
        sampler_state: u32,
    },
    /// Apresenta o resultado no swapchain.
    Present,
    /// Insere uma barreira/fence de sincronização.
    Sync,
}

/// Topologia primitiva.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Primitive {
    PointList,
    LineList,
    LineStrip,
    TriangleList,
    TriangleStrip,
    TriangleFan,
}

/// Backend de GPU. `emu-gpu` (Vulkan) e um backend nulo implementam isto.
pub trait GpuBackend {
    /// Inicializa o backend; devolve o nome do dispositivo.
    fn init(&mut self) -> EmuResult<String>;

    /// Cria uma textura.
    fn create_texture(&mut self, desc: TextureDesc) -> EmuResult<GpuResource>;

    /// Cria um buffer.
    fn create_buffer(&mut self, desc: BufferDesc) -> EmuResult<GpuResource>;

    /// Cria um pipeline a partir de um estado (FFP compilado ou shader).
    fn create_pipeline(&mut self, key: &PipelineKey) -> EmuResult<GpuPipeline>;

    /// Enfileira um comando.
    fn submit(&mut self, cmd: GpuCommand) -> EmuResult<()>;

    /// Upload de buffer a partir de uma fatia emprestada (Fase 4,
    /// ACHADO-051): o produtor passa direto a memória do guest, sem
    /// alocar um `Vec` nem copiar duas vezes (guest→Vec→staging).
    /// Contrato: o backend consome `data` **antes de retornar** (o
    /// submit de upload é síncrono — ver `VulkanGpu::submit`); guardar
    /// a fatia para depois quebra o contrato. O default materializa o
    /// comando dono (backends de teste que gravam comandos).
    fn update_buffer_ref(
        &mut self,
        buffer: GpuResource,
        offset: u64,
        data: &[u8],
    ) -> EmuResult<()> {
        self.submit(GpuCommand::UpdateBuffer {
            buffer,
            offset,
            data: data.to_vec(),
        })
    }

    /// Upload de textura a partir de uma fatia emprestada — mesmo
    /// contrato síncrono de [`Self::update_buffer_ref`]. Os parâmetros
    /// são os de `GpuCommand::UpdateTexture`.
    #[allow(clippy::too_many_arguments)]
    fn update_texture_ref(
        &mut self,
        texture: GpuResource,
        mip: u32,
        offset: (u32, u32),
        extent: Extent2D,
        data: &[u8],
        row_pitch: u32,
        layer: u32,
        offset_z: u32,
        extent_depth: u32,
    ) -> EmuResult<()> {
        self.submit(GpuCommand::UpdateTexture {
            texture,
            mip,
            offset,
            extent,
            data: data.to_vec(),
            row_pitch,
            layer,
            offset_z,
            extent_depth,
        })
    }

    /// Status do Present com superfície (só Vulkan com surface): contadores
    /// de presents ok/erros por estágio e o último erro. `None` quando não
    /// há superfície (headless / backend nulo). O `eprintln` do Rust não
    /// chega ao logcat no Android, então o JNI lê isto e expõe ao app.
    fn present_status(&self) -> Option<String> {
        None
    }

    /// Drena a fila de comandos (usado antes de savestate/screenshot).
    fn flush(&mut self) -> EmuResult<()>;

    /// Redimensiona o swapchain.
    fn resize(&mut self, extent: Extent2D) -> EmuResult<()>;

    /// Lê o frame atual de volta para a CPU (headless / screenshots).
    fn readback(&mut self) -> EmuResult<Vec<u8>>;

    /// Destrói um recurso.
    fn destroy(&mut self, res: GpuResource) -> EmuResult<()>;

    /// Nome do backend ("vulkan", "null").
    fn name(&self) -> &'static str;

    /// Tempos acumulados de perfil (`EMU_PROF=1`); vazio nos demais casos.
    fn prof_timings(&self) -> String {
        String::new()
    }

    /// Paleta P8 corrente do device (256 entradas `PALETTEENTRY` u32,
    /// `peRed | peGreen<<8 | peBlue<<16 | peFlags<<24`). Backends que
    /// convertem P8→RGBA na CPU devem reconverter as texturas P8 já
    /// enviadas. Default: ignora (texturas P8 ficam no placeholder).
    fn set_palette(&mut self, _palette: [u32; 256]) {}

    /// Recria a cadeia de apresentação sobre um novo `ANativeWindow*`
    /// (Android, ACHADO-046): destrói swapchain+`VkSurface` órfãos e
    /// cria novos sobre `window`. Default: backend sem superfície
    /// (headless/nulo) não tem o que recriar.
    fn recreate_surface(&mut self, _window: usize) -> EmuResult<()> {
        Ok(())
    }

    /// A superfície morreu (`surfaceDestroyed`): destrói
    /// swapchain+`VkSurface` e passa a apresentar offscreen até uma
    /// nova superfície chegar via `recreate_surface`. Default: nada.
    fn detach_surface(&mut self) -> EmuResult<()> {
        Ok(())
    }

    /// Pressão de memória (`onTrimMemory`, ACHADO-046): solta caches
    /// reconstruíveis (snapshots de VB etc.). `level` é o do Android.
    /// Default: nada a soltar.
    fn trim_memory(&mut self, _level: i32) {}
}

/// Chave de cache de pipeline: hash do estado de FFP/shaders.
///
/// O backend usa isto para cachear pipelines compilados.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PipelineKey(pub u64);

impl PipelineKey {
    /// Cria uma chave a partir de um hash de estado.
    pub fn from_hash(h: u64) -> Self {
        PipelineKey(h)
    }
}
