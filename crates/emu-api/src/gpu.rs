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
    /// `D3DBLEND_SRCALPHASAT` (11): fator `(f, f, f, 1)`,
    /// `f = min(αsrc, 1 − αdst)` — o Vulkan tem o fator nativo
    /// `SRC_ALPHA_SATURATE` para a cor (o alfa usa `ONE`).
    SrcAlphaSat,
    /// `D3DBLEND_BOTHSRCALPHA` (12): fixa o par de uma vez —
    /// origem `SRCALPHA`, destino `INVSRCALPHA` (o outro fator
    /// configurado é ignorado, como no D3D8).
    BothSrcAlpha,
    /// `D3DBLEND_BOTHINVSRCALPHA` (13): origem `INVSRCALPHA`,
    /// destino `SRCALPHA`.
    BothInvSrcAlpha,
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

/// Estado completo do sampler de um stage (ACHADO-026): filtros
/// MAG/MIN/MIP (`D3DTEXF_*` crus), endereçamento U/V/W
/// (`D3DTADDRESS_*` crus), cor de borda (`D3DTSS_BORDERCOLOR`, ARGB),
/// bias de LOD (`D3DTSS_MIPMAPLODBIAS`, float), nível mip inicial
/// (`D3DTSS_MAXMIPLEVEL`) e anisotropia máxima
/// (`D3DTSS_MAXANISOTROPY`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SamplerState {
    pub mag: u8,
    pub min: u8,
    pub mip: u8,
    pub addr_u: u8,
    pub addr_v: u8,
    pub addr_w: u8,
    pub border_color: u32,
    /// Bits do float do `MIPMAPLODBIAS` (Hash/Eq exatos).
    pub lod_bias_bits: u32,
    pub max_mip_level: u8,
    pub max_anisotropy: u8,
}

impl SamplerState {
    /// Defaults do D3D8: MAG/MIN = POINT (1), MIP = NONE (0),
    /// ADDRESS U/V/W = WRAP (1), borda transparente, sem bias,
    /// anisotropia 1.
    pub const DEFAULT: SamplerState = SamplerState {
        mag: 1,
        min: 1,
        mip: 0,
        addr_u: 1,
        addr_v: 1,
        addr_w: 1,
        border_color: 0,
        lod_bias_bits: 0,
        max_mip_level: 0,
        max_anisotropy: 1,
    };
    pub fn lod_bias(&self) -> f32 {
        f32::from_bits(self.lod_bias_bits)
    }
}

impl Default for SamplerState {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// `sampler_state` padrão do D3D8 (ver [`SamplerState::DEFAULT`]).
pub const SAMPLER_STATE_DEFAULT: SamplerState = SamplerState::DEFAULT;

/// Um stage da cadeia de textura (ACHADO-022): operação e argumentos
/// de cor/alfa (`D3DTOP_*`/`D3DTA_*` crus, com os flags
/// `COMPLEMENT`/`ALPHAREPLICATE` nos bits altos do argumento), o
/// `TEXCOORDINDEX` bruto, o sampler completo e a matriz de textura
/// (`D3DTS_TEXTUREn`) quando `TEXTURETRANSFORMFLAGS` a habilita.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StageState {
    pub color_op: u8,
    pub color_arg1: u32,
    pub color_arg2: u32,
    /// `D3DTSS_COLORARG0` (26): terceiro argumento de
    /// MULTIPLYADD/LERP (default CURRENT=1). Lido do guest na
    /// rodada 2 — antes o backend fixava 1 e o jogo que setava
    /// ARG0 era ignorado em silêncio.
    pub color_arg0: u32,
    pub alpha_op: u8,
    pub alpha_arg1: u32,
    pub alpha_arg2: u32,
    /// `D3DTSS_ALPHAARG0` (27), idem para o canal alfa.
    pub alpha_arg0: u32,
    /// `D3DTSS_RESULTARG` cru (1=CURRENT, 5=TEMP).
    pub result_arg: u32,
    pub texcoord_index: u32,
    pub sampler: SamplerState,
    /// `D3DTSS_TEXTURETRANSFORMFLAGS` cru (0 = DISABLE, 1..4 = COUNT1..4,
    /// 256 = PROJECTED).
    pub transform_flags: u32,
    pub texture_transform: Option<[f32; 16]>,
}

