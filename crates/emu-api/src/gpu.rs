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
#[derive(Debug, Clone, Copy, PartialEq)]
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

/// `depth_state` padrão do D3D8 empacotado: bit 0 = `D3DRS_ZENABLE`,
/// bit 1 = `D3DRS_ZWRITEENABLE`, bits 2–5 = `D3DRS_ZFUNC` (`D3DCMP_*`
/// cru: 1=NEVER, 2=LESS, 3=EQUAL, 4=LESSEQUAL, 5=GREATER, 6=NOTEQUAL,
/// 7=GREATEREQUAL, 8=ALWAYS). Default: Z ligado, escrita ligada,
/// LESSEQUAL.
pub const DEPTH_STATE_DEFAULT: u32 = 1 | (1 << 1) | (4 << 2);

/// `stage0_state` padrão do D3D8 empacotado: COLOROP (bits 0–3),
/// COLORARG1 (4–6), COLORARG2 (7–9), ALPHAOP (10–13), ALPHAARG1
/// (14–16), ALPHAARG2 (17–19) — valores `D3DTOP_*`/`D3DTA_*` crus do
/// `SetTextureStageState` do stage 0. Default: COLOROP=MODULATE(4),
/// COLORARG1=TEXTURE(2), COLORARG2=CURRENT(1), ALPHAOP=SELECTARG1(2),
/// ALPHAARG1=TEXTURE(2), ALPHAARG2=CURRENT(1).
pub const STAGE0_STATE_DEFAULT: u32 = 4 | (2 << 4) | (1 << 7) | (2 << 10) | (2 << 14) | (1 << 17);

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
        /// Retângulo limpo `(left, top, right, bottom)` no alvo
        /// corrente; `None` = alvo inteiro. No D3D8, `Clear` com
        /// `count=0` limpa só o viewport corrente e com retângulos
        /// limpa só eles — o passe de sombra do Madagascar limpa
        /// branco num viewport 512×512 sobre o back buffer e copia o
        /// resultado p/ a textura de sombra (`CopyRects`); limpar a
        /// tela inteira apagava o céu do passe principal.
        rect: Option<(i32, i32, i32, i32)>,
    },
    /// `CopyRects` entre superfícies GPU: copia retângulos da fonte
    /// (`None` = back buffer, `Some` = textura) p/ o destino, cada um
    /// como `((left, top, right, bottom), (dst_x, dst_y))`. Executa
    /// na ordem do frame, depois dos draws pendentes da fonte.
    CopyRects {
        src: Option<GpuResource>,
        dst: Option<GpuResource>,
        rects: Vec<((i32, i32, i32, i32), (i32, i32))>,
    },
    /// Define o alvo de renderização: `Some(textura)` renderiza para a
    /// textura (superfície de `CreateTexture` com
    /// `D3DUSAGE_RENDERTARGET`/`CreateRenderTarget`), que depois pode ser
    /// amostrada como textura comum (shadow map, reflexo, pós-processo);
    /// `None` volta ao back buffer. Clear/Draw seguintes valem só para o
    /// alvo corrente — um Clear num alvo não apaga o conteúdo nem os
    /// draws de outro.
    SetRenderTarget(Option<GpuResource>),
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
        /// Estado de depth empacotado (ver `DEPTH_STATE_DEFAULT`):
        /// ZENABLE/ZWRITEENABLE/ZFUNC dos render states em vigor no
        /// Draw. Sem honrar o ZWRITEENABLE, passes que o jogo desenha
        /// sem escrever depth (sombras projetadas, céu) envenenam o
        /// depth buffer e os draws de fundo tardios (céu/chão, z≈1)
        /// falham no teste — o clear branco aparece no lugar.
        depth_state: u32,
        /// Ops do stage 0 empacotadas (ver `STAGE0_STATE_DEFAULT`):
        /// COLOROP/ALPHAOP + args. Sem honrar o ALPHAOP, o alfa do
        /// fragmento era sempre o do texel — céu com alfa na difusa
        /// (SELECTARG2) e sombra com cor=TFACTOR saíam errados.
        stage0_state: u32,
        /// Alpha test empacotado: bit 0 = `D3DRS_ALPHATESTENABLE`,
        /// bits 1–8 = `D3DRS_ALPHAREF`, bits 9–12 = `D3DRS_ALPHAFUNC`
        /// (`D3DCMP_*` cru). Sem o discard, cards alfa-testados
        /// escreviam depth nas partes invisíveis e apagavam o fundo
        /// (céu/chão do Madagascar atrás do clear branco).
        alpha_test_state: u32,
        /// `D3DRS_TEXTUREFACTOR` (ARGB) em vigor no Draw.
        texture_factor: u32,
        /// Matriz de textura do stage 0 (`D3DTS_TEXTURE0`) + flags
        /// (`D3DTSS_TEXTURETRANSFORMFLAGS`: COUNT1..4 nos bits 0–2,
        /// PROJECTED=256) quando as flags ≠ DISABLE; `None` = sem
        /// transform de textura. É o mapeamento projetivo da sombra:
        /// sem ela a coordenada gerada (posição em espaço de câmera)
        /// amostava o shadow map com wrap e pintava o chão de preto.
        texture_transform: Option<([f32; 16], u32)>,
        /// Viewport em vigor no Draw (`SetViewport`). O backend diferido
        /// aplica por draw: os passes de sombra do Madagascar usam
        /// viewport 122×122/128×128 e, sem isto, rasterizavam em tela
        /// cheia por cima da cena. `None` = alvo inteiro. Draws XYZRHW
        /// ignoram (coordenadas já são de tela).
        viewport: Option<Viewport>,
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