impl Default for StageState {
    /// Defaults do D3D8: COLOROP=MODULATE(4) TEXTURE×CURRENT,
    /// ALPHAOP=SELECTARG1(2) TEXTURE, passthrough, sampler default.
    fn default() -> Self {
        StageState {
            color_op: 4,
            color_arg1: 2,
            color_arg2: 1,
            color_arg0: 1,
            alpha_op: 2,
            alpha_arg1: 2,
            alpha_arg2: 1,
            alpha_arg0: 1,
            result_arg: 1,
            texcoord_index: 0,
            sampler: SamplerState::DEFAULT,
            transform_flags: 0,
            texture_transform: None,
        }
    }
}

/// Fog do D3D8 (ACHADO-023): modos `D3DFOG_*` crus (0=NONE, 1=EXP,
/// 2=EXP2, 3=LINEAR) de tabela (por pixel) e de vértice, cor ARGB e
/// parâmetros. `start`/`end`/`density` chegam como DWORD-float do
/// `SetRenderState`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FogState {
    pub enable: bool,
    pub table_mode: u8,
    pub vertex_mode: u8,
    pub range: bool,
    pub color: u32,
    pub start: f32,
    pub end: f32,
    pub density: f32,
}

impl Default for FogState {
    fn default() -> Self {
        FogState {
            enable: false,
            table_mode: 0,
            vertex_mode: 0,
            range: false,
            color: 0,
            start: 0.0,
            end: 1.0,
            density: 1.0,
        }
    }
}

impl FogState {
    /// Modo efetivo: tabela tem precedência sobre vértice (MSDN
    /// "Fog (Direct3D 8)"); `None` = sem fog.
    pub fn effective_mode(&self) -> Option<u8> {
        if !self.enable {
            return None;
        }
        if self.table_mode != 0 {
            Some(self.table_mode)
        } else if self.vertex_mode != 0 {
            Some(self.vertex_mode)
        } else {
            None
        }
    }

    /// Fator de fog `f` em [0,1] para a profundidade/distância `d`
    /// (espaço de câmera, positivo à frente): a cor final é
    /// `f × cor + (1 − f) × fog_color`. Fórmulas do MSDN:
    /// LINEAR `f = (end − d)/(end − start)`, EXP `f = e^(−density·d)`,
    /// EXP2 `f = e^(−(density·d)²)`.
    pub fn factor(&self, d: f32) -> f32 {
        let d = if d.is_finite() { d.max(0.0) } else { 0.0 };
        let f = match self.effective_mode() {
            Some(3) => {
                let span = self.end - self.start;
                if span.abs() < f32::EPSILON {
                    if d < self.end {
                        1.0
                    } else {
                        0.0
                    }
                } else {
                    (self.end - d) / span
                }
            }
            Some(1) => (-self.density * d).exp(),
            Some(2) => {
                let x = self.density * d;
                (-x * x).exp()
            }
            _ => 1.0,
        };
        if f.is_finite() {
            f.clamp(0.0, 1.0)
        } else {
            1.0
        }
    }
}

/// Estado de stencil (ACHADO-025): ops `D3DSTENCILOP_*` e função
/// `D3DCMP_*` crus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StencilState {
    pub enable: bool,
    pub fail: u8,
    pub zfail: u8,
    pub pass: u8,
    pub func: u8,
    pub reference: u32,
    pub mask: u32,
    pub write_mask: u32,
}

impl Default for StencilState {
    fn default() -> Self {
        StencilState {
            enable: false,
            fail: 1,
            zfail: 1,
            pass: 1,
            func: 8,
            reference: 0,
            mask: 0xffff_ffff,
            write_mask: 0xffff_ffff,
        }
    }
}

/// Estados de rasterização/depth/blend-op por draw (ACHADO-025).
/// `z_enable`/`z_write`/`cull_mode` são `Option`: `None` = o jogo
/// nunca setou o render state e o backend mantém a regra histórica
/// (depth por FVF, sem culling — a winding dos FVFs não foi validada
/// contra o padrão D3D, e ligar o default CCW às cegas pode esconder
/// o mundo; ver docs/roadmap-fase3.md). Setado explicitamente, o
/// estado é honrado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RasterState {
    pub z_enable: Option<bool>,
    pub z_write: Option<bool>,
    /// `D3DCMP_*` cru (default LESSEQUAL=4).
    pub z_func: u8,
    /// `D3DCULL_*` cru (1=NONE, 2=CW, 3=CCW) quando setado.
    pub cull_mode: Option<u8>,
    /// `D3DFILL_*` cru (1=POINT, 2=WIREFRAME, 3=SOLID).
    pub fill_mode: u8,
    /// `D3DRS_COLORWRITEENABLE` (R=1, G=2, B=4, A=8).
    pub color_write: u8,
    /// `D3DBLENDOP_*` cru (1=ADD, 2=SUBTRACT, 3=REVSUBTRACT, 4=MIN, 5=MAX).
    pub blend_op: u8,
    /// `D3DRS_ZBIAS` cru.
    pub zbias: i32,
    pub stencil: StencilState,
}

impl Default for RasterState {
    fn default() -> Self {
        RasterState {
            z_enable: None,
            z_write: None,
            z_func: 4,
            cull_mode: None,
            fill_mode: 3,
            color_write: 0x0f,
            blend_op: 1,
            zbias: 0,
            stencil: StencilState::default(),
        }
    }
}

/// Uma luz `D3DLIGHT8` decodificada (ACHADO-027). `kind` é o
/// `D3DLIGHTTYPE` cru (1=POINT, 2=SPOT, 3=DIRECTIONAL); posição e
/// direção em espaço de mundo, como o D3D8 define.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    pub kind: u32,
    pub diffuse: [f32; 4],
    pub specular: [f32; 4],
    pub ambient: [f32; 4],
    pub position: [f32; 3],
    pub direction: [f32; 3],
    pub range: f32,
    pub falloff: f32,
    pub attenuation: [f32; 3],
    pub theta: f32,
    pub phi: f32,
}

/// `D3DMATERIAL8` decodificado.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Material {
    pub diffuse: [f32; 4],
    pub ambient: [f32; 4],
    pub specular: [f32; 4],
    pub emissive: [f32; 4],
    pub power: f32,
}

impl Default for Material {
    /// Material default do D3D8: difusa e ambiente brancas.
    fn default() -> Self {
        Material {
            diffuse: [1.0; 4],
            ambient: [1.0; 4],
            specular: [0.0; 4],
            emissive: [0.0; 4],
            power: 0.0,
        }
    }
}

/// Estado de iluminação fixed-function por draw (ACHADO-027), só
/// presente quando há luz habilitada e `D3DRS_LIGHTING` ligado —
/// sem isso o caminho histórico (difusa do vértice / branco opaco)
/// fica intacto.
#[derive(Debug, Clone, PartialEq)]
pub struct LightingState {
    /// `D3DRS_AMBIENT` (ARGB).
    pub ambient: u32,
    pub material: Material,
    pub lights: Vec<Light>,
    pub color_vertex: bool,
    pub normalize_normals: bool,
    pub specular_enable: bool,
    pub local_viewer: bool,
    /// Fontes de cor `D3DMCS_*` (0=MATERIAL, 1=COLOR1, 2=COLOR2).
    pub diffuse_source: u8,
    pub specular_source: u8,
    pub ambient_source: u8,
    pub emissive_source: u8,
    pub world: [f32; 16],
    pub view: [f32; 16],
}

/// Escala de point sprite por distância (ACHADO-028):
/// `size = viewport_height × POINTSIZE × sqrt(1/(A + B·d + C·d²))`,
/// clampado por `POINTSIZE_MIN/MAX` (MSDN "Point Sprites").
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointScale {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub min: f32,
    pub max: f32,
}

/// Programa vs/ps 1.x corrente + constantes (ACHADO-021), só
/// presente quando o jogo instalou um shader criado com função
/// (`pFunc != NULL`); sem isso o draw segue o FFP.
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderState {
    pub vs_tokens: Vec<u32>,
    pub ps_tokens: Vec<u32>,
    pub vs_constants: Vec<(u32, [f32; 4])>,
    pub ps_constants: Vec<(u32, [f32; 4])>,
}

/// Estado fixed-function completo fotografado por draw (Fase 3 do
/// roadmap: ACHADO-021..028). O default reproduz exatamente o
/// comportamento anterior à Fase 3 (stage 0 MODULATE, sem alpha
/// test/fog/stencil, raster histórico, back buffer, viewport do
/// alvo inteiro) — draws sem estado novo não mudam de pixel.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawState {
    /// Alpha test empacotado: bit 0 = `ALPHATESTENABLE`, bits 1..=8 =
    /// `ALPHAREF`, bits 9..=12 = `ALPHAFUNC` (`D3DCMP_*` cru). Mesmo
    /// empacotamento da branch `fix/adreno-regress` (facilita o merge
    /// futuro das duas frentes).
    pub alpha_test: u32,
    /// `D3DRS_TEXTUREFACTOR` (ARGB).
    pub texture_factor: u32,
    pub fog: FogState,
    /// Cadeia de stages ativa (`stage_count` entradas; a cadeia
    /// termina no primeiro `COLOROP = DISABLE`, como no D3D8).
    pub stages: [StageState; 8],
    pub stage_count: u8,
    /// Textura ligada por stage (`SetTexture`); `textures[0]` espelha
    /// o campo `texture` do `Draw`.
    pub textures: [Option<GpuResource>; 8],
    pub raster: RasterState,
    /// Viewport do draw (`SetViewport`); `None` = alvo inteiro.
    pub viewport: Option<Viewport>,
    /// Render target do draw; `None` = back buffer.
    pub render_target: Option<GpuResource>,
    pub lighting: Option<Box<LightingState>>,
    /// Planos de clip do usuário habilitados (`CLIPPLANEENABLE` +
    /// `SetClipPlane`), coeficientes em espaço de mundo.
    pub clip_planes: [Option<[f32; 4]>; 6],
    /// Matriz world (para clip planes/skinning quando não há
    /// iluminação, que já a carrega).
    pub world: Option<[f32; 16]>,
    /// Matriz view corrente (câmera p/ skinning/fog sem iluminação).
    pub view: Option<[f32; 16]>,
    /// `view × projection` (sem WORLD): o clip do caminho skinned
    /// parte da posição já misturada em espaço de mundo
    /// (WORLD/WORLD1..3 aplicados na mistura), então aplicar o
    /// `transform` do draw (WVP, com WORLD) aplicava WORLD duas
    /// vezes quando WORLD ≠ identidade (rodada 2 da Fase 3).
    pub view_proj: Option<[f32; 16]>,
    /// `D3DRS_VERTEXBLEND` cru (0=DISABLE, 1..3 = nº de matrizes−1,
    /// 256=TWEENING) e as matrizes WORLD1..3 para skinning.
    pub vertex_blend: u32,
    pub blend_matrices: [Option<[f32; 16]>; 3],
    /// Tamanho de ponto efetivo (`D3DRS_POINTSIZE` clampado).
    pub point_size: f32,
    pub point_sprite: bool,
    pub point_scale: Option<PointScale>,
    pub shader: Option<Box<ShaderState>>,
}

impl Default for DrawState {
    fn default() -> Self {
        DrawState {
            alpha_test: 0,
            texture_factor: 0xffff_ffff,
            fog: FogState::default(),
            stages: [StageState::default(); 8],
            stage_count: 1,
            textures: [None; 8],
            raster: RasterState::default(),
            viewport: None,
            render_target: None,
            lighting: None,
            clip_planes: [None; 6],
            world: None,
            view: None,
            view_proj: None,
            vertex_blend: 0,
            blend_matrices: [None; 3],
            point_size: 1.0,
            point_sprite: false,
            point_scale: None,
            shader: None,
        }
    }
}

impl DrawState {
    /// `true` se o alpha test está ligado com função ≠ ALWAYS.
    pub fn alpha_test_active(&self) -> bool {
        self.alpha_test & 1 != 0 && (self.alpha_test >> 9) & 0xF != 8
    }
    /// Função/ref do alpha test para a variante de FS.
    pub fn alpha_test_func_ref(&self) -> (u32, u32) {
        if self.alpha_test_active() {
            ((self.alpha_test >> 9) & 0xF, (self.alpha_test >> 1) & 0xFF)
        } else {
            (0, 0)
        }
    }
}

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
        /// Retângulos do `Clear(count, pRects, ...)` (`D3DRECT`
        /// x1,y1,x2,y2); vazio = limpa o viewport corrente (semântica
        /// D3D8 com count=0), ou o alvo inteiro sem viewport.
        rects: Vec<[i32; 4]>,
        /// Alvo do clear; `None` = back buffer.
        render_target: Option<GpuResource>,
        /// Viewport corrente no momento do clear (para count=0).
        viewport: Option<Viewport>,
    },
    /// Define o alvo de renderização (`None` = back buffer). O
    /// estado por draw (`DrawState::render_target`) é a fonte que o
    /// backend diferido usa; este comando mantém o contrato e
    /// sincroniza backends imediatos.
    SetRenderTarget(Option<GpuResource>),
    /// Rampa de gamma (`SetGammaRamp`): 256 entradas × RGB u16.
    SetGammaRamp(Box<[u16; 768]>),
    /// Cópia de retângulo entre superfícies GPU (`CopyRects` quando
    /// origem/destino têm recurso GPU): `dst = None` é o back buffer.
    CopyRect {
        /// `None` = back buffer (ex.: céu do Madagascar copiado do
        /// back buffer para a textura).
        src: Option<GpuResource>,
        src_rect: [u32; 4],
        dst: Option<GpuResource>,
        dst_xy: (u32, u32),
    },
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
        /// Sampler completo do stage 0 (espelha
        /// `state.stages[0].sampler`).
        sampler_state: SamplerState,
        /// Estado fixed-function completo do draw (Fase 3).
        state: DrawState,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fog_linear_exp_exp2() {
        let mut f = FogState {
            enable: true,
            table_mode: 3,
            start: 10.0,
            end: 110.0,
            ..Default::default()
        };
        assert_eq!(f.factor(10.0), 1.0);
        assert_eq!(f.factor(60.0), 0.5);
        assert_eq!(f.factor(110.0), 0.0);
        assert_eq!(f.factor(1000.0), 0.0);
        f.table_mode = 1;
        f.density = 0.01;
        assert!((f.factor(100.0) - (-1.0f32).exp()).abs() < 1e-6);
        f.table_mode = 2;
        assert!((f.factor(100.0) - (-1.0f32).exp()).abs() < 1e-6);
        f.enable = false;
        assert_eq!(f.factor(100.0), 1.0);
        // Vertex mode vale quando a tabela está NONE.
        f.enable = true;
        f.table_mode = 0;
        f.vertex_mode = 3;
        assert_eq!(f.factor(60.0), 0.5);
    }

    #[test]
    fn draw_state_default_e_historico() {
        let d = DrawState::default();
        assert!(!d.alpha_test_active());
        assert_eq!(d.stage_count, 1);
        assert_eq!(d.stages[0].color_op, 4); // MODULATE
        assert_eq!(d.stages[0].sampler, SamplerState::DEFAULT);
        assert_eq!(d.raster.z_func, 4); // LESSEQUAL
        assert_eq!(d.raster.cull_mode, None);
    }
}
