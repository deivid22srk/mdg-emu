//! Backend Vulkan real (Vulkan 1.1 core + WSI), via `ash`.
//!
//! Fluxo atual (M0): criar instância/dispositivo/fila, criar a superfície
//! (`VK_KHR_xlib_surface`) ou operar offscreen, e limpar + apresentar / ler de
//! volta. O pipeline fixo é adicionado nos marcos seguintes; o trait
//! [`GpuBackend`] é o contrato que a camada D3D8 consome.

#![deny(unsafe_op_in_unsafe_fn)]

use std::collections::{HashMap, HashSet};
use std::ffi::CStr;

use ash::{vk, Entry, Instance};
use emu_api::gpu::{
    Blend, BufferDesc, BufferUsage, ClearColor, Extent2D, GpuBackend, GpuCommand, GpuPipeline,
    GpuResource, PipelineKey, Primitive, TextureDesc, TextureFormat, Viewport, DEPTH_STATE_DEFAULT,
    SAMPLER_STATE_DEFAULT, STAGE0_STATE_DEFAULT,
};
use emu_api::{EmuError, EmuResult};

use crate::spirv;

/// Alocador free-list simples (estilo VMA, só CPU — sem Vulkan) sobre um
/// intervalo `[0, capacity)`: blocos ordenados por offset, first-fit com
/// alinhamento, split do resto e coalescência de vizinhos livres no
/// `free`. Usado hoje pelo anel de staging (buffers HOST_VISIBLE
/// temporários); buffers de recurso (VB/IB de jogo, texturas) seguem com
/// alocação dedicada — ver o relatório do agente de texturas/memória.
struct FreeBlock {
    offset: u64,
    size: u64,
    free: bool,
}

struct FreeListAllocator {
    blocks: Vec<FreeBlock>,
    capacity: u64,
}

impl FreeListAllocator {
    fn new(capacity: u64) -> Self {
        Self {
            blocks: if capacity > 0 {
                vec![FreeBlock {
                    offset: 0,
                    size: capacity,
                    free: true,
                }]
            } else {
                Vec::new()
            },
            capacity,
        }
    }

    fn capacity(&self) -> u64 {
        self.capacity
    }

    #[allow(dead_code)] // usado pelos testes do alocador
    fn free_bytes(&self) -> u64 {
        self.blocks.iter().filter(|b| b.free).map(|b| b.size).sum()
    }

    /// Aloca `size` bytes com alinhamento `align` (potência de 2);
    /// devolve o offset ou `None` se nenhum bloco livre serve.
    fn alloc(&mut self, size: u64, align: u64) -> Option<u64> {
        if size == 0 || !align.is_power_of_two() {
            return None;
        }
        for i in 0..self.blocks.len() {
            if !self.blocks[i].free {
                continue;
            }
            let start = self.blocks[i].offset.next_multiple_of(align);
            let end = start.checked_add(size)?;
            let block_end = self.blocks[i].offset + self.blocks[i].size;
            if end > block_end {
                continue;
            }
            let old_off = self.blocks[i].offset;
            let mut parts: Vec<FreeBlock> = Vec::new();
            if start > old_off {
                parts.push(FreeBlock {
                    offset: old_off,
                    size: start - old_off,
                    free: true,
                });
            }
            parts.push(FreeBlock {
                offset: start,
                size,
                free: false,
            });
            if end < block_end {
                parts.push(FreeBlock {
                    offset: end,
                    size: block_end - end,
                    free: true,
                });
            }
            let n_old = 1;
            let new_parts: Vec<FreeBlock> = parts;
            self.blocks.splice(i..i + n_old, new_parts);
            return Some(start);
        }
        None
    }

    /// Libera o bloco que começa em `offset` (false se inválido/já livre),
    /// coalescendo com os vizinhos livres.
    fn free(&mut self, offset: u64) -> bool {
        let Some(i) = self.blocks.iter().position(|b| b.offset == offset) else {
            return false;
        };
        if self.blocks[i].free {
            return false;
        }
        self.blocks[i].free = true;
        // Coalesce com o seguinte.
        if i + 1 < self.blocks.len() && self.blocks[i + 1].free {
            let sz = self.blocks[i + 1].size;
            self.blocks[i].size += sz;
            self.blocks.remove(i + 1);
        }
        // Coalesce com o anterior.
        if i > 0 && self.blocks[i - 1].free {
            let sz = self.blocks[i].size;
            self.blocks[i - 1].size += sz;
            self.blocks.remove(i);
        }
        true
    }
}

/// Anel de staging persistente: UM buffer host-visible mapeado uma vez,
/// fatiado pelo `FreeListAllocator`. Slots só voltam ao free-list quando
/// o fence do submit que os leu sinaliza (`wait_pending` recolhe
/// `pending_frees`) — reaproveita a aposentadoria existente, adaptada:
/// aqui a espera só acontece quando não há slot livre (wrap/anel cheio),
/// nunca a cada upload.
struct StagingRing {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    size: u64,
    /// Ponteiro do mapeamento persistente (como `scratch_mapped`: usize).
    mapped: usize,
    alloc: FreeListAllocator,
    /// Slots já submetidos aguardando o fence para voltar ao free-list.
    pending_frees: Vec<u64>,
}

/// Empréstimo de staging de um upload: slot do anel ou buffer dedicado
/// (fallback quando o anel não pôde ser criado/crescer — caminho antigo).
enum StagingLease {
    Ring {
        offset: u64,
        size: u64,
    },
    Owned {
        buffer: vk::Buffer,
        memory: vk::DeviceMemory,
        ptr: usize,
    },
}

/// Um buffer real no device (host-visible, para `UpdateBuffer` copiar).
struct VkBuffer {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    size: vk::DeviceSize,
    /// Mapping persistente (endereço base, 0 = não mapeado): snapshots
    /// e scans de IB leem daqui sem map/unmap por chamada.
    mapped_base: usize,
}

/// Alocação do UBO dinâmico da world_view (set 1): par (buffer mapeado
/// persistentemente, descriptor set só deste buffer — range 64).
struct UboAlloc {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    set: vk::DescriptorSet,
    size: u64,
    mapped: usize,
}

/// Uma textura real no device: imagem + memória + view + descriptor set
/// (sampler combinado, atualizado na criação e válido enquanto a imagem
/// existir — o layout é sempre `SHADER_READ_ONLY_OPTIMAL` fora das
/// cópias de upload).
struct VkTexture {
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
    descriptor_set: vk::DescriptorSet,
    /// Pool dono do `descriptor_set` (liberado no destroy via
    /// `free_descriptor_sets`; pools têm `FREE_DESCRIPTOR_SET`).
    descriptor_pool: vk::DescriptorPool,
    /// Variantes do descriptor set por `sampler_state` (o set principal
    /// é o do estado padrão): o sampler combinado vive no set, então
    /// cada estado MAG/MIN/ADDRESS pedido pelo jogo ganha um set próprio
    /// sobre a mesma view, criado sob demanda no primeiro draw.
    descriptor_variants: HashMap<u32, (vk::DescriptorSet, vk::DescriptorPool)>,
    /// Formato D3D original (para a conversão na CPU em `update_texture`).
    format: TextureFormat,
    /// Formato Vulkan da imagem (o da conversão, se houver).
    vk_format: vk::Format,
    extent: Extent2D,
    /// Layout corrente (para as barreiras do upload).
    layout: vk::ImageLayout,
    /// Tipo da imagem (2D, cubo ou volume 3D) — decide o FS e o
    /// formato do atributo de texcoord no pipeline.
    kind: TextureKind,
    /// Profundidade da imagem 3D (nº de fatias; 1 para 2D/cubo).
    depth: u32,
    /// Nº de níveis mip da imagem (1 = só nível 0).
    levels: u32,
    /// Dados-fonte retidos por (mip, layer) das texturas P8 — p/
    /// reconversão quando a paleta muda (`set_palette`). Só P8 2D/cubo.
    host_p8: std::collections::HashMap<(u32, u32), (Vec<u8>, u32, Extent2D, (u32, u32))>,
    /// Níveis pedidos no desc (1 = jogo só sobe o nível 0).
    desc_levels: u32,
    /// Cadeia mip gerada na CPU a partir do nível 0 (texturas de nível
    /// único): `true` depois da primeira geração.
    mip_generated: bool,
    /// A imagem aceita `COLOR_ATTACHMENT` (formato 2D não-comprimido
    /// com o feature no device): pode ser alvo de `SetRenderTarget`.
    rt_capable: bool,
    /// Nasceu com `TextureUsage::RenderTarget`: 1 nível mip só (o
    /// sampler usa `maxLod=15`; mips gerados na CPU a partir de upload
    /// ficariam velhos após renderizar no nível 0) e sem geração de
    /// cadeia mip no upload.
    rt_desc: bool,
    /// Já foi renderizada como alvo: cor/depth têm conteúdo definido
    /// (passes seguintes sem Clear usam `LOAD`).
    rt_rendered: bool,
    /// View de 1 nível (mip 0) p/ framebuffer + framebuffer/depth
    /// próprios do alvo, criados sob demanda no 1º passe offscreen.
    rt_view: Option<vk::ImageView>,
    rt_framebuffer: Option<vk::Framebuffer>,
    rt_depth_image: Option<vk::Image>,
    rt_depth_memory: Option<vk::DeviceMemory>,
    rt_depth_view: Option<vk::ImageView>,
}

/// Um segmento de passe entre trocas de alvo (`SetRenderTarget`): o
/// backend diferido acumula Clear+draws por alvo e executa os
/// segmentos em ordem no `Present`/`readback`. Sem isto, o Clear do
/// passe de sombra (branco) apagava os draws do passe principal já
/// enfileirados — o céu do Madagascar sumia atrás do clear.
struct PassSegment {
    /// `None` = back buffer (`rt_image`); `Some` = textura alvo.
    target: Option<GpuResource>,
    clear: Option<ClearColor>,
    depth_clear: Option<f32>,
    stencil_clear: Option<u32>,
    /// Clears parciais (retângulo menor que o alvo) no início do
    /// segmento, na ordem: `(rect, cor, depth, stencil)`. Executam
    /// com `cmd_clear_attachments` sobre o conteúdo preservado
    /// (LOAD) — o clear branco 512×512 do passe de sombra não apaga
    /// o resto do back buffer.
    clear_rects: Vec<((i32, i32, i32, i32), Option<ClearColor>, Option<f32>, Option<u32>)>,
    draws: Vec<PendingDraw>,
}

/// Operação diferida do frame, na ordem em que o jogo pediu.
enum FrameOp {
    Pass(PassSegment),
    /// `CopyRects` GPU (back buffer ↔ textura): o passe de sombra
    /// copia a região renderizada do back buffer p/ a textura que o
    /// passe principal amostra.
    Copy {
        src: Option<GpuResource>,
        dst: Option<GpuResource>,
        rects: Vec<((i32, i32, i32, i32), (i32, i32))>,
    },
}

/// Tipo de textura no backend: decide o tipo da imagem Vulkan, o tipo
/// da view e o fragment shader que amostra (`textured_fs` para 2D,
/// `cube_fs` para cubo, `volume_fs` para 3D). Cubos e volumes usam
/// coordenada de textura `vec3`; 2D usa `vec2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum TextureKind {
    TwoD,
    Cube,
    Volume,
}

/// Um draw enfileirado entre `BeginScene` e `Present`: o backend só
/// grava o comando no frame do `Present` (ou do `readback`).
struct PendingDraw {
    vb: GpuResource,
    /// Snapshot dos bytes do VB no momento do Draw (o jogo — RenderWare
    /// — reutiliza/sobrescreve o VB dinâmico entre o Draw e o Present;
    /// o backend transformava os vértices só no Present, lendo o VB já
    /// sobrescrito, e todos os draws 2D usavam os vértices do último
    /// write. O snapshot congela o conteúdo do Draw, como o D3D8 real).
    /// Compartilhado via `Rc` com o cache de snapshots do backend: draws
    /// repetidos do mesmo VB (sem `UpdateBuffer` entre eles) não copiam
    /// os bytes de novo. `None` = a cópia no submit falhou; o `Present`
    /// lê o VB vivo (fallback antigo).
    vb_snapshot: Option<std::rc::Rc<Vec<u8>>>,
    /// Intervalo `[start, end)` dos bytes do snapshot que este draw usa
    /// de fato (não-indexado: `[first_vertex, first_vertex+vertex_count)`
    /// em vértices; indexado: `[min_guest, max_guest]` derivado do IB).
    /// `first_vertex`/`vertex_offset` já foram ajustados para este
    /// intervalo (`first_vertex` vira 0 no não-indexado fatiado;
    /// `vertex_offset` vira `voff - start_guest` no indexado), então o
    /// `prepara_vertices` só transforma o intervalo, não o VB inteiro.
    vb_range: (usize, usize),
    ib: Option<GpuResource>,
    texture: Option<GpuResource>,
    blend: (bool, Blend, Blend),
    vertex_count: u32,
    first_vertex: u32,
    first_index: u32,
    vertex_offset: i32,
    index_format: u32,
    /// Matriz combinada world × view × projection (row-major) para
    /// vértices não-transformados (FVF 0x102); `None` = pré-transformados
    /// (FVF 0x144). O backend aplica a matriz na CPU em
    /// `prepara_vertices`.
    transform: Option<[f32; 16]>,
    /// Matriz world × view (row-major) para a geração de coordenadas
    /// de textura do stage 0; `None` = TCI passthrough.
    world_view: Option<[f32; 16]>,
    /// Valor bruto do `D3DTSS_TEXCOORDINDEX` do stage 0 (0 = passthrough;
    /// o modo TCI vive nos bits 16+).
    texcoord_index: u32,
    /// `D3DRS_LOCALVIEWER` (só importa para o vetor de reflexão).
    local_viewer: bool,
    sampler_state: u32,
    /// Depth empacotado (ZENABLE/ZWRITEENABLE/ZFUNC; ver
    /// `DEPTH_STATE_DEFAULT` no emu-api).
    depth_state: u32,
    stage0_state: u32,
    alpha_test_state: u32,
    texture_factor: u32,
    texture_transform: Option<([f32; 16], u32)>,
    viewport: Option<Viewport>,
    primitive: Primitive,
    fvf: u32,
    stride: u32,
}

/// FVF do primeiro formato suportado: XYZRHW + DIFFUSE + TEX1
/// (16 + 4 + 8 = 28 bytes por vértice). Outros FVFs são ignorados com
/// contador (ver `draws_skipped_fvf`).
const FVF_XYZRHW_DIFFUSE_TEX1: u32 = 0x144;

/// FVF dos draws UP do jogo: XYZ + TEX1 (12 + 8 = 20 bytes por
/// vértice), vértices não-transformados. Não tem pipeline próprio: o
/// backend expande cada vértice para o layout 0x144 em
/// `prepara_vertices` (posição transformada pela matriz + difusa
/// branca + UV) e usa o pipeline 0x144.
const FVF_XYZ_TEX1: u32 = 0x102;

/// FVF XYZ + DIFFUSE + TEX1 (12 + 4 + 8 = 24 bytes por vértice),
/// vértices não-transformados com cor difusa real (geometria 3D do
/// Antz). Como o 0x102, não tem pipeline próprio: o backend expande
/// cada vértice para o layout 0x144 em `prepara_vertices` (posição
/// transformada pela matriz + difusa preservada + UV).
const FVF_XYZ_DIFFUSE_TEX1: u32 = 0x142;

/// FVF XYZ + NORMAL + DIFFUSE + TEX1 (12 + 12 + 4 + 8 = 36 bytes por
/// vértice) — os personagens do Antz (RenderWare) usam normal; o backend
/// descarta a normal e expande para o layout 0x144 em
/// `prepara_vertices`, como o 0x142. Sem ele, os draws dos personagens
/// (com a textura do Z) são descartados e as formigas somem.
const FVF_XYZ_NORMAL_DIFFUSE_TEX1: u32 = 0x152;

/// FVF XYZ + NORMAL + TEX1 (12 + 12 + 8 = 32 bytes por vértice) — a
/// geometria do MUNDO do Antz (RenderWare: pista/cenário). Sem difusa
/// (a cor vem da luz/material — o backend não faz iluminação, então usa
/// branco opaco, como o 0x102, e a textura dá a cor). O backend descarta
/// a normal e expande para o layout 0x144 em `prepara_vertices`, como o
/// 0x102/0x142/0x152. Sem ele, os draws do mundo são descartados ("FVF
/// 0x112 sem pipeline") e a corrida fica com o mundo preto — só o kart
/// (0x152) aparece. (racefix3.)
const FVF_XYZ_NORMAL_TEX1: u32 = 0x112;

/// FVF XYZRHW + TEX1 (16 + 8 = 24 bytes por vértice) — os quads do
/// vídeo do Bob Esponja (o player Bink divide o frame 800×600 em 12
/// tiles 256×256 e desenha cada um como triangle strip com este FVF,
/// sem difusa). Vértices pré-transformados, como o 0x144: o backend
/// expande cada vértice para o layout 0x144 em `prepara_vertices`
/// (posição tela→NDC + difusa branca opaca + UV) e usa o pipeline
/// 0x144. Sem ele, os draws do vídeo são descartados ("FVF 0x0104 sem
/// pipeline") e a tela fica preta apesar de draws>0.
const FVF_XYZRHW_TEX1: u32 = 0x104;

/// Como o backend se apresenta.
#[derive(Debug, Clone, Copy)]
pub enum SurfaceKind {
    /// Sem superfície: renderiza offscreen e lê de volta.
    Headless,
    /// X11 sobre Xlib: `(Display*, Window)`.
    Xlib { display: usize, window: u64 },
    /// Android: `ANativeWindow*` (opaco).
    Android { window: usize },
}

/// Configuração de criação.
#[derive(Debug, Clone)]
pub struct VulkanConfig {
    pub surface: SurfaceKind,
    pub width: u32,
    pub height: u32,
    /// Caminho de um driver Vulkan personalizado (pacote AdrenoTools/Turnip,
    /// `.so` já extraído) — só faz efeito no Android. `None` = driver do
    /// sistema, comportamento de sempre. Ver `android_driver.rs`.
    pub driver_path: Option<String>,
    /// Caminho do arquivo do `VkPipelineCache` persistente: carregado no
    /// init (se existir) e regravado no `Drop` (só se o cache foi usado).
    /// O formato é opaco do driver — ele pode invalidar/corromper um cache
    /// velho, e o load trata isso ignorando o arquivo. `None` = cache em
    /// memória apenas (sem disco). O JNI/app pode passar depois; o backend
    /// não depende disso para funcionar.
    pub pipeline_cache_path: Option<String>,
}

/// Capacidades do physical device escolhido, consultadas UMA vez no init
/// (`vkGetPhysicalDeviceFeatures2` + `vkGetPhysicalDeviceFormatProperties2`,
/// ambos core em Vulkan 1.1 — nenhuma extensão nova). Consumidores:
/// - o agente de texturas comprimidas usa `supports_bc`/`supports_astc`
///   (e `supported_compressed_formats`) para decidir se sobe BC/ASTC nativo
///   ou descompacta na CPU — ver os campos em `VulkanGpu`;
/// - `sampler_anisotropy`/`multi_viewport`/`fragment_stores_and_atomics`
///   ficam registrados para features futuras (nenhum caminho atual os usa).
#[derive(Debug, Clone)]
pub struct DeviceCapabilities {
    /// `VkPhysicalDeviceProperties::vendor_id` (ex.: 0x5143 = Qualcomm).
    pub vendor_id: u32,
    /// `VkPhysicalDeviceProperties::apiVersion` do device (já validado
    /// `>= 1.1` no init — abaixo disso o backend nem sobe).
    pub api_version: u32,
    pub texture_compression_bc: bool,
    pub texture_compression_astc_ldr: bool,
    pub texture_compression_etc2: bool,
    pub sampler_anisotropy: bool,
    pub multi_viewport: bool,
    pub fragment_stores_and_atomics: bool,
    /// Extensões de device anunciadas (`vkEnumerateDeviceExtensionProperties`).
    pub extensions: std::collections::HashSet<String>,
    /// Formatos comprimidos com `SAMPLED_IMAGE` no tiling OPTIMAL.
    pub supported_compressed_formats: Vec<vk::Format>,
}

impl DeviceCapabilities {
    /// BCn utilizável como textura amostrada: feature ligada E ao menos um
    /// formato BC com suporte OPTIMAL (a feature sozinha não garante cada
    /// formato; a interseção é o que o agente ASTC deve consumir).
    pub fn supports_bc(&self) -> bool {
        self.texture_compression_bc
            && self
                .supported_compressed_formats
                .iter()
                .any(|f| BC_FORMATS.contains(f))
    }

    /// ASTC LDR utilizável como textura amostrada (idem `supports_bc`).
    pub fn supports_astc(&self) -> bool {
        self.texture_compression_astc_ldr
            && self
                .supported_compressed_formats
                .iter()
                .any(|f| ASTC_FORMATS.contains(f))
    }

    pub fn has_extension(&self, name: &str) -> bool {
        self.extensions.contains(name)
    }
}

/// Decisão BCn→ASTC a partir das capabilities sondadas no init:
/// ASTC 4×4 UNORM amostrável + feature ASTC LDR, e BC1/BC2/BC3 não
/// utilizáveis (feature BC desligada ou qualquer um dos três formatos
/// sem `SAMPLED_IMAGE` OPTIMAL). Com BCn completo o caminho atual
/// (decode BGRA) é mantido intacto.
fn bc_use_astc_caps(caps: &DeviceCapabilities) -> bool {
    let has = |f: vk::Format| caps.supported_compressed_formats.contains(&f);
    let bc123 = caps.texture_compression_bc
        && has(vk::Format::BC1_RGB_UNORM_BLOCK)
        && has(vk::Format::BC2_UNORM_BLOCK)
        && has(vk::Format::BC3_UNORM_BLOCK);
    let astc_ok = caps.texture_compression_astc_ldr && has(vk::Format::ASTC_4X4_UNORM_BLOCK);
    // Gancho de teste/debug (`EMU_FORCE_ASTC_BC=1`): força o caminho ASTC
    // mesmo em device com BCn, p/ validar os blocos em hardware real.
    let forced = std::env::var_os("EMU_FORCE_ASTC_BC").is_some();
    astc_ok && (!bc123 || forced)
}

/// Rótulo do caminho de textura comprimida p/ `driver_status`/log.
fn bc_tex_path_label(caps: &DeviceCapabilities) -> &'static str {
    if bc_use_astc_caps(caps) {
        "ASTC(transcode BCn->ASTC4x4 CPU)"
    } else if caps.supports_astc() && caps.supports_bc() {
        "BGRA-decode(BCn presente, caminho historico)"
    } else if caps.supports_bc() {
        "BGRA-decode(BCn presente, ASTC ausente)"
    } else if caps.supports_astc() {
        "BGRA-decode(sem ASTC4x4 utilizavel)"
    } else {
        "BGRA-decode(so fallback)"
    }
}

/// Formatos BC sondados no init (BC1–BC7, UNORM; BC6H nos dois sabores).
const BC_FORMATS: &[vk::Format] = &[
    vk::Format::BC1_RGB_UNORM_BLOCK,
    vk::Format::BC1_RGBA_UNORM_BLOCK,
    vk::Format::BC2_UNORM_BLOCK,
    vk::Format::BC3_UNORM_BLOCK,
    vk::Format::BC4_UNORM_BLOCK,
    vk::Format::BC4_SNORM_BLOCK,
    vk::Format::BC5_UNORM_BLOCK,
    vk::Format::BC5_SNORM_BLOCK,
    vk::Format::BC6H_UFLOAT_BLOCK,
    vk::Format::BC6H_SFLOAT_BLOCK,
    vk::Format::BC7_UNORM_BLOCK,
];

/// Formatos ASTC sondados no init (LDR, UNORM + sRGB nos tamanhos comuns).
const ASTC_FORMATS: &[vk::Format] = &[
    vk::Format::ASTC_4X4_UNORM_BLOCK,
    vk::Format::ASTC_5X5_UNORM_BLOCK,
    vk::Format::ASTC_6X6_UNORM_BLOCK,
    vk::Format::ASTC_8X8_UNORM_BLOCK,
    vk::Format::ASTC_10X10_UNORM_BLOCK,
    vk::Format::ASTC_12X12_UNORM_BLOCK,
    vk::Format::ASTC_4X4_SRGB_BLOCK,
    vk::Format::ASTC_5X5_SRGB_BLOCK,
    vk::Format::ASTC_6X6_SRGB_BLOCK,
    vk::Format::ASTC_8X8_SRGB_BLOCK,
    vk::Format::ASTC_10X10_SRGB_BLOCK,
    vk::Format::ASTC_12X12_SRGB_BLOCK,
];

/// Backend Vulkan.
pub struct VulkanGpu {
    _entry: Entry,
    instance: Instance,
    physical: vk::PhysicalDevice,
    device: ash::Device,
    queue: vk::Queue,
    queue_family: u32,

    /// Buffers reais (`GpuResource` → `vk::Buffer` + memória).
    buffers: HashMap<GpuResource, VkBuffer>,
    /// Cache de snapshots de VB por (buffer, versão): a cópia do VB no
    /// momento do Draw (`PendingDraw::vb_snapshot`) era refeita — map +
    /// cópia do buffer INTEIRO + alloc — a cada draw, mesmo para VBs
    /// estáticos redesenhados centenas de vezes por frame. A versão
    /// (`vb_versions`) incrementa a cada `UpdateBuffer`, que também
    /// derruba a entrada do cache. Teto de ~128 MiB: ao passar, limpa tudo
    /// (a próxima passada recopia sob demanda).
    vb_snapshots: HashMap<GpuResource, HashMap<(u64, usize, usize), std::rc::Rc<Vec<u8>>>>,
    vb_versions: HashMap<GpuResource, u64>,
    vb_snapshot_bytes: usize,
    /// Perfil opcional (`EMU_PROF=1`): tempos acumulados (ns) de snapshot de
    /// VB, `prepara_vertices`, `record_and_submit_frame` e espera de fence.
    prof: bool,
    prof_snapshot_ns: u64,
    /// Diagnóstico de snapshot: chamadas, acertos de cache, bytes copiados.
    snap_calls: u64,
    snap_hits: u64,
    snap_bytes_total: u64,
    /// Draws efetivamente registrados no record.
    record_draws: u64,
    /// Frames gravados (`record_and_submit_frame` — 1 por Present, com
    /// ou sem superfície; o `present_ok` só conta o caminho com surface).
    frame_seq: u64,
    /// Texturas já despejadas por `EMU_TEXDUMP` (só o nível 0, uma vez).
    texdump_done: std::collections::HashSet<u32>,
    /// Chaves varridas pelo filtro do evict de snapshots (diagnóstico).
    evict_scanned: u64,
    prof_prepara_ns: u64,
    prof_record_ns: u64,
    prof_wait_ns: u64,
    prof_resolve_ns: u64,
    /// Paleta P8 corrente do device (ver `set_palette`).
    current_palette: [u32; 256],
    palette_set: bool,
    /// Fusão de draws consecutivos (ver record loop); `EMU_NO_MERGE=1` desliga p/ A/B.
    merge_draws: bool,
    prof_cmd_ns: u64,
    prof_submit_ns: u64,
    /// Split do cmd: setup (reset/begin/renderpass/barreiras ate o loop)
    /// e loop de record (binds+draws por draw).
    prof_cmdsetup_ns: u64,
    prof_recordloop_ns: u64,
    /// vkQueueSubmit em si (dentro do prof_submit_ns).
    prof_queue_submit_ns: u64,
    /// Chamadas de bind por tipo + de draw no loop de record.
    binds_pipe: u64,
    binds_set: u64,
    binds_vb: u64,
    binds_ib: u64,
    draw_calls_rec: u64,
    /// Split do recloop: segmento de binds+push e segmento de draws.
    prof_binds_ns: u64,
    prof_draws_ns: u64,
    binds_set0: u64,
    binds_set1: u64,
    /// Sub-tempos finos: scan de faixa do VB (`draw_vb_range` no submit)
    /// e lookup/criação de pipeline no record.
    prof_range_ns: u64,
    prof_pipeline_ns: u64,
    /// Há um submit em voo (fence `self.fence` ainda não esperado): o
    /// próximo reuso do cmd/scratch espera primeiro (`wait_pending`), o que
    /// sobrepõe a execução GPU do frame anterior com o trabalho da CPU.
    frame_pending: bool,
    /// Overlay de FPS (canto superior esquerdo, desenhado sobre o frame):
    /// conta os `Present` numa janela de 1 s e publica `fps_value`.
    fps_frames: u32,
    fps_window_start: std::time::Instant,
    fps_value: u32,
    /// Texturas reais (`GpuResource` → imagem + view + descriptor set).
    textures: HashMap<GpuResource, VkTexture>,
    /// Layout de descriptor set das texturas (binding 0, sampler combinado).
    descriptor_set_layout: Option<vk::DescriptorSetLayout>,
    /// Layout do set 1 (UBO da world_view p/ o VS de transformação).
    ubo_set_layout: Option<vk::DescriptorSetLayout>,
    /// UBOs dinâmicos por slot de frame (world_view por draw).
    ubo_slots: [Vec<UboAlloc>; 2],
    ubo_offsets: [u64; 2],
    /// Alinhamento de offset dinâmico consultado no device
    /// (`minUniformBufferOffsetAlignment`), nunca hardcoded.
    ubo_align: u64,
    retired_ubos: Vec<(vk::Buffer, vk::DeviceMemory)>,
    /// Pool dos descriptor sets das texturas (1024 sets).
    descriptor_pools: Vec<vk::DescriptorPool>,
    /// Sampler compartilhado (LINEAR, WRAP, só mip 0 — as texturas têm 1 mip).
    samplers: HashMap<u32, vk::Sampler>,
    /// Estado de blend corrente (`SetBlend`; fotografado por draw).
    blend: (bool, Blend, Blend),
    /// Formatos de textura sem equivalente Vulkan (placeholder branco),
    /// logados uma vez cada.
    unsupported_tex_logged: HashSet<String>,
    /// Draws enfileirados desde o último `Present`/`readback` no alvo
    /// corrente (`cur_target`); segmentos de alvos anteriores ficam em
    /// `pending_passes`, na ordem, e executam antes no Present.
    pending_draws: Vec<PendingDraw>,
    /// Alvo corrente (`SetRenderTarget`); `None` = back buffer.
    cur_target: Option<GpuResource>,
    /// Segmentos fechados por troca de alvo, aguardando o Present.
    pending_passes: Vec<FrameOp>,
    /// Clears parciais acumulados no segmento corrente.
    cur_clear_rects: Vec<((i32, i32, i32, i32), Option<ClearColor>, Option<f32>, Option<u32>)>,
    /// O flush de readback já executou segmento(s) do back buffer
    /// deste frame: o Present seguinte preserva (LOAD) em vez de
    /// limpar preto quando o jogo não deu Clear novo.
    main_flushed: bool,
    /// Presents executados (diagnóstico EMU_RTLOG_FROM).
    present_seq: u64,
    /// Anel de texturas temporárias do blit (`BlitToRenderTarget` — o
    /// `CopyRects` do vídeo do Bob Esponja para o backbuffer): cada slot
    /// guarda (textura, largura, altura). O upload do próximo blit não
    /// pode sobrescrever a textura de um draw ainda pendente do mesmo
    /// frame, então o anel gira (4 slots; o slot antigo, quando
    /// substituído, vaza no mapa de texturas do backend, sem API de
    /// destruição — só acontece no primeiro uso e em mudanças de tamanho,
    /// não por blit).
    blit_textures: [(Option<GpuResource>, u32, u32); 4],
    blit_next: usize,
    /// Viewport corrente (`SetViewport`; `None` = alvo inteiro).
    viewport: Option<Viewport>,
    /// Layout atual de `rt_image` (para as barreiras do frame).
    rt_layout: vk::ImageLayout,

    /// Render passes por (modo, formato do anexo de cor): modo bit0 =
    /// cor LOAD (senão CLEAR), bit1 = depth LOAD (senão CLEAR). Só
    /// diferem nos `loadOp`, então pipelines criados contra um valem
    /// para os outros do mesmo formato (compatibilidade de render pass
    /// não olha `loadOp`). Todos têm anexo de profundidade D32. O
    /// formato varia com o alvo (back buffer B8G8R8A8; render target
    /// pode ser R5G6B5 etc.).
    render_passes: HashMap<(u8, u32), vk::RenderPass>,
    /// Imagem de profundidade (D32_SFLOAT) + view, no extent do alvo.
    /// Recriada quando o extent muda; o framebuffer é invalidado junto.
    depth_image: Option<vk::Image>,
    depth_memory: Option<vk::DeviceMemory>,
    depth_view: Option<vk::ImageView>,
    depth_extent: Option<Extent2D>,
    /// Framebuffer sobre `rt_view` + `depth_view`; recriado quando o
    /// extent muda.
    framebuffer: Option<vk::Framebuffer>,
    fb_extent: Option<Extent2D>,
    /// Layout vazio (sem descriptor sets nem push constants).
    pipeline_layout: Option<vk::PipelineLayout>,
    /// Módulo VS (passthrough, independe do extent — a conversão
    /// tela→NDC é feita na CPU; ver `prepara_vertices`).
    vs_module: Option<vk::ShaderModule>,
    vs_xform_modules: std::collections::HashMap<(bool, bool, u32, bool), vk::ShaderModule>,
    rhw_vs_modules: std::collections::HashMap<u32, vk::ShaderModule>,
    /// VS de transformação (matriz via push constants) liberado neste
    /// device — desligado no llvmpipe (VS com float não produz fragmentos
    /// lá; ver `spirv::transform_vs`).
    /// VS passthrough com UV `vec3` (cubos/volumes).
    vs_module3: Option<vk::ShaderModule>,
    /// Cache de FSs do stage 0 por (dim, rgb_mode, alpha_mode,
    /// atest_func, aref, texturizado) empacotados — ver
    /// `fs_stage0_module`.
    fs_cache: HashMap<u32, vk::ShaderModule>,
    /// `VkPipelineCache` real (memória + disco opcional). `None` só se a
    /// criação falhou — `pipeline_for` cai para `VK_NULL_HANDLE` nesse caso.
    pipeline_cache: Option<vk::PipelineCache>,
    pipeline_cache_path: Option<String>,
    /// O cache foi de fato passado a um `create_graphics_pipelines` (só
    /// então vale serializar no `Drop`).
    pipeline_cache_used: bool,
    /// Arena de vértices pré-transformados (tela→NDC, na CPU): o backend
    /// copia cada draw para cá já em NDC e amarra este buffer, sem mutar
    /// o buffer do jogo. O offset volta a 0 a cada frame (o frame anterior
    /// já foi submetido + esperado, então o reuso é seguro).
    scratch: [Option<VkBuffer>; 2],
    scratch_offset: [vk::DeviceSize; 2],
    /// Buffers de scratch aposentados por crescimento no meio do frame:
    /// draws já gravados ainda os referenciam, então só são destruídos
    /// no início do frame seguinte (`record_and_submit_frame`, após o
    /// fence do frame anterior) — nunca no meio do frame que os usa, e
    /// nunca acumulados até o `Drop` (isso vazava 64 MB por refil da
    /// arena; ver o dreno em `record_and_submit_frame`).
    retired_scratch: Vec<VkBuffer>,
    /// Staging buffers de upload já submetidos mas ainda possivelmente em
    /// voo na GPU — destruídos só após o `wait_pending` (destruir logo
    /// após o submit é use-after-free na fila e corrompe uploads
    /// consecutivos de forma não-determinística, medido no teste de cubo).
    retired_staging: Vec<(vk::Buffer, vk::DeviceMemory)>,
    /// Anel de staging reutilizável (criado sob demanda no 1º upload).
    staging_ring: Option<StagingRing>,
    /// Nº de `vkAllocateMemory` do anel (crescimento) — telemetria/teste
    /// de reuso: N uploads normais não devem incrementar.
    staging_ring_allocs: u64,
    staging_uploads_via_ring: u64,
    staging_uploads_owned: u64,
    /// Nº de submits de upload de textura (cadeia mip = 1).
    staging_submits: u64,
    /// Mapeamento persistente da arena de scratch corrente (memória → ptr):
    /// o `prepara_vertices` mapeava e desmapeava a arena a cada draw.
    /// Mapear uma vez por arena troca isso por uma comparação de handle.
    scratch_mapped: [Option<(vk::DeviceMemory, usize)>; 2],
    /// Cache do scan de IB do `draw_vb_range`: (ib, first_index, count,
    /// formato, versão) → (min_idx, max_idx) crus. Sem isto, todo draw
    /// indexado mapeava o IB e varria os índices outra vez.
    ib_ranges: HashMap<(GpuResource, u32, u32, u32, u64), (i64, i64)>,
    /// Cache de pipelines: (FVF, topologia, stride, texturizado, blend,
    /// kind, formato do anexo de cor do alvo) → pipeline. O formato
    /// entra porque pipeline só é compatível com render pass do mesmo
    /// formato de anexo (render target R5G6B5 != back buffer BGRA8).
    pipelines: HashMap<
        (
            u32,
            vk::PrimitiveTopology,
            u32,
            bool,
            bool,
            Blend,
            Blend,
            u32,
            TextureKind,
            u32,
            u32,
        ),
        vk::Pipeline,
    >,
    /// Draws ignorados por FVF não suportado (fora do conjunto
    /// 0x144/0x102/0x142/0x152/0x112/0x104).
    draws_skipped_fvf: u64,
    skipped_fvf_logged: HashSet<u32>,
    surface_draws_logged: bool,
    /// Diagnóstico do Present com superfície (ver `present_status`): o erro
    /// do `submit(Present)` era engolido pelo `let _ =` no `do_present`
    /// e a tela ficava branca sem nenhum vestígio. Cada estágio conta
    /// seus erros separadamente e o último erro fica guardado. O PRIMEIRO
    /// erro também fica guardado: quando o device se perde, os erros
    /// seguintes são só a cascata do device já perdido (todos "device
    /// lost") e escondem a causa — o primeiro é o que importa.
    present_ok: u64,
    present_recreated: u64,
    /// Presents em que o acquire ou o present reportou SUBOPTIMAL (a
    /// apresentação funcionou — SUBOPTIMAL não é erro, ver
    /// `present_surface`). É a prova on-device do fix: depois dele,
    /// `recreated` fica ~0 enquanto este contador cresce com `ok`.
    present_suboptimal: u64,
    /// ns acumulados dentro de `recreate_swapchain` (ver o wrapper):
    /// custo medido de um recreate; `recreate_us_avg` no status é
    /// `present_recreate_ns / present_recreated`.
    present_recreate_ns: u64,
    /// Hook de teste (`EMU_VULKAN_FORCE_SUBOPTIMAL=1`): simula o
    /// SUBOPTIMAL persistente do celular (preTransform IDENTITY vs
    /// currentTransform ROTATE_90) num driver que nunca o devolve
    /// (llvmpipe/X11 reporta IDENTITY) — o `queue_present` real ainda
    /// acontece, só o ramo subótimo é forçado. Custo zero desligado.
    force_suboptimal: bool,
    present_err_acquire: u64,
    present_err_blit: u64,
    present_err_submit: u64,
    present_err_present: u64,
    present_last_err: String,
    present_first_err: String,

    surface_loader: Option<ash::khr::surface::Instance>,
    swapchain_loader: Option<ash::khr::swapchain::Device>,
    surface: vk::SurfaceKHR,
    swapchain: vk::SwapchainKHR,
    swap_images: Vec<vk::Image>,
    swap_views: Vec<vk::ImageView>,
    /// Extensão das imagens do swapchain (do `choose_extent` no init —
    /// no Android é o tamanho real da superfície, ex. 2400x1080, enquanto
    /// o `rt_extent` é o back buffer do jogo, ex. 1024x768).
    swap_extent: Extent2D,
    /// A imagem do swapchain aceita `TRANSFER_DST` (verificado em
    /// `caps.supported_usage_flags` no init): sem ele o blit do
    /// `rt_image` para a swap image não é possível e o Present cai para
    /// só o clear (comportamento antigo).
    swap_blit: bool,
    /// Transform que a superfície reporta (`caps.current_transform`) e o
    /// preTransform escolhido para o swapchain (ver `choose_pre_transform`):
    /// num celular de orientação nativa portrait em landscape, a surface
    /// reporta ROTATE_90 — usar o `current_transform` como preTransform
    /// faz o presentation engine girar o frame 90° e o jogo sai de lado.
    /// Expostos no `present_status()` para confirmar no log do app.
    surface_transform: vk::SurfaceTransformFlagsKHR,
    pre_transform: vk::SurfaceTransformFlagsKHR,

    rt_image: vk::Image,
    rt_memory: vk::DeviceMemory,
    rt_view: vk::ImageView,
    rt_buffer: vk::Buffer,
    rt_buffer_memory: vk::DeviceMemory,
    rt_row_pitch: vk::DeviceSize,
    rt_extent: Extent2D,

    format: vk::Format,

    cmd_pool: vk::CommandPool,
    cmd: vk::CommandBuffer,
    fence: vk::Fence,
    image_available: vk::Semaphore,
    render_finished: vk::Semaphore,
    /// Frames em voo (2 slots): cmd/fences/semáforos por slot. O record
    /// do frame N+1 espera só a fence do slot reutilizado (2 frames
    /// atrás), sobrepondo CPU (guest/record) com a GPU do frame N-1 —
    /// antes, `wait_pending` serializava tudo a cada frame. O caminho
    /// de upload (`record_one_time`) segue no `cmd`/`fence` dedicados.
    frame_cmds: [vk::CommandBuffer; 2],
    frame_fences: [vk::Fence; 2],
    frame_image_available: [vk::Semaphore; 2],
    frame_render_finished: [vk::Semaphore; 2],
    frame_slot: usize,
    frame_pending_slot: [bool; 2],

    has_surface: bool,
    clear_pending: Option<ClearColor>,
    /// Valor de depth do próximo `Clear(ZBUFFER)` (o backend é diferido:
    /// os draws só executam no `Present`, então o clear de depth vale
    /// para o próximo render pass). `None` = 1.0 (longe).
    depth_clear_pending: Option<f32>,
    /// Valor de stencil do próximo `Clear(STENCIL)`. Registrado, mas sem
    /// efeito visível: o depth buffer é `D32_SFLOAT` (sem stencil).
    stencil_clear_pending: Option<u32>,
    use_vs_transform: bool,
    /// World-view em push constants (136B) em vez do UBO dinâmico:
    /// só quando `maxPushConstantsSize >= 136` (Turnip). Stock Adreno
    /// (128) segue no UBO. `EMU_NO_PUSH_WV=1` força o UBO (testes A/B).
    use_push_wv: bool,
    /// `EMU_NO_MODULATE` lido UMA vez no init (antes: a cada draw).
    no_modulate: bool,
    /// MODULATE em 1 passe via FS (`spirv::modulated_fs`): só fora do
    /// llvmpipe (a aritmética float do FS devolve 0 lá — mesmo gate do
    /// `use_vs_transform`) e sem `EMU_NO_MODULATE`. No llvmpipe segue o
    /// caminho antigo de 2 passes com blend `DST_COLOR`.
    use_modulate_fs: bool,
    /// Capacidades do device (ver `DeviceCapabilities`). Os atalhos
    /// `supports_bc`/`supports_astc`/`vendor_id` abaixo são o contrato
    /// para o agente de texturas comprimidas: leem daqui, sem re-sondar.
    pub capabilities: DeviceCapabilities,
    device_name: String,
    /// Qual driver foi efetivamente usado, para provar a troca de driver:
    /// `personalizado <path>`, `FALLBACK sistema (...<motivo>)` ou `sistema`,
    /// seguido do device/driverVersion/apiVersion do physical escolhido.
    /// Exposto via `driver_status()` (o JNI publica em `nativeGpuStatus()`,
    /// que o app loga — o `eprintln` nem sempre chega ao logcat).
    driver_status: String,
    next_id: u32,
}

impl VulkanGpu {
    /// Cria e inicializa o backend.
    pub fn new(config: VulkanConfig) -> EmuResult<Self> {
        // Driver personalizado (Turnip/AdrenoTools, só Android): carrega os
        // pontos de entrada do `.so` via HAL. Qualquer falha cai para o
        // driver do sistema, mas o motivo fica em `custom_error` e vai para
        // o `driver_status` (log do app via JNI) — nada de fallback mudo:
        // o sintoma "selecionei o Turnip e nada mudou" era exatamente isto
        // (o motivo só existia num `eprintln` que não chega ao celular).
        let mut custom_error: Option<String> = None;
        let mut entry = match &config.driver_path {
            Some(path) => match crate::android_driver::load_custom_entry(path) {
                Ok(entry) => entry,
                Err(motivo) => {
                    eprintln!(
                        "[emu-gpu] driver personalizado {path} indisponível ({motivo}); \
                         usando driver do sistema"
                    );
                    custom_error = Some(motivo);
                    // SAFETY: carregar o loader Vulkan é seguro; só falha se ausente.
                    unsafe { Entry::load() }
                        .map_err(|e| EmuError::Gpu(format!("dlopen libvulkan: {e}")))?
                }
            },
            None => {
                // SAFETY: carregar o loader Vulkan é seguro; só falha se ausente.
                unsafe { Entry::load() }
                    .map_err(|e| EmuError::Gpu(format!("dlopen libvulkan: {e}")))?
            }
        };

        let pipeline_cache_path = config.pipeline_cache_path.clone();
        let has_surface = !matches!(config.surface, SurfaceKind::Headless);
        let mut instance_exts: Vec<*const std::ffi::c_char> = Vec::new();
        if has_surface {
            instance_exts.push(ash::vk::KHR_SURFACE_NAME.as_ptr());
            if let SurfaceKind::Xlib { .. } = config.surface {
                instance_exts.push(ash::vk::KHR_XLIB_SURFACE_NAME.as_ptr());
            }
            if let SurfaceKind::Android { .. } = config.surface {
                instance_exts.push(ash::vk::KHR_ANDROID_SURFACE_NAME.as_ptr());
            }
        }

        let app_info = vk::ApplicationInfo::default()
            .application_name(c"mdg-emu")
            .application_version(vk::make_api_version(0, 0, 1, 0))
            .engine_name(c"emu-gpu")
            .engine_version(vk::make_api_version(0, 0, 1, 0))
            .api_version(vk::make_api_version(0, 1, 1, 0));
        let create_info = vk::InstanceCreateInfo::default()
            .application_info(&app_info)
            .enabled_extension_names(&instance_exts);
        // SAFETY: create_info válido.
        let instance = match unsafe { entry.create_instance(&create_info, None) } {
            Ok(instance) => instance,
            // O HAL carregou mas recusou a instância (ex.: .so de suporte
            // no lugar do driver): tenta UMA vez pelo loader do sistema e
            // registra o motivo no status, em vez de perder a GPU inteira.
            Err(e) if custom_error.is_none() && config.driver_path.is_some() => {
                let motivo = format!("create_instance pelo driver personalizado: {e}");
                eprintln!("[emu-gpu] {motivo}; usando driver do sistema");
                custom_error = Some(motivo);
                // SAFETY: carregar o loader Vulkan é seguro; só falha se ausente.
                entry = unsafe { Entry::load() }
                    .map_err(|e| EmuError::Gpu(format!("dlopen libvulkan: {e}")))?;
                // SAFETY: create_info válido.
                unsafe { entry.create_instance(&create_info, None) }
                    .map_err(|e| EmuError::Gpu(format!("create_instance: {e}")))?
            }
            Err(e) => return Err(EmuError::Gpu(format!("create_instance: {e}"))),
        };

        // Escolhe o primeiro dispositivo físico com fila gráfica, preferindo GPU.
        // SAFETY: instância válida.
        let physicals = unsafe { instance.enumerate_physical_devices() }
            .map_err(|e| EmuError::Gpu(format!("enumerate_physical_devices: {e}")))?;
        let mut chosen: Option<(vk::PhysicalDevice, u32, String, u32, u32, u32)> = None;
        for pd in &physicals {
            // SAFETY: pd válido.
            let props = unsafe { instance.get_physical_device_properties(*pd) };
            // SAFETY: ponteiro de nome de até 256 bytes terminado em NUL.
            let name = unsafe { CStr::from_ptr(props.device_name.as_ptr()) }
                .to_string_lossy()
                .into_owned();
            let is_cpu = props.device_type == vk::PhysicalDeviceType::CPU;
            // SAFETY: pd válido.
            let qfams = unsafe { instance.get_physical_device_queue_family_properties(*pd) };
            let qfam = qfams.iter().enumerate().find_map(|(i, q)| {
                q.queue_flags
                    .contains(vk::QueueFlags::GRAPHICS)
                    .then_some(i as u32)
            });
            if let Some(qfam) = qfam {
                let cand = (
                    *pd,
                    qfam,
                    name,
                    props.driver_version,
                    props.api_version,
                    props.vendor_id,
                );
                if !is_cpu {
                    chosen = Some(cand);
                    break;
                }
                if chosen.is_none() {
                    chosen = Some(cand);
                }
            }
        }
        let (physical, queue_family, device_name, driver_version, phys_api_version, vendor_id) =
            chosen.ok_or_else(|| {
                EmuError::Gpu("nenhum dispositivo Vulkan com fila gráfica".into())
            })?;
        // Vulkan 1.1 estrito: `get_physical_device_features2`/`..._format_properties2`
        // são core em 1.1, mas chamar a 1.0 é UB (function pointers podem não
        // existir). Device < 1.1 é rejeitado com erro claro, sem degradar.
        if phys_api_version < vk::make_api_version(0, 1, 1, 0) {
            return Err(EmuError::Gpu(format!(
                "device Vulkan {phys_api_version:#x} < 1.1 ('{device_name}'): \
                 o backend exige Vulkan 1.1 core"
            )));
        }
        // Capacidades consultadas UMA vez (features2 core 1.1 + formatos +
        // extensões). Ver `DeviceCapabilities`.
        //
        // SAFETY: physical válido e apiVersion >= 1.1 (checado acima).
        let capabilities = unsafe {
            let mut feats2 = vk::PhysicalDeviceFeatures2::default();
            instance.get_physical_device_features2(physical, &mut feats2);
            let f = &feats2.features;
            let exts = instance
                .enumerate_device_extension_properties(physical)
                .unwrap_or_default()
                .iter()
                .map(|e| {
                    CStr::from_ptr(e.extension_name.as_ptr())
                        .to_string_lossy()
                        .into_owned()
                })
                .collect::<HashSet<String>>();
            let mut supported_compressed_formats = Vec::new();
            for &fmt in BC_FORMATS.iter().chain(ASTC_FORMATS.iter()) {
                let mut fp2 = vk::FormatProperties2::default();
                instance.get_physical_device_format_properties2(physical, fmt, &mut fp2);
                if fp2
                    .format_properties
                    .optimal_tiling_features
                    .contains(vk::FormatFeatureFlags::SAMPLED_IMAGE)
                {
                    supported_compressed_formats.push(fmt);
                }
            }
            DeviceCapabilities {
                vendor_id,
                api_version: phys_api_version,
                texture_compression_bc: f.texture_compression_bc != 0,
                texture_compression_astc_ldr: f.texture_compression_astc_ldr != 0,
                texture_compression_etc2: f.texture_compression_etc2 != 0,
                sampler_anisotropy: f.sampler_anisotropy != 0,
                multi_viewport: f.multi_viewport != 0,
                fragment_stores_and_atomics: f.fragment_stores_and_atomics != 0,
                extensions: exts,
                supported_compressed_formats,
            }
        };
        eprintln!(
            "[emu-gpu] caps: bc={} astc={} aniso={} multiview={} frag_stores={} formatos_comprimidos={}",
            capabilities.supports_bc(),
            capabilities.supports_astc(),
            capabilities.sampler_anisotropy,
            capabilities.multi_viewport,
            capabilities.fragment_stores_and_atomics,
            capabilities.supported_compressed_formats.len(),
        );
        // Prova de qual driver está rodando (visível no log do app): o nome
        // do device sozinho não distingue Turnip de Adreno do sistema (os
        // dois anunciam "Adreno (TM) ..."), mas driverVersion/apiVersion
        // e a origem (personalizado vs FALLBACK) distinguem.
        let driver_kind = match (&config.driver_path, &custom_error) {
            (Some(path), Some(motivo)) => {
                format!("FALLBACK sistema (personalizado {path} falhou: {motivo})")
            }
            (Some(path), None) => format!("personalizado {path}"),
            (None, _) => "sistema".to_string(),
        };
        let driver_status = format!(
            "driver={driver_kind} device='{device_name}' \
             driverVersion={} apiVersion={} texComprimida={}",
            format_vk_version(driver_version),
            format_vk_version(phys_api_version),
            bc_tex_path_label(&capabilities)
        );
        eprintln!("[emu-gpu] {driver_status}");

        let priorities = [1.0f32];
        let queue_info = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(queue_family)
            .queue_priorities(&priorities)];
        let mut device_exts: Vec<*const std::ffi::c_char> = Vec::new();
        if has_surface {
            device_exts.push(ash::vk::KHR_SWAPCHAIN_NAME.as_ptr());
        }
        let device_create = vk::DeviceCreateInfo::default()
            .queue_create_infos(&queue_info)
            .enabled_extension_names(&device_exts);
        // SAFETY: create_info válido.
        let device = unsafe { instance.create_device(physical, &device_create, None) }
            .map_err(|e| EmuError::Gpu(format!("create_device: {e}")))?;
        // SAFETY: device e família válidos.
        let queue = unsafe { device.get_device_queue(queue_family, 0) };

        // VkPipelineCache real: carrega o arquivo (se houver) e reusa em
        // todo `create_graphics_pipelines`. Driver pode ter invalidado um
        // cache de outro device/driver — qualquer erro de load vira cache
        // vazio, nunca falha do init.
        let pipeline_cache = {
            let initial: Vec<u8> = pipeline_cache_path
                .as_deref()
                .and_then(|p| std::fs::read(p).ok())
                .unwrap_or_default();
            let mk = |data: &[u8]| {
                let mut ci = vk::PipelineCacheCreateInfo::default()
                    .flags(vk::PipelineCacheCreateFlags::empty());
                if !data.is_empty() {
                    ci = ci.initial_data(data);
                }
                // SAFETY: ci válido; `data` vive até a chamada retornar.
                unsafe { device.create_pipeline_cache(&ci, None) }
            };
            match mk(&initial) {
                Ok(c) => {
                    if !initial.is_empty() {
                        eprintln!(
                            "[emu-gpu] pipeline cache carregado ({} bytes)",
                            initial.len()
                        );
                    }
                    Some(c)
                }
                Err(e) => {
                    eprintln!("[emu-gpu] pipeline cache do disco rejeitado ({e}); cache vazio");
                    mk(&[]).ok()
                }
            }
        };

        let mut surface = vk::SurfaceKHR::null();
        let mut surface_loader = None;
        let mut swapchain_loader = None;
        let mut swapchain = vk::SwapchainKHR::null();
        let mut swap_images = Vec::new();
        let mut swap_views = Vec::new();
        let mut swap_blit = false;
        let mut format = vk::Format::B8G8R8A8_UNORM;
        let mut extent = Extent2D {
            width: config.width,
            height: config.height,
        };
        // Sem superfície (headless): IDENTITY; com superfície, preenchidos
        // no bloco abaixo junto com o swapchain.
        let mut surface_transform = vk::SurfaceTransformFlagsKHR::IDENTITY;
        let mut pre_transform = vk::SurfaceTransformFlagsKHR::IDENTITY;

        if has_surface {
            let sl = ash::khr::surface::Instance::new(&entry, &instance);
            match config.surface {
                SurfaceKind::Xlib { display, window } => {
                    let xlib = ash::khr::xlib_surface::Instance::new(&entry, &instance);
                    let ci = vk::XlibSurfaceCreateInfoKHR::default()
                        .dpy(display as *mut _)
                        .window(window as vk::Window);
                    // SAFETY: display/window do X11 válidos.
                    surface = unsafe { xlib.create_xlib_surface(&ci, None) }
                        .map_err(|e| EmuError::Gpu(format!("create_xlib_surface: {e}")))?;
                }
                SurfaceKind::Android { window } => {
                    #[cfg(target_os = "android")]
                    {
                        let android = ash::khr::android_surface::Instance::new(&entry, &instance);
                        let ci =
                            vk::AndroidSurfaceCreateInfoKHR::default().window(window as *mut _);
                        // SAFETY: `ANativeWindow*` válido.
                        surface = unsafe { android.create_android_surface(&ci, None) }
                            .map_err(|e| EmuError::Gpu(format!("create_android_surface: {e}")))?;
                    }
                    #[cfg(not(target_os = "android"))]
                    {
                        let _ = window;
                        return Err(EmuError::Gpu(
                            "superfície Android só no alvo Android".into(),
                        ));
                    }
                }
                SurfaceKind::Headless => unreachable!(),
            }
            // SAFETY: superfície e physical válidos.
            let formats = unsafe { sl.get_physical_device_surface_formats(physical, surface) }
                .map_err(|e| EmuError::Gpu(format!("surface_formats: {e}")))?;
            if let Some(f) = formats.iter().find(|f| {
                f.format == vk::Format::B8G8R8A8_UNORM
                    && f.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
            }) {
                format = f.format;
            } else if let Some(f) = formats.first() {
                format = f.format;
            }
            // SAFETY: válidos.
            let modes = unsafe { sl.get_physical_device_surface_present_modes(physical, surface) }
                .map_err(|e| EmuError::Gpu(format!("present_modes: {e}")))?;
            let present_mode = choose_present_mode(&modes);
            // SAFETY: válidos.
            let caps = unsafe { sl.get_physical_device_surface_capabilities(physical, surface) }
                .map_err(|e| EmuError::Gpu(format!("surface_caps: {e}")))?;
            extent = choose_extent(&caps, config.width, config.height);

            let swl = ash::khr::swapchain::Device::new(&instance, &device);
            let image_count = (caps.min_image_count + 1).min(3);
            // Uso das imagens do swapchain: só o que a superfície
            // suporta (`supported_usage_flags`). `COLOR_ATTACHMENT` é
            // obrigatório (o clear/blit escreve nelas); `TRANSFER_SRC`
            // e `TRANSFER_DST` são opcionais — o Adreno (e outros
            // drivers móveis) pode não aceitar `TRANSFER_SRC`, e pedir
            // um uso não suportado faz o `create_swapchain` falhar e o
            // backend inteiro cair (o celular ficava sem Vulkan e sem
            // apresentação nenhuma). O `TRANSFER_DST` habilita o blit
            // do `rt_image` para a swap image no Present (ver `submit`).
            let mut swap_usage = vk::ImageUsageFlags::COLOR_ATTACHMENT;
            if caps
                .supported_usage_flags
                .contains(vk::ImageUsageFlags::TRANSFER_SRC)
            {
                swap_usage |= vk::ImageUsageFlags::TRANSFER_SRC;
            }
            let swap_blit_inner = caps
                .supported_usage_flags
                .contains(vk::ImageUsageFlags::TRANSFER_DST);
            if swap_blit_inner {
                swap_usage |= vk::ImageUsageFlags::TRANSFER_DST;
            }
            swap_blit = swap_blit_inner;
            // PreTransform: IDENTITY (ver `choose_pre_transform`) — o
            // `current_transform` da surface num celular portrait em
            // landscape é ROTATE_90 e giraria o frame na apresentação.
            surface_transform = caps.current_transform;
            pre_transform = choose_pre_transform(&caps);
            eprintln!(
                "[vulkan] surface: extent={}x{} transform={} pre_transform={}",
                extent.width,
                extent.height,
                transform_name(surface_transform),
                transform_name(pre_transform)
            );
            let sc_info = vk::SwapchainCreateInfoKHR::default()
                .surface(surface)
                .min_image_count(image_count)
                .image_format(format)
                .image_color_space(vk::ColorSpaceKHR::SRGB_NONLINEAR)
                .image_extent(vk::Extent2D {
                    width: extent.width,
                    height: extent.height,
                })
                .image_array_layers(1)
                .image_usage(swap_usage)
                .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                .pre_transform(pre_transform)
                .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
                .present_mode(present_mode)
                .clipped(true)
                .old_swapchain(vk::SwapchainKHR::null());
            // SAFETY: sc_info válido.
            swapchain = unsafe { swl.create_swapchain(&sc_info, None) }
                .map_err(|e| EmuError::Gpu(format!("create_swapchain: {e}")))?;
            // SAFETY: swapchain válido.
            swap_images = unsafe { swl.get_swapchain_images(swapchain) }
                .map_err(|e| EmuError::Gpu(format!("get_swapchain_images: {e}")))?;
            for img in &swap_images {
                swap_views.push(create_image_view(
                    &device,
                    *img,
                    format,
                    vk::ImageAspectFlags::COLOR,
                )?);
            }
            surface_loader = Some(sl);
            swapchain_loader = Some(swl);
        }

        // O alvo de render precisa ser color attachment: usa tiling LINEAR
        // quando o formato o suporta, senão OPTIMAL (nem todo driver
        // aceita LINEAR como attachment — o caso comum em GPUs reais).
        // SAFETY: physical válido.
        let fmt_props = unsafe {
            instance.get_physical_device_format_properties(physical, vk::Format::B8G8R8A8_UNORM)
        };
        let rt_tiling = if fmt_props
            .linear_tiling_features
            .contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT)
        {
            vk::ImageTiling::LINEAR
        } else {
            vk::ImageTiling::OPTIMAL
        };
        let (rt_image, rt_memory) = create_rt_image(
            &instance,
            &device,
            physical,
            vk::Format::B8G8R8A8_UNORM,
            extent,
            rt_tiling,
        )?;
        let rt_view = create_image_view(
            &device,
            rt_image,
            vk::Format::B8G8R8A8_UNORM,
            vk::ImageAspectFlags::COLOR,
        )?;
        // O `readback` copia a imagem para `rt_buffer` com
        // `buffer_row_length=0` (linhas justapostas), então o stride do
        // buffer é sempre `largura * 4` — não o row pitch da imagem
        // (que pode ter padding e, com tiling OPTIMAL, nem é definido).
        let rt_row_pitch = extent.width as vk::DeviceSize * 4;
        let buf_size = rt_row_pitch * extent.height as vk::DeviceSize;
        let (rt_buffer, rt_buffer_memory) = create_host_buffer(
            &instance,
            &device,
            physical,
            buf_size,
            vk::BufferUsageFlags::TRANSFER_DST,
        )?;

        let pool_info = vk::CommandPoolCreateInfo::default()
            .queue_family_index(queue_family)
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
        // SAFETY: pool_info válido.
        let cmd_pool = unsafe { device.create_command_pool(&pool_info, None) }
            .map_err(|e| EmuError::Gpu(format!("create_command_pool: {e}")))?;
        let alloc = vk::CommandBufferAllocateInfo::default()
            .command_pool(cmd_pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        // SAFETY: alloc válido.
        let cmd = unsafe { device.allocate_command_buffers(&alloc) }
            .map_err(|e| EmuError::Gpu(format!("allocate_command_buffers: {e}")))?[0];
        let fi = vk::FenceCreateInfo::default();
        // SAFETY: fi válido.
        let fence = unsafe { device.create_fence(&fi, None) }
            .map_err(|e| EmuError::Gpu(format!("create_fence: {e}")))?;
        let sem_info = vk::SemaphoreCreateInfo::default();
        // SAFETY: sem_info válido.
        let image_available = unsafe { device.create_semaphore(&sem_info, None) }
            .map_err(|e| EmuError::Gpu(format!("create_semaphore: {e}")))?;
        // SAFETY: sem_info válido.
        let render_finished = unsafe { device.create_semaphore(&sem_info, None) }
            .map_err(|e| EmuError::Gpu(format!("create_semaphore: {e}")))?;
        let frame_cmds_vec = unsafe {
            device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(cmd_pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(2),
            )
        }
        .map_err(|e| EmuError::Gpu(format!("allocate_command_buffers(2): {e}")))?;
        let frame_cmds = [frame_cmds_vec[0], frame_cmds_vec[1]];
        let mut frame_fences = [vk::Fence::null(), vk::Fence::null()];
        let mut frame_image_available = [vk::Semaphore::null(), vk::Semaphore::null()];
        let mut frame_render_finished = [vk::Semaphore::null(), vk::Semaphore::null()];
        for i in 0..2 {
            // SAFETY: infos válidas; objetos guardados para o processo todo.
            frame_fences[i] = unsafe { device.create_fence(&fi, None) }
                .map_err(|e| EmuError::Gpu(format!("create_fence(frame): {e}")))?;
            frame_image_available[i] = unsafe { device.create_semaphore(&sem_info, None) }
                .map_err(|e| EmuError::Gpu(format!("create_semaphore(frame): {e}")))?;
            frame_render_finished[i] = unsafe { device.create_semaphore(&sem_info, None) }
                .map_err(|e| EmuError::Gpu(format!("create_semaphore(frame): {e}")))?;
        }

        let max_push = unsafe { instance.get_physical_device_properties(physical) }
            .limits
            .max_push_constants_size;
        let ubo_align = unsafe { instance.get_physical_device_properties(physical) }
            .limits
            .min_uniform_buffer_offset_alignment
            .max(16);
        Ok(Self {
            _entry: entry,
            instance,
            physical,
            device,
            queue,
            queue_family,
            buffers: HashMap::new(),
            vb_snapshots: HashMap::new(),
            vb_versions: HashMap::new(),
            vb_snapshot_bytes: 0,
            fps_frames: 0,
            fps_window_start: std::time::Instant::now(),
            fps_value: 0,
            prof: std::env::var("EMU_PROF").is_ok(),
            prof_snapshot_ns: 0,
            snap_calls: 0,
            snap_hits: 0,
            snap_bytes_total: 0,
            record_draws: 0,
            frame_seq: 0,
            texdump_done: std::collections::HashSet::new(),
            evict_scanned: 0,
            prof_prepara_ns: 0,
            prof_record_ns: 0,
            prof_wait_ns: 0,
            prof_resolve_ns: 0,
            current_palette: [0; 256],
            palette_set: false,
            merge_draws: std::env::var_os("EMU_NO_MERGE").is_none(),
            prof_cmd_ns: 0,
            prof_submit_ns: 0,
            prof_cmdsetup_ns: 0,
            prof_recordloop_ns: 0,
            prof_queue_submit_ns: 0,
            binds_pipe: 0,
            binds_set: 0,
            binds_vb: 0,
            binds_ib: 0,
            draw_calls_rec: 0,
            prof_binds_ns: 0,
            prof_draws_ns: 0,
            binds_set0: 0,
            binds_set1: 0,
            prof_range_ns: 0,
            prof_pipeline_ns: 0,
            frame_pending: false,
            textures: HashMap::new(),
            descriptor_set_layout: None,
            ubo_set_layout: None,
            ubo_slots: [Vec::new(), Vec::new()],
            ubo_offsets: [0, 0],
            ubo_align,
            retired_ubos: Vec::new(),
            descriptor_pools: Vec::new(),
            samplers: HashMap::new(),
            blend: (false, Blend::One, Blend::Zero),
            unsupported_tex_logged: HashSet::new(),
            pending_draws: Vec::new(),
            cur_target: None,
            pending_passes: Vec::new(),
            cur_clear_rects: Vec::new(),
            main_flushed: false,
            present_seq: 0,
            blit_textures: [(None, 0, 0); 4],
            blit_next: 0,
            viewport: None,
            rt_layout: vk::ImageLayout::UNDEFINED,
            render_passes: HashMap::new(),
            depth_image: None,
            depth_memory: None,
            depth_view: None,
            depth_extent: None,
            framebuffer: None,
            fb_extent: None,
            pipeline_layout: None,
            vs_module: None,
            vs_xform_modules: std::collections::HashMap::new(),
            rhw_vs_modules: std::collections::HashMap::new(),
            vs_module3: None,
            fs_cache: HashMap::new(),
            pipeline_cache,
            pipeline_cache_path,
            pipeline_cache_used: false,
            scratch: [None, None],
            scratch_offset: [0, 0],
            retired_scratch: Vec::new(),
            retired_staging: Vec::new(),
            staging_ring: None,
            staging_ring_allocs: 0,
            staging_uploads_via_ring: 0,
            staging_uploads_owned: 0,
            staging_submits: 0,
            scratch_mapped: [None, None],
            ib_ranges: HashMap::new(),
            pipelines: HashMap::new(),
            draws_skipped_fvf: 0,
            skipped_fvf_logged: HashSet::new(),
            surface_draws_logged: false,
            present_ok: 0,
            present_recreated: 0,
            present_suboptimal: 0,
            present_recreate_ns: 0,
            force_suboptimal: std::env::var_os("EMU_VULKAN_FORCE_SUBOPTIMAL").is_some(),
            present_err_acquire: 0,
            present_err_blit: 0,
            present_err_submit: 0,
            present_err_present: 0,
            present_last_err: String::new(),
            present_first_err: String::new(),
            surface_loader,
            swapchain_loader,
            surface,
            swapchain,
            swap_images,
            swap_views,
            swap_extent: extent,
            swap_blit,
            surface_transform,
            pre_transform,
            rt_image,
            rt_memory,
            rt_view,
            rt_buffer,
            rt_buffer_memory,
            rt_row_pitch,
            rt_extent: extent,
            format,
            cmd_pool,
            cmd,
            fence,
            image_available,
            render_finished,
            frame_cmds,
            frame_fences,
            frame_image_available,
            frame_render_finished,
            frame_slot: 0,
            frame_pending_slot: [false, false],
            has_surface,
            clear_pending: None,
            depth_clear_pending: None,
            stencil_clear_pending: None,
            // Push constants do VS agora são 72 bytes (mat4+tci+viewer);
            // a world_view foi para o UBO dinâmico. 72 <= 128 (mínimo
            // garantido Vulkan 1.1), então o gate de 136 saiu — stock
            // Adreno (128) volta a usar o VS de transformação.
            use_vs_transform: !device_name.to_lowercase().contains("llvmpipe")
                && std::env::var_os("EMU_NO_VS").is_none(),
            use_push_wv: max_push >= 136
                && !device_name.to_lowercase().contains("llvmpipe")
                && std::env::var_os("EMU_NO_VS").is_none()
                && std::env::var_os("EMU_NO_PUSH_WV").is_none(),
            no_modulate: std::env::var_os("EMU_NO_MODULATE").is_some(),
            // Fora do llvmpipe o `OpFMul` do FS funciona (mesmo gate do VS);
            // lá o MODULATE segue em 2 passes (ver `record_and_submit_frame`).
            use_modulate_fs: !device_name.to_lowercase().contains("llvmpipe")
                && std::env::var_os("EMU_NO_MODULATE").is_none(),
            capabilities,
            device_name,
            driver_status,
            next_id: 1,
        })
    }

    /// Limpa a superfície com uma cor e apresenta (ou lê de volta, headless).
    pub fn clear_and_present(&mut self, color: ClearColor) -> EmuResult<()> {
        self.submit(GpuCommand::Clear {
            color: Some(color),
            depth: None,
            stencil: None,
            rect: None,
        })?;
        self.submit(GpuCommand::Present)
    }

    /// Nome do dispositivo escolhido.
    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// Driver efetivamente usado: origem (personalizado/sistema/FALLBACK com
    /// o motivo), nome do device e versões reportadas pelo physical.
    pub fn driver_status(&self) -> &str {
        &self.driver_status
    }

    /// BCn amostrável neste device (feature + formato OPTIMAL). Contrato
    /// para o caminho de texturas comprimidas (agente ASTC): `true` =
    /// pode subir BC1/2/3/4/5/6H/7 nativo; `false` = descompactar na CPU.
    pub fn supports_bc(&self) -> bool {
        self.capabilities.supports_bc()
    }

    /// ASTC LDR amostrável neste device (feature + formato OPTIMAL).
    pub fn supports_astc(&self) -> bool {
        self.capabilities.supports_astc()
    }

    /// Caminho das texturas DXT1/3/5 neste device: `true` = transcodificar
    /// BCn→ASTC 4×4 na CPU (Mali/PowerVR sem BCn); `false` = caminho
    /// histórico (decode BGRA8). Exige ASTC 4×4 UNORM especificamente
    /// (o `supports_astc` genérico aceita qualquer tamanho de bloco) e
    /// ausência de BC1/2/3 utilizável — com BCn presente nada muda.
    /// ASTC LDR é feature core do Vulkan 1.1 (o init já rejeita < 1.1),
    /// então nenhuma extensão precisa ser habilitada no device.
    pub fn bc_use_astc(&self) -> bool {
        bc_use_astc_caps(&self.capabilities)
    }

    /// `vendor_id` do physical escolhido (ex.: 0x5143 = Qualcomm).
    pub fn vendor_id(&self) -> u32 {
        self.capabilities.vendor_id
    }

    /// Formato do swapchain/alvo.
    pub fn format(&self) -> vk::Format {
        self.format
    }

    /// Extensão do alvo de render.
    pub fn extent(&self) -> Extent2D {
        self.rt_extent
    }

    /// Grava e submete a limpeza de `target`.
    fn record_and_submit_clear(
        &mut self,
        color: ClearColor,
        target: vk::Image,
        to_present: bool,
    ) -> EmuResult<()> {
        self.wait_pending()?;
        let device = &self.device;
        // SAFETY: o buffer de comando foi criado com RESET_COMMAND_BUFFER.
        unsafe {
            device
                .reset_command_buffer(self.cmd, vk::CommandBufferResetFlags::empty())
                .map_err(|e| EmuError::Gpu(format!("reset_command_buffer: {e}")))?;
            let begin = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            device
                .begin_command_buffer(self.cmd, &begin)
                .map_err(|e| EmuError::Gpu(format!("begin_command_buffer: {e}")))?;

            let range = vk::ImageSubresourceRange::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .base_mip_level(0)
                .level_count(1)
                .base_array_layer(0)
                .layer_count(1);

            let to_dst = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(target)
                .subresource_range(range)
                .src_access_mask(vk::AccessFlags::empty())
                .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE);
            device.cmd_pipeline_barrier(
                self.cmd,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_dst],
            );

            let clear = vk::ClearColorValue {
                float32: [color.r, color.g, color.b, color.a],
            };
            device.cmd_clear_color_image(
                self.cmd,
                target,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &clear,
                &[range],
            );

            let final_layout = if to_present {
                vk::ImageLayout::PRESENT_SRC_KHR
            } else {
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL
            };
            let to_final = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(final_layout)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(target)
                .subresource_range(range)
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(if to_present {
                    vk::AccessFlags::empty()
                } else {
                    vk::AccessFlags::TRANSFER_READ
                });
            device.cmd_pipeline_barrier(
                self.cmd,
                vk::PipelineStageFlags::TRANSFER,
                if to_present {
                    vk::PipelineStageFlags::BOTTOM_OF_PIPE
                } else {
                    vk::PipelineStageFlags::TRANSFER
                },
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_final],
            );

            device
                .end_command_buffer(self.cmd)
                .map_err(|e| EmuError::Gpu(format!("end_command_buffer: {e}")))?;
        }
        Ok(())
    }

    /// Copia o `rt_image` (já renderizado, em `TRANSFER_SRC_OPTIMAL`)
    /// para a imagem do swapchain, com escala se os extents diferem
    /// (back buffer do jogo vs. superfície). Grava no `self.cmd` sem
    /// submeter — o chamador (o `Present` com superfície) submete com
    /// os semáforos e apresenta. Ao fim, a swap image está em
    /// `PRESENT_SRC_KHR`. Só chamar quando `swap_blit` é true (a swap
    /// image foi criada com `TRANSFER_DST`).
    /// Maior retângulo com o aspecto de `src` que cabe em `dst`,
    /// centrado: `(x, y, w, h)`. Dimensões zero → destino inteiro.
    fn letterbox_rect(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> (u32, u32, u32, u32) {
        if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
            return (0, 0, dst_w, dst_h);
        }
        // dst_w/dst_h vs src_w/src_h sem float: compara dst_w*src_h com dst_h*src_w.
        if (dst_w as u64) * (src_h as u64) > (dst_h as u64) * (src_w as u64) {
            // Destino mais largo que a fonte: altura manda.
            let w = (((dst_h as u64) * (src_w as u64)) / (src_h as u64)).max(1) as u32;
            ((dst_w - w) / 2, 0, w, dst_h)
        } else {
            let h = (((dst_w as u64) * (src_h as u64)) / (src_w as u64)).max(1) as u32;
            (0, (dst_h - h) / 2, dst_w, h)
        }
    }

    fn blit_to_swapchain(&mut self, swap_image: vk::Image, fresh: bool) -> EmuResult<()> {
        if fresh {
            // Reset do cmd do slot: espera a fence dele antes de regravar.
            self.wait_frame_slot(self.frame_slot)?;
        }
        let device = &self.device;
        let cmd = self.frame_cmds[self.frame_slot];
        let src_extent = self.rt_extent;
        let dst_extent = self.swap_extent;
        // SAFETY: command buffer com RESET_COMMAND_BUFFER; imagens válidas.
        // `fresh=false`: o cmd já está gravando (frame mesclado no mesmo
        // submit — o chamador termina o buffer antes de submeter).
        unsafe {
            if fresh {
                device
                    .reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty())
                    .map_err(|e| EmuError::Gpu(format!("reset_command_buffer: {e}")))?;
                let begin = vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
                device
                    .begin_command_buffer(cmd, &begin)
                    .map_err(|e| EmuError::Gpu(format!("begin_command_buffer: {e}")))?;
            }
            let range = vk::ImageSubresourceRange::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .base_mip_level(0)
                .level_count(1)
                .base_array_layer(0)
                .layer_count(1);
            // A swap image recém-adquirida está em UNDEFINED (o conteúdo
            // é descartável — o blit cobre a imagem inteira).
            let to_dst = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(swap_image)
                .subresource_range(range)
                .src_access_mask(vk::AccessFlags::empty())
                .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE);
            device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_dst],
            );
            // Letterbox: o back buffer do jogo (ex.: 1024x768, 4:3) tem
            // aspecto diferente da superfície (ex.: 2400x1080 de celular
            // 20:9); esticar à tela inteira deformava a imagem (rodas
            // do kart largas no vídeo do usuário). Limpa a swap image
            // de preto e blita só no retângulo proporcional centrado.
            let (lb_x, lb_y, lb_w, lb_h) = Self::letterbox_rect(
                src_extent.width,
                src_extent.height,
                dst_extent.width,
                dst_extent.height,
            );
            device.cmd_clear_color_image(
                cmd,
                swap_image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &vk::ClearColorValue {
                    float32: [0.0, 0.0, 0.0, 1.0],
                },
                &[range],
            );
            let blit = vk::ImageBlit::default()
                .src_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .src_offsets([
                    vk::Offset3D { x: 0, y: 0, z: 0 },
                    vk::Offset3D {
                        x: src_extent.width as i32,
                        y: src_extent.height as i32,
                        z: 1,
                    },
                ])
                .dst_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .dst_offsets([
                    vk::Offset3D {
                        x: lb_x as i32,
                        y: lb_y as i32,
                        z: 0,
                    },
                    vk::Offset3D {
                        x: (lb_x + lb_w) as i32,
                        y: (lb_y + lb_h) as i32,
                        z: 1,
                    },
                ]);
            device.cmd_blit_image(
                cmd,
                self.rt_image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                swap_image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[blit],
                vk::Filter::LINEAR,
            );
            let to_present = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(swap_image)
                .subresource_range(range)
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::empty());
            device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_present],
            );
            if fresh {
                device
                    .end_command_buffer(cmd)
                    .map_err(|e| EmuError::Gpu(format!("end_command_buffer: {e}")))?;
            }
        }
        Ok(())
    }

    /// Registra um erro de Present: guarda o último e, só na primeira
    /// vez, o primeiro. O primeiro é o que importa quando o device se
    /// perde — os seguintes são só a cascata do device já perdido.
    fn set_present_err(&mut self, msg: String) {
        if self.present_first_err.is_empty() {
            self.present_first_err = msg.clone();
        }
        self.present_last_err = msg;
    }

    /// Present com superfície: renderiza o frame no `rt_image` (draws +
    /// clear, como o caminho headless), faz blit para a swap image e
    /// apresenta. Ao fim do render, o `rt_image` está em
    /// `TRANSFER_SRC_OPTIMAL`, pronto para o blit.
    ///
    /// Erros de cada estágio são contados (`present_err_*`) e o último
    /// fica em `present_last_err` (ver `present_status`): o erro do
    /// `submit(Present)` era engolido pelo `let _ =` no `do_present` e a
    /// tela ficava branca sem nenhum vestígio — foi o que aconteceu no
    /// celular com o Vulkan inicializado.
    ///
    /// `OUT_OF_DATE` (a superfície mudou de tamanho — ex. a primeira
    /// Surface em retrato e a definitiva em paisagem) recria o swapchain:
    /// sem isto o Present falhava para sempre e nada aparecia.
    /// `SUBOPTIMAL` NÃO recria: a spec (VK_KHR_swapchain) diz que a
    /// apresentação ainda funciona ("Presentation will still succeed") e
    /// que o app deve recriar "at the next convenient opportunity" —
    /// e no celular essa oportunidade nunca chega, porque o SUBOPTIMAL
    /// é estrutural (preTransform IDENTITY vs currentTransform
    /// ROTATE_90): recriar produz um swapchain idêntico, que volta
    /// SUBOPTIMAL no present seguinte. Antes deste fix o código recriava
    /// a cada present SUBOPTIMAL — um `device_wait_idle` + destroy/create
    /// do swapchain por frame, com o gralloc realocado junto.
    fn present_surface(&mut self, segments: Vec<FrameOp>) -> EmuResult<()> {
        // Executa os segmentos do frame (back buffer + render targets
        // em ordem). `merged`: o último segmento do back buffer foi
        // gravado SEM submeter (cmd aberto) — o blit entra no mesmo
        // command buffer e sai num submit só (1 espera de fence por
        // frame em vez de 2). Sem segmento do back buffer, apresenta o
        // conteúdo anterior do `rt_image` (o D3D apresenta o back
        // buffer, não o RT corrente).
        let has_main = segments.iter().any(|op| matches!(op, FrameOp::Pass(g) if g.target.is_none()));
        let merged = self
            .execute_segments(segments, true, true)
            .map_err(|e| {
                self.present_err_submit += 1;
                self.set_present_err(format!("render_frame: {e}"));
                e
            })?;
        if !has_main && self.rt_layout == vk::ImageLayout::UNDEFINED {
            let image = self.rt_image;
            let black = ClearColor {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            };
            self.record_and_submit_clear(black, image, false)
                .and_then(|()| self.submit_frame())
                .map_err(|e| {
                    self.present_err_submit += 1;
                    self.set_present_err(format!("render_clear: {e}"));
                    e
                })?;
            self.rt_layout = vk::ImageLayout::TRANSFER_SRC_OPTIMAL;
        }
        // Adquire a imagem (empréstimo curto).
        let (index, image, suboptimal) = self.acquire_swap_image()?;
        if self.swap_blit {
            // Copia o frame renderizado para a swap image, com escala
            // (`rt_image` é o back buffer do jogo, ex. 1024x768; a swap
            // image é a superfície, ex. 2400x1080). Grava no `self.cmd` —
            // o submit com os semáforos abaixo o envia. No caminho mesclado
            // o cmd já está gravando (sem reset/begin/end aqui dentro).
            let blit_res = self.blit_to_swapchain(image, !merged).and_then(|()| {
                if merged {
                    // SAFETY: cmd válido e gravando.
                    unsafe {
                        self.device
                            .end_command_buffer(self.frame_cmds[self.frame_slot])
                    }
                    .map_err(|e| EmuError::Gpu(format!("end_command_buffer: {e}")))
                } else {
                    Ok(())
                }
            });
            blit_res.map_err(|e| {
                self.present_err_blit += 1;
                self.set_present_err(format!("blit: {e}"));
                e
            })?;
        } else {
            // Sem `TRANSFER_DST` na swap image: só o clear, como antes
            // (o jogo não aparece, mas ao menos a cor de clear chega na
            // tela).
            if !self.surface_draws_logged {
                self.surface_draws_logged = true;
                eprintln!("[vulkan] swapchain sem TRANSFER_DST: Present sem blit (só clear)");
            }
            self.record_and_submit_clear(
                ClearColor {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 1.0,
                },
                image,
                true,
            )
                .map_err(|e| {
                    self.present_err_submit += 1;
                    self.set_present_err(format!("clear_swap: {e}"));
                    e
                })?;
        }
        let slot = self.frame_slot;
        let cmd = self.frame_cmds[slot];
        let fence = self.frame_fences[slot];
        let queue = self.queue;
        let image_available = self.frame_image_available[slot];
        let render_finished = self.frame_render_finished[slot];
        // SAFETY: objetos válidos.
        let submit_res = unsafe {
            self.device.reset_fences(&[fence]).ok();
            let wait = [image_available];
            let wait_stage = [vk::PipelineStageFlags::TRANSFER];
            let submit = vk::SubmitInfo::default()
                .wait_semaphores(&wait)
                .wait_dst_stage_mask(&wait_stage)
                .command_buffers(std::slice::from_ref(&cmd))
                .signal_semaphores(std::slice::from_ref(&render_finished));
            self.device.queue_submit(queue, &[submit], fence)
        };
        if let Err(e) = submit_res {
            self.present_err_submit += 1;
            self.set_present_err(format!("queue_submit: {e}"));
            return Err(EmuError::Gpu(format!("queue_submit: {e}")));
        }
        // Sem espera de fence aqui: o `queue_present` sincroniza pelo
        // semáforo de renderização; a fence do slot fica pendente para
        // o reuso do slot daqui a 2 frames (pipelining de frames).
        self.frame_pending_slot[slot] = true;
        self.frame_slot ^= 1;
        let present = vk::PresentInfoKHR::default()
            .wait_semaphores(std::slice::from_ref(&render_finished))
            .swapchains(std::slice::from_ref(&self.swapchain))
            .image_indices(std::slice::from_ref(&index));
        let swl = self.swapchain_loader.as_ref().unwrap();
        // SAFETY: swapchain válido.
        let res = unsafe { swl.queue_present(queue, &present) };
        match res {
            Ok(present_suboptimal) => {
                self.present_ok += 1;
                // `EMU_VULKAN_FORCE_SUBOPTIMAL=1` simula o SUBOPTIMAL
                // persistente do celular (o present real já aconteceu).
                let present_suboptimal = present_suboptimal || self.force_suboptimal;
                if suboptimal || present_suboptimal {
                    // SUBOPTIMAL: a apresentação FUNCIONOU (spec
                    // VK_KHR_swapchain: "Presentation will still succeed");
                    // só conta — NÃO recria. No celular o SUBOPTIMAL é
                    // persistente e estrutural: preTransform IDENTITY vs
                    // currentTransform ROTATE_90; recriar re-consulta as
                    // mesmas caps, escolhe IDENTITY de novo e devolve um
                    // swapchain idêntico, que volta SUBOPTIMAL no próximo
                    // present — um recreate por frame para nada (ver
                    // `recreate_us_avg` no status). A imagem NÃO sai
                    // rotada: com preTransform IDENTITY o presentation
                    // engine apresenta o frame como foi escrito (é o que
                    // já acontece hoje em todo frame — o recreate era
                    // DEPOIS do present); o engine só faz ele mesmo a
                    // rotação, sem quebrar a imagem. Só uma mudança real
                    // de superfície (tamanho/formato) exige recreate — e
                    // essa chega como OUT_OF_DATE, tratada abaixo.
                    self.present_suboptimal += 1;
                }
                Ok(())
            }
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                // O frame não foi apresentado; recria e deixa o próximo
                // Present tentar de novo (perder um frame é invisível).
                self.present_recreated += 1;
                self.set_present_err("queue_present: OUT_OF_DATE (swapchain recriado)".into());
                let _ = self.recreate_swapchain();
                Ok(())
            }
            Err(e) => {
                self.present_err_present += 1;
                self.set_present_err(format!("queue_present: {e}"));
                Err(EmuError::Gpu(format!("queue_present: {e}")))
            }
        }
    }

    /// Adquire a próxima imagem do swapchain. Devolve `(índice, imagem,
    /// suboptimal)`. Se a superfície mudou de tamanho (`OUT_OF_DATE`),
    /// recria o swapchain e tenta de novo uma vez. O `suboptimal` é
    /// devolvido ao chamador: a imagem é válida (do swapchain antigo) e
    /// ainda é apresentada — a recriação só acontece depois do Present.
    fn acquire_swap_image(&mut self) -> EmuResult<(u32, vk::Image, bool)> {
        for attempt in 0..2 {
            let swl = self.swapchain_loader.as_ref().unwrap();
            // SAFETY: swapchain e semáforo válidos.
            let res = unsafe {
                swl.acquire_next_image(
                    self.swapchain,
                    u64::MAX,
                    self.frame_image_available[self.frame_slot],
                    vk::Fence::null(),
                )
            };
            match res {
                Ok((index, suboptimal)) => {
                    return Ok((index, self.swap_images[index as usize], suboptimal));
                }
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) if attempt == 0 => {
                    self.present_recreated += 1;
                    self.set_present_err(
                        "acquire_next_image: OUT_OF_DATE (swapchain recriado)".into(),
                    );
                    let _ = self.recreate_swapchain();
                    // Tenta de novo com o swapchain novo.
                }
                Err(e) => {
                    self.present_err_acquire += 1;
                    self.set_present_err(format!("acquire_next_image: {e}"));
                    return Err(EmuError::Gpu(format!("acquire_next_image: {e}")));
                }
            }
        }
        self.present_err_acquire += 1;
        self.set_present_err("acquire_next_image: OUT_OF_DATE após recriar".into());
        Err(EmuError::Gpu(
            "acquire_next_image: OUT_OF_DATE após recriar".into(),
        ))
    }

    /// Recria o swapchain (superfície mudou de tamanho — OUT_OF_DATE).
    /// SUBOPTIMAL não chega aqui: apresentar num swapchain subótimo
    /// funciona, e recriá-lo produziria um swapchain idêntico (ver
    /// `present_surface`). Mede o custo: o tempo dentro do recreate
    /// (device_wait_idle + destroy/create do swapchain + views) acumula em
    /// `present_recreate_ns` — é o custo por recreate que o SUBOPTIMAL
    /// persistente paga a cada frame no celular.
    fn recreate_swapchain(&mut self) -> EmuResult<()> {
        let t0 = std::time::Instant::now();
        let r = self.recreate_swapchain_inner();
        self.present_recreate_ns += t0.elapsed().as_nanos() as u64;
        r
    }

    /// Reconsulta caps/formatos/modos, cria o novo com o antigo como
    /// `old_swapchain` e só então destrói o antigo. Atualiza `swap_extent`,
    /// `swap_blit` e `format`. O `device_wait_idle` é seguro aqui: todo o
    /// trabalho anterior já foi esperado pelas fences.
    fn recreate_swapchain_inner(&mut self) -> EmuResult<()> {
        let sl = self
            .surface_loader
            .clone()
            .ok_or_else(|| EmuError::Gpu("sem surface_loader".into()))?;
        let swl = self
            .swapchain_loader
            .clone()
            .ok_or_else(|| EmuError::Gpu("sem swapchain_loader".into()))?;
        // SAFETY: device válido.
        unsafe { self.device.device_wait_idle() }
            .map_err(|e| EmuError::Gpu(format!("device_wait_idle: {e}")))?;
        self.frame_pending = false;
        // SAFETY: superfície e physical válidos.
        let formats =
            unsafe { sl.get_physical_device_surface_formats(self.physical, self.surface) }
                .map_err(|e| EmuError::Gpu(format!("surface_formats: {e}")))?;
        let mut format = self.format;
        if let Some(f) = formats.iter().find(|f| {
            f.format == vk::Format::B8G8R8A8_UNORM
                && f.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
        }) {
            format = f.format;
        } else if let Some(f) = formats.first() {
            format = f.format;
        }
        // SAFETY: válidos.
        let modes =
            unsafe { sl.get_physical_device_surface_present_modes(self.physical, self.surface) }
                .map_err(|e| EmuError::Gpu(format!("present_modes: {e}")))?;
        let present_mode = choose_present_mode(&modes);
        // SAFETY: válidos.
        let caps =
            unsafe { sl.get_physical_device_surface_capabilities(self.physical, self.surface) }
                .map_err(|e| EmuError::Gpu(format!("surface_caps: {e}")))?;
        // Se o extent atual for indefinido, usa o último conhecido.
        let extent = choose_extent(&caps, self.swap_extent.width, self.swap_extent.height);
        let mut swap_usage = vk::ImageUsageFlags::COLOR_ATTACHMENT;
        if caps
            .supported_usage_flags
            .contains(vk::ImageUsageFlags::TRANSFER_SRC)
        {
            swap_usage |= vk::ImageUsageFlags::TRANSFER_SRC;
        }
        let swap_blit = caps
            .supported_usage_flags
            .contains(vk::ImageUsageFlags::TRANSFER_DST);
        if swap_blit {
            swap_usage |= vk::ImageUsageFlags::TRANSFER_DST;
        }
        let image_count = (caps.min_image_count + 1).min(3);
        let old = self.swapchain;
        // PreTransform: IDENTITY (ver `choose_pre_transform`) — o
        // `current_transform` da surface num celular portrait em
        // landscape é ROTATE_90 e giraria o frame na apresentação.
        let surface_transform = caps.current_transform;
        let pre_transform = choose_pre_transform(&caps);
        let sc_info = vk::SwapchainCreateInfoKHR::default()
            .surface(self.surface)
            .min_image_count(image_count)
            .image_format(format)
            .image_color_space(vk::ColorSpaceKHR::SRGB_NONLINEAR)
            .image_extent(vk::Extent2D {
                width: extent.width,
                height: extent.height,
            })
            .image_array_layers(1)
            .image_usage(swap_usage)
            .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
            .pre_transform(pre_transform)
            .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
            .present_mode(present_mode)
            .clipped(true)
            .old_swapchain(old);
        // SAFETY: sc_info válido.
        let new_swapchain = unsafe { swl.create_swapchain(&sc_info, None) }
            .map_err(|e| EmuError::Gpu(format!("create_swapchain: {e}")))?;
        // SAFETY: swapchain válido.
        let new_images = unsafe { swl.get_swapchain_images(new_swapchain) }
            .map_err(|e| EmuError::Gpu(format!("get_swapchain_images: {e}")))?;
        let mut new_views = Vec::new();
        for img in &new_images {
            new_views.push(create_image_view(
                &self.device,
                *img,
                format,
                vk::ImageAspectFlags::COLOR,
            )?);
        }
        // Destrói o antigo só depois do novo criado.
        for v in &self.swap_views {
            // SAFETY: view válida.
            unsafe { self.device.destroy_image_view(*v, None) };
        }
        // SAFETY: swapchain válido.
        unsafe { swl.destroy_swapchain(old, None) };
        self.swapchain = new_swapchain;
        self.swap_images = new_images;
        self.swap_views = new_views;
        self.swap_extent = extent;
        self.swap_blit = swap_blit;
        self.surface_transform = surface_transform;
        self.pre_transform = pre_transform;
        self.format = format;
        eprintln!(
            "[vulkan] swapchain recriado: {}x{} (blit={}) transform={} pre_transform={}",
            extent.width,
            extent.height,
            swap_blit,
            transform_name(surface_transform),
            transform_name(pre_transform)
        );
        Ok(())
    }

    /// Submete o comando já gravado e espera a fence.
    /// Submete o `self.cmd` gravado com `self.fence` SEM esperar: a espera
    /// fica para o próximo reuso do command buffer (`wait_pending`), de modo
    /// que a GPU executa o frame enquanto a CPU já roda o próximo.
    fn submit_frame(&mut self) -> EmuResult<()> {
        let prof_t0 = if self.prof {
            Some(std::time::Instant::now())
        } else {
            None
        };
        let device = &self.device;
        let cmd = self.cmd;
        // SAFETY: comando gravado; fence válida.
        unsafe {
            device
                .reset_fences(&[self.fence])
                .map_err(|e| EmuError::Gpu(format!("reset_fences: {e}")))?;
            let submit = vk::SubmitInfo::default().command_buffers(std::slice::from_ref(&cmd));
            device
                .queue_submit(self.queue, &[submit], self.fence)
                .map_err(|e| EmuError::Gpu(format!("queue_submit: {e}")))?;
        }
        self.frame_pending = true;
        if let Some(t) = prof_t0 {
            self.prof_wait_ns += t.elapsed().as_nanos() as u64;
        }
        Ok(())
    }

    /// Espera o frame em voo (se houver) terminar — chamar antes de reusar
    /// `self.cmd` (reset) ou de zerar a arena de scratch.
    fn wait_pending(&mut self) -> EmuResult<()> {
        if self.frame_pending {
            // SAFETY: fence válida e já submetida.
            unsafe { self.device.wait_for_fences(&[self.fence], true, u64::MAX) }
                .map_err(|e| EmuError::Gpu(format!("wait_for_fences: {e}")))?;
            self.frame_pending = false;
        }
        for slot in 0..2 {
            if self.frame_pending_slot[slot] {
                let f = self.frame_fences[slot];
                unsafe { self.device.wait_for_fences(&[f], true, u64::MAX) }
                    .map_err(|e| EmuError::Gpu(format!("wait_for_fences(frame): {e}")))?;
                self.frame_pending_slot[slot] = false;
            }
        }
        // Arenas de scratch aposentadas por crescimento: com os dois
        // fences esperados acima, nenhum cmd em voo as referencia.
        for s in self.retired_scratch.drain(..) {
            unsafe {
                self.device.destroy_buffer(s.buffer, None);
                self.device.free_memory(s.memory, None);
            }
        }
        // Fence sinalizada (ou nada em voo): staging aposentado pode morrer.
        for (buf, mem) in self.retired_staging.drain(..) {
            // SAFETY: já esperado acima (ou nunca submetido após aposentadoria).
            unsafe {
                self.device.destroy_buffer(buf, None);
                self.device.free_memory(mem, None);
            }
        }
        // UBOs aposentados por crescimento: com os dois fences esperados
        // acima, nenhum cmd em voo os referencia.
        for (buf, mem) in self.retired_ubos.drain(..) {
            unsafe {
                self.device.destroy_buffer(buf, None);
                self.device.free_memory(mem, None);
            }
        }
        // Slots do anel cuja leitura já terminou voltam ao free-list
        // (com coalescência) — é a aposentadoria por slot do anel.
        if let Some(ring) = &mut self.staging_ring {
            let pending: Vec<u64> = ring.pending_frees.drain(..).collect();
            for off in pending {
                ring.alloc.free(off);
            }
        }
        Ok(())
    }

    /// Espera só a fence do slot de frame (reuso do cmd/scratch dele).
    fn wait_frame_slot(&mut self, slot: usize) -> EmuResult<()> {
        if self.frame_pending_slot[slot] {
            let f = self.frame_fences[slot];
            unsafe { self.device.wait_for_fences(&[f], true, u64::MAX) }
                .map_err(|e| EmuError::Gpu(format!("wait_for_fences(frame slot): {e}")))?;
            self.frame_pending_slot[slot] = false;
        }
        // Com os dois slots ociosos (e nada no cmd de upload), arenas
        // aposentadas por crescimento podem morrer já aqui — mantém o
        // pico retido limitado a um frame entre drenos.
        if !self.frame_pending_slot[0] && !self.frame_pending_slot[1] && !self.frame_pending {
            for (buf, mem) in self.retired_ubos.drain(..) {
                unsafe {
                    self.device.destroy_buffer(buf, None);
                    self.device.free_memory(mem, None);
                }
            }
        }
        if !self.frame_pending_slot[0]
            && !self.frame_pending_slot[1]
            && !self.frame_pending
            && !self.retired_scratch.is_empty()
        {
            for s in self.retired_scratch.drain(..) {
                unsafe {
                    self.device.destroy_buffer(s.buffer, None);
                    self.device.free_memory(s.memory, None);
                }
            }
        }
        Ok(())
    }

    /// Submete o cmd do slot de frame (já gravado/encerrado) com a fence
    /// dele, sem esperar — a espera fica no reuso do slot (2 frames depois).
    fn submit_frame_slot(&mut self, slot: usize) -> EmuResult<()> {
        let cmd = self.frame_cmds[slot];
        let fence = self.frame_fences[slot];
        unsafe {
            self.device
                .reset_fences(&[fence])
                .map_err(|e| EmuError::Gpu(format!("reset_fences(frame): {e}")))?;
            let submit = vk::SubmitInfo::default().command_buffers(std::slice::from_ref(&cmd));
            let prof_q_t0 = if self.prof {
                Some(std::time::Instant::now())
            } else {
                None
            };
            let r = self.device.queue_submit(self.queue, &[submit], fence);
            if let Some(t) = prof_q_t0 {
                self.prof_queue_submit_ns += t.elapsed().as_nanos() as u64;
            }
            r.map_err(|e| EmuError::Gpu(format!("queue_submit(frame): {e}")))?;
        }
        self.frame_pending_slot[slot] = true;
        Ok(())
    }

    /// Garante a imagem de profundidade (D32_SFLOAT) no extent do alvo.
    /// Recria quando o extent muda (e invalida o framebuffer). O jogo
    /// cria depth-stencil e depende do teste Z; sem ele a grama (desenhada
    /// por último) cobre a pista de terra que está por cima dela.
    fn ensure_depth(&mut self) -> EmuResult<()> {
        if self.depth_extent == Some(self.rt_extent) && self.depth_view.is_some() {
            return Ok(());
        }
        if let Some(view) = self.depth_view.take() {
            unsafe { self.device.destroy_image_view(view, None) };
        }
        if let Some(image) = self.depth_image.take() {
            unsafe { self.device.destroy_image(image, None) };
        }
        if let Some(mem) = self.depth_memory.take() {
            unsafe { self.device.free_memory(mem, None) };
        }
        if let Some(fb) = self.framebuffer.take() {
            unsafe { self.device.destroy_framebuffer(fb, None) };
        }
        self.depth_extent = None;
        let (image, memory, view) = self.create_depth_image(self.rt_extent)?;
        self.depth_image = Some(image);
        self.depth_memory = Some(memory);
        self.depth_view = Some(view);
        self.depth_extent = Some(self.rt_extent);
        Ok(())
    }

    /// Imagem de profundidade D32 + memória + view num extent (back
    /// buffer e cada render target têm a sua: o depth do passe de
    /// sombra não pode vazar para o passe principal nem vice-versa).
    fn create_depth_image(
        &self,
        extent: Extent2D,
    ) -> EmuResult<(vk::Image, vk::DeviceMemory, vk::ImageView)> {
        let ci = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(vk::Format::D32_SFLOAT)
            .extent(vk::Extent3D {
                width: extent.width.max(1),
                height: extent.height.max(1),
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        // SAFETY: ci válido.
        let image = unsafe { self.device.create_image(&ci, None) }
            .map_err(|e| EmuError::Gpu(format!("create_image (depth): {e}")))?;
        // SAFETY: image válida.
        let req = unsafe { self.device.get_image_memory_requirements(image) };
        let mem_type = find_memory_type(
            &self.instance,
            self.physical,
            req.memory_type_bits,
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        )
        .or_else(|_| {
            find_memory_type(
                &self.instance,
                self.physical,
                req.memory_type_bits,
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
            )
        })?;
        let alloc = vk::MemoryAllocateInfo::default()
            .allocation_size(req.size)
            .memory_type_index(mem_type);
        // SAFETY: alloc válido.
        let memory = unsafe { self.device.allocate_memory(&alloc, None) }
            .map_err(|e| EmuError::Gpu(format!("allocate_memory (depth): {e}")))?;
        // SAFETY: image e memory válidos.
        unsafe { self.device.bind_image_memory(image, memory, 0) }
            .map_err(|e| EmuError::Gpu(format!("bind_image_memory (depth): {e}")))?;
        let view = create_image_view(
            &self.device,
            image,
            vk::Format::D32_SFLOAT,
            vk::ImageAspectFlags::DEPTH,
        )?;
        Ok((image, memory, view))
    }

    /// Garante framebuffer/depth/view de 1 nível de uma textura alvo e
    /// devolve (extent, formato, imagem, framebuffer, layout atual).
    /// `None` = textura destruída ou sem COLOR_ATTACHMENT.
    fn ensure_rt_target(
        &mut self,
        res: GpuResource,
    ) -> EmuResult<Option<(Extent2D, vk::Format, vk::Image, vk::Framebuffer, vk::ImageLayout)>> {
        let (extent, format, image, layout, capable, has_fb) = match self.textures.get(&res) {
            Some(t) => (
                t.extent,
                t.vk_format,
                t.image,
                t.layout,
                t.rt_capable,
                t.rt_framebuffer.is_some(),
            ),
            None => return Ok(None),
        };
        if !capable {
            return Ok(None);
        }
        if !has_fb {
            let rt_view = create_image_view(
                &self.device,
                image,
                format,
                vk::ImageAspectFlags::COLOR,
            )?;
            let (d_image, d_memory, d_view) = self.create_depth_image(extent)?;
            let render_pass = self.render_pass(0, format)?;
            let attachments = [rt_view, d_view];
            let ci = vk::FramebufferCreateInfo::default()
                .render_pass(render_pass)
                .attachments(&attachments)
                .width(extent.width.max(1))
                .height(extent.height.max(1))
                .layers(1);
            // SAFETY: create_info válido; views do mesmo extent.
            let fb = unsafe { self.device.create_framebuffer(&ci, None) }
                .map_err(|e| EmuError::Gpu(format!("create_framebuffer (RT): {e}")))?;
            if let Some(t) = self.textures.get_mut(&res) {
                t.rt_view = Some(rt_view);
                t.rt_framebuffer = Some(fb);
                t.rt_depth_image = Some(d_image);
                t.rt_depth_memory = Some(d_memory);
                t.rt_depth_view = Some(d_view);
            }
        }
        let fb = self
            .textures
            .get(&res)
            .and_then(|t| t.rt_framebuffer)
            .ok_or_else(|| EmuError::Gpu("RT sem framebuffer".to_string()))?;
        Ok(Some((extent, format, image, fb, layout)))
    }

    /// Fecha o segmento do alvo corrente (Clear/draws acumulados).
    fn close_current_segment(&mut self) -> PassSegment {
        PassSegment {
            target: self.cur_target,
            clear: self.clear_pending.take(),
            depth_clear: self.depth_clear_pending.take(),
            stencil_clear: self.stencil_clear_pending.take(),
            clear_rects: std::mem::take(&mut self.cur_clear_rects),
            draws: std::mem::take(&mut self.pending_draws),
        }
    }

    /// Todos os segmentos aguardando execução, em ordem. Segmentos
    /// vazios (sem Clear nem draws — troca de alvo sem uso) são
    /// descartados, exceto quando não sobra nenhum: aí um segmento do
    /// back buffer vazio reproduz o Present só-clear de antes.
    fn take_segments(&mut self) -> Vec<FrameOp> {
        let mut segs = std::mem::take(&mut self.pending_passes);
        segs.push(FrameOp::Pass(self.close_current_segment()));
        segs.retain(|op| match op {
            FrameOp::Copy { .. } => true,
            FrameOp::Pass(g) => {
                !g.draws.is_empty()
                    || g.clear.is_some()
                    || g.depth_clear.is_some()
                    || g.stencil_clear.is_some()
                    || !g.clear_rects.is_empty()
            }
        });
        if segs.is_empty() {
            segs.push(FrameOp::Pass(PassSegment {
                target: None,
                clear: None,
                depth_clear: None,
                stencil_clear: None,
                clear_rects: Vec::new(),
                draws: Vec::new(),
            }));
        }
        segs
    }

    /// Executa os segmentos em ordem, resolvendo CLEAR vs LOAD por
    /// alvo: o 1º segmento de um alvo no frame limpa cor/depth se o
    /// jogo não limpou (Present: back buffer nasce preto/depth 1.0,
    /// como antes; RT nunca renderizado idem) e os seguintes
    /// preservam (LOAD) o que o segmento anterior do mesmo alvo fez —
    /// é o que mantém o céu do passe principal quando o jogo volta do
    /// shadow map sem Clear. No flush de readback (`present=false`) o
    /// 1º segmento do back buffer preserva o frame apresentado.
    /// `merge_last_main`: o último segmento, se for do back buffer com
    /// draws, fica com o cmd aberto p/ o blit do Present mesclar no
    /// mesmo submit (devolve `true` nesse caso).
    fn execute_segments(
        &mut self,
        segments: Vec<FrameOp>,
        present: bool,
        merge_last_main: bool,
    ) -> EmuResult<bool> {
        let n = segments.len();
        // Diagnóstico (`EMU_RTLOG_FROM=<present#>`): segmentos de cada
        // frame a partir do Present N — alvo, clear e nº de draws.
        if present {
            self.present_seq += 1;
            let from: u64 = std::env::var("EMU_RTLOG_FROM")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(u64::MAX);
            if self.present_seq >= from {
                for (i, op) in segments.iter().enumerate() {
                    match op {
                        FrameOp::Pass(g) => eprintln!(
                            "[rtlog] present={} seg={}/{} target={:?} clear={:?} depth_clear={:?} clear_rects={} draws={}",
                            self.present_seq,
                            i,
                            n,
                            g.target.map(|t| t.0),
                            g.clear.map(|c| (c.r, c.g, c.b, c.a)),
                            g.depth_clear,
                            g.clear_rects.len(),
                            g.draws.len()
                        ),
                        FrameOp::Copy { src, dst, rects } => eprintln!(
                            "[rtlog] present={} seg={}/{} copy src={:?} dst={:?} rects={rects:?}",
                            self.present_seq,
                            i,
                            n,
                            src.map(|t| t.0),
                            dst.map(|t| t.0)
                        ),
                    }
                }
            }
        }
        let mut seen: Vec<Option<GpuResource>> = Vec::new();
        let mut merged = false;
        for (i, op) in segments.into_iter().enumerate() {
            let seg = match op {
                FrameOp::Copy { src, dst, rects } => {
                    // O destino passa a ter conteúdo: um segmento
                    // seguinte nele sem Clear preserva (LOAD).
                    if !seen.contains(&dst) {
                        seen.push(dst);
                    }
                    self.execute_copy(src, dst, &rects)?;
                    continue;
                }
                FrameOp::Pass(seg) => seg,
            };
            let first = !seen.contains(&seg.target);
            if first {
                seen.push(seg.target);
            }
            let rendered_before = match seg.target {
                None => self.rt_layout != vk::ImageLayout::UNDEFINED,
                Some(res) => self
                    .textures
                    .get(&res)
                    .map(|t| t.rt_rendered)
                    .unwrap_or(false),
            };
            let black = ClearColor {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            };
            let flushed_main = present && seg.target.is_none() && self.main_flushed;
            // Segmento só de clears parciais preserva o resto do alvo:
            // nunca ganha o clear preto implícito do 1º segmento.
            let only_rect_clears = seg.clear.is_none() && !seg.clear_rects.is_empty();
            let color = seg.clear.or(if first
                && !only_rect_clears
                && !flushed_main
                && (present || !rendered_before)
            {
                Some(black)
            } else {
                None
            });
            let depth = seg
                .depth_clear
                .or(if first && !flushed_main && (present || !rendered_before) {
                    Some(1.0)
                } else {
                    None
                });
            let stencil = seg.stencil_clear.unwrap_or(0);
            let wait = !(merge_last_main && i + 1 == n && seg.target.is_none() && !seg.draws.is_empty());
            merged = !wait;
            if !present && seg.target.is_none() {
                self.main_flushed = true;
            }
            self.record_and_submit_frame(seg, color, depth, stencil, wait)?;
        }
        if present {
            self.main_flushed = false;
        }
        Ok(merged)
    }

    /// `CopyRects` GPU: blit (NEAREST, mesmo tamanho — converte
    /// formato, ex. back buffer B8G8R8A8 → textura A8R8G8B8) dos
    /// retângulos da fonte p/ o destino, na ordem do frame. Layouts:
    /// fonte sai em TRANSFER_SRC (back buffer) ou SHADER_READ_ONLY
    /// (textura), destino idem — o estado que o próximo segmento /
    /// amostragem espera.
    fn execute_copy(
        &mut self,
        src: Option<GpuResource>,
        dst: Option<GpuResource>,
        rects: &[((i32, i32, i32, i32), (i32, i32))],
    ) -> EmuResult<()> {
        let resolve = |this: &Self, t: Option<GpuResource>| match t {
            None => Some((this.rt_image, this.rt_extent, this.rt_layout)),
            Some(res) => this
                .textures
                .get(&res)
                .filter(|tex| tex.rt_capable)
                .map(|tex| (tex.image, tex.extent, tex.layout)),
        };
        let (Some((src_image, src_extent, src_layout)), Some((dst_image, dst_extent, dst_layout))) =
            (resolve(self, src), resolve(self, dst))
        else {
            return Ok(());
        };
        if src_image == dst_image {
            return Ok(());
        }
        let slot = self.frame_slot;
        self.wait_frame_slot(slot)?;
        let device = &self.device;
        let cmd = self.frame_cmds[slot];
        let range = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .base_mip_level(0)
            .level_count(1)
            .base_array_layer(0)
            .layer_count(1);
        let barrier = |image, old, new, src_access, dst_access| {
            vk::ImageMemoryBarrier::default()
                .old_layout(old)
                .new_layout(new)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(image)
                .subresource_range(range)
                .src_access_mask(src_access)
                .dst_access_mask(dst_access)
        };
        unsafe {
            device
                .reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty())
                .map_err(|e| EmuError::Gpu(format!("reset_command_buffer(copy): {e}")))?;
            let begin = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            device
                .begin_command_buffer(cmd, &begin)
                .map_err(|e| EmuError::Gpu(format!("begin_command_buffer(copy): {e}")))?;
            let to_transfer = [
                barrier(
                    src_image,
                    src_layout,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    vk::AccessFlags::COLOR_ATTACHMENT_WRITE | vk::AccessFlags::SHADER_READ,
                    vk::AccessFlags::TRANSFER_READ,
                ),
                barrier(
                    dst_image,
                    dst_layout,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    vk::AccessFlags::SHADER_READ,
                    vk::AccessFlags::TRANSFER_WRITE,
                ),
            ];
            device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT
                    | vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &to_transfer,
            );
            for &((l, t, r, b), (dx, dy)) in rects {
                let l = l.clamp(0, src_extent.width as i32);
                let t = t.clamp(0, src_extent.height as i32);
                let r = r.clamp(l, src_extent.width as i32);
                let b = b.clamp(t, src_extent.height as i32);
                let dx = dx.clamp(0, dst_extent.width as i32);
                let dy = dy.clamp(0, dst_extent.height as i32);
                let w = (r - l).min(dst_extent.width as i32 - dx);
                let h = (b - t).min(dst_extent.height as i32 - dy);
                if w <= 0 || h <= 0 {
                    continue;
                }
                let region = vk::ImageBlit::default()
                    .src_subresource(
                        vk::ImageSubresourceLayers::default()
                            .aspect_mask(vk::ImageAspectFlags::COLOR)
                            .mip_level(0)
                            .base_array_layer(0)
                            .layer_count(1),
                    )
                    .src_offsets([
                        vk::Offset3D { x: l, y: t, z: 0 },
                        vk::Offset3D { x: l + w, y: t + h, z: 1 },
                    ])
                    .dst_subresource(
                        vk::ImageSubresourceLayers::default()
                            .aspect_mask(vk::ImageAspectFlags::COLOR)
                            .mip_level(0)
                            .base_array_layer(0)
                            .layer_count(1),
                    )
                    .dst_offsets([
                        vk::Offset3D { x: dx, y: dy, z: 0 },
                        vk::Offset3D { x: dx + w, y: dy + h, z: 1 },
                    ]);
                device.cmd_blit_image(
                    cmd,
                    src_image,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    dst_image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    std::slice::from_ref(&region),
                    vk::Filter::NEAREST,
                );
            }
            let src_final = if src.is_none() {
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL
            } else {
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
            };
            let dst_final = if dst.is_none() {
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL
            } else {
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
            };
            let from_transfer = [
                barrier(
                    src_image,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    src_final,
                    vk::AccessFlags::TRANSFER_READ,
                    vk::AccessFlags::SHADER_READ,
                ),
                barrier(
                    dst_image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    dst_final,
                    vk::AccessFlags::TRANSFER_WRITE,
                    vk::AccessFlags::SHADER_READ,
                ),
            ];
            device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &from_transfer,
            );
            device
                .end_command_buffer(cmd)
                .map_err(|e| EmuError::Gpu(format!("end_command_buffer(copy): {e}")))?;
        }
        match src {
            None => self.rt_layout = vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            Some(res) => {
                if let Some(tex) = self.textures.get_mut(&res) {
                    tex.layout = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
                }
            }
        }
        match dst {
            None => self.rt_layout = vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            Some(res) => {
                if let Some(tex) = self.textures.get_mut(&res) {
                    tex.layout = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
                    tex.rt_rendered = true;
                }
            }
        }
        self.submit_frame_slot(slot)?;
        self.frame_slot ^= 1;
        Ok(())
    }

    /// Render pass do alvo: anexo de cor no `format` do alvo + depth
    /// D32. Modo: bit0 = cor LOAD (senão CLEAR), bit1 = depth LOAD
    /// (senão CLEAR) — os 4 combos existem porque um frame pode ter
    /// vários segmentos no mesmo alvo (passe principal, sombra em RT,
    /// volta ao principal sem Clear: cor e depth do principal têm que
    /// ser preservados, LOAD/LOAD; a sombra limpa cor+depth no RT).
    /// Depth sempre `storeOp=STORE`: com DONT_CARE o segmento seguinte
    /// no mesmo alvo leria depth indefinido no LOAD.
    fn render_pass(&mut self, mode: u8, format: vk::Format) -> EmuResult<vk::RenderPass> {
        let key = (mode, format.as_raw() as u32);
        if let Some(rp) = self.render_passes.get(&key) {
            return Ok(*rp);
        }
        let attachment = vk::AttachmentDescription::default()
            .format(format)
            .samples(vk::SampleCountFlags::TYPE_1)
            .load_op(if mode & 1 != 0 {
                vk::AttachmentLoadOp::LOAD
            } else {
                vk::AttachmentLoadOp::CLEAR
            })
            .store_op(vk::AttachmentStoreOp::STORE)
            .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
            .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
            .initial_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .final_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
        let depth_attachment = vk::AttachmentDescription::default()
            .format(vk::Format::D32_SFLOAT)
            .samples(vk::SampleCountFlags::TYPE_1)
            .load_op(if mode & 2 != 0 {
                vk::AttachmentLoadOp::LOAD
            } else {
                vk::AttachmentLoadOp::CLEAR
            })
            .store_op(vk::AttachmentStoreOp::STORE)
            .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
            .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
            .initial_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
            .final_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
        let color_ref = vk::AttachmentReference::default()
            .attachment(0)
            .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
        let depth_ref = vk::AttachmentReference::default()
            .attachment(1)
            .layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
        let subpass = vk::SubpassDescription::default()
            .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
            .color_attachments(std::slice::from_ref(&color_ref))
            .depth_stencil_attachment(&depth_ref);
        let dep = vk::SubpassDependency::default()
            .src_subpass(vk::SUBPASS_EXTERNAL)
            .dst_subpass(0)
            .src_stage_mask(
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT
                    | vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS
                    | vk::PipelineStageFlags::FRAGMENT_SHADER,
            )
            .dst_stage_mask(
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT
                    | vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS,
            )
            .src_access_mask(vk::AccessFlags::SHADER_READ)
            .dst_access_mask(
                vk::AccessFlags::COLOR_ATTACHMENT_WRITE
                    | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
            );
        let attachments = [attachment, depth_attachment];
        let ci = vk::RenderPassCreateInfo::default()
            .attachments(&attachments)
            .subpasses(std::slice::from_ref(&subpass))
            .dependencies(std::slice::from_ref(&dep));
        // SAFETY: create_info válido.
        let rp = unsafe { self.device.create_render_pass(&ci, None) }
            .map_err(|e| EmuError::Gpu(format!("create_render_pass: {e}")))?;
        self.render_passes.insert(key, rp);
        Ok(rp)
    }

    /// Framebuffer sobre `rt_view` + `depth_view`, no extent corrente.
    fn framebuffer(&mut self) -> EmuResult<vk::Framebuffer> {
        self.ensure_depth()?;
        if let Some(fb) = self.framebuffer {
            if self.fb_extent == Some(self.rt_extent) {
                return Ok(fb);
            }
            // SAFETY: framebuffer válido.
            unsafe { self.device.destroy_framebuffer(fb, None) };
            self.framebuffer = None;
        }
        let render_pass = self.render_pass(0, vk::Format::B8G8R8A8_UNORM)?;
        let depth_view = self
            .depth_view
            .ok_or_else(|| EmuError::Gpu("framebuffer sem depth_view".to_string()))?;
        let attachments = [self.rt_view, depth_view];
        let ci = vk::FramebufferCreateInfo::default()
            .render_pass(render_pass)
            .attachments(&attachments)
            .width(self.rt_extent.width)
            .height(self.rt_extent.height)
            .layers(1);
        // SAFETY: create_info válido; `rt_view` e extent válidos.
        let fb = unsafe { self.device.create_framebuffer(&ci, None) }
            .map_err(|e| EmuError::Gpu(format!("create_framebuffer: {e}")))?;
        self.framebuffer = Some(fb);
        self.fb_extent = Some(self.rt_extent);
        Ok(fb)
    }

    /// Layout de pipeline: inclui o descriptor set das texturas (binding 0,
    /// sampler combinado). O FS difuso não o declara — um set declarado no
    /// layout e não usado pelo shader é legal, e não amarrar o set também é.
    fn pipeline_layout(&mut self) -> EmuResult<vk::PipelineLayout> {
        if let Some(l) = self.pipeline_layout {
            return Ok(l);
        }
        let set_layout = self.descriptor_set_layout()?;
        let ubo_layout = self.ubo_set_layout()?;
        // Push constants do VS de transformação: 72 bytes (mat4 ajustada
        // + tci + viewer) — cabe no mínimo garantido de 128 em qualquer
        // device 1.1. A world_view (64B) vai no UBO dinâmico (set 1).
        // Layout compartilhado com todos os pipelines; quem não usa
        // simplesmente não empurra nada.
        let push_range = vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::VERTEX)
            .offset(0)
            .size(if self.use_push_wv {
                136
            } else if self.use_vs_transform {
                72
            } else {
                64
            });
        let layouts = [set_layout, ubo_layout];
        let ci = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&layouts)
            .push_constant_ranges(std::slice::from_ref(&push_range));
        // SAFETY: create_info válido (um set layout).
        let layout = unsafe { self.device.create_pipeline_layout(&ci, None) }
            .map_err(|e| EmuError::Gpu(format!("create_pipeline_layout: {e}")))?;
        self.pipeline_layout = Some(layout);
        Ok(layout)
    }

    /// Layout do descriptor set das texturas: binding 0, sampler combinado,
    /// visível no fragment shader.
    fn descriptor_set_layout(&mut self) -> EmuResult<vk::DescriptorSetLayout> {
        if let Some(l) = self.descriptor_set_layout {
            return Ok(l);
        }
        let binding = vk::DescriptorSetLayoutBinding::default()
            .binding(0)
            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::FRAGMENT);
        let ci =
            vk::DescriptorSetLayoutCreateInfo::default().bindings(std::slice::from_ref(&binding));
        // SAFETY: create_info válido.
        let layout = unsafe { self.device.create_descriptor_set_layout(&ci, None) }
            .map_err(|e| EmuError::Gpu(format!("create_descriptor_set_layout: {e}")))?;
        self.descriptor_set_layout = Some(layout);
        Ok(layout)
    }

    /// Layout do set 1: binding 0 = UBO da world_view (vertex).
    fn ubo_set_layout(&mut self) -> EmuResult<vk::DescriptorSetLayout> {
        if let Some(l) = self.ubo_set_layout {
            return Ok(l);
        }
        let binding = vk::DescriptorSetLayoutBinding::default()
            .binding(0)
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::VERTEX);
        let ci =
            vk::DescriptorSetLayoutCreateInfo::default().bindings(std::slice::from_ref(&binding));
        // SAFETY: create_info válido.
        let layout = unsafe { self.device.create_descriptor_set_layout(&ci, None) }
            .map_err(|e| EmuError::Gpu(format!("create_descriptor_set_layout(ubo): {e}")))?;
        self.ubo_set_layout = Some(layout);
        Ok(layout)
    }

    /// Cria uma alocação UBO nova para o slot (buffer mapeado persistente +
    /// descriptor set apontando os primeiros 64 bytes; offsets dinâmicos
    /// selecionam a cópia de cada draw).
    fn ubo_new_alloc(&mut self, slot: usize, size: u64) -> EmuResult<()> {
        let (buffer, memory) = create_host_buffer(
            &self.instance,
            &self.device,
            self.physical,
            size,
            vk::BufferUsageFlags::UNIFORM_BUFFER,
        )?;
        // Mapeamento persistente (como a arena de scratch).
        let mapped = unsafe {
            self.device
                .map_memory(memory, 0, size, vk::MemoryMapFlags::empty())
                .map_err(|e| EmuError::Gpu(format!("map_memory(ubo): {e}")))?
        } as usize;
        let layout = self.ubo_set_layout()?;
        let pool = self.descriptor_pool_current()?;
        let ai = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(pool)
            .set_layouts(std::slice::from_ref(&layout));
        // SAFETY: pool/layout válidos.
        let sets = unsafe { self.device.allocate_descriptor_sets(&ai) }
            .map_err(|e| EmuError::Gpu(format!("allocate_descriptor_sets(ubo): {e}")))?;
        let set = sets[0];
        let info = vk::DescriptorBufferInfo::default()
            .buffer(buffer)
            .offset(0)
            .range(64);
        let write = vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(0)
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
            .buffer_info(std::slice::from_ref(&info));
        // SAFETY: set/info válidos.
        unsafe { self.device.update_descriptor_sets(&[write], &[]) };
        self.ubo_slots[slot].push(UboAlloc {
            buffer,
            memory,
            set,
            size,
            mapped,
        });
        self.ubo_offsets[slot] = 0;
        Ok(())
    }

    /// Escreve a world_view do draw no UBO do slot (offset dinâmico
    /// alinhado a `minUniformBufferOffsetAlignment` consultado no init)
    /// e devolve (set, offset) p/ amarrar no draw. Overflow no meio do
    /// frame aloca um UBO/set NOVOS (os binds já gravados seguem
    /// referenciando o antigo, aposentado após os fences).
    fn ubo_write_wv(&mut self, slot: usize, wv: &[f32; 16]) -> EmuResult<(vk::DescriptorSet, u32)> {
        let align = self.ubo_align.max(16);
        if self.ubo_slots[slot].is_empty() {
            self.ubo_new_alloc(slot, 1 << 20)?;
        }
        let mut off = self.ubo_offsets[slot].next_multiple_of(align);
        let cur_size = self.ubo_slots[slot].last().unwrap().size;
        if off + 64 > cur_size {
            let new_size = (cur_size * 4).min(64 << 20);
            if new_size <= cur_size {
                // Teto absoluto: espera tudo e reusa do zero (o cmd em
                // gravação ainda não foi submetido; binds anteriores ao
                // mesmo set com offsets antigos ficam inválidos — só
                // acontece com >1M draws de transform/frame, irreal).
                self.wait_pending()?;
                let first = self.ubo_slots[slot].remove(0);
                unsafe {
                    self.device.unmap_memory(first.memory);
                    self.device.destroy_buffer(first.buffer, None);
                    self.device.free_memory(first.memory, None);
                }
                self.ubo_offsets[slot] = 0;
                off = 0;
            } else {
                let old = self.ubo_slots[slot].pop().unwrap();
                unsafe { self.device.unmap_memory(old.memory) };
                self.retired_ubos.push((old.buffer, old.memory));
                self.ubo_new_alloc(slot, new_size)?;
                off = 0;
            }
        }
        let alloc = self.ubo_slots[slot].last().unwrap();
        let set = alloc.set;
        let mapped = alloc.mapped;
        // SAFETY: slot dentro do buffer mapeado (verificado acima);
        // `wv` são 16 floats válidos do chamador.
        unsafe {
            std::ptr::copy_nonoverlapping(
                wv.as_ptr() as *const u8,
                (mapped + off as usize) as *mut u8,
                64,
            );
        }
        self.ubo_offsets[slot] = off + 64;
        Ok((set, off as u32))
    }

    /// Cria UM pool de 1024 sets com `FREE_DESCRIPTOR_SET` e o registra
    /// (o último da lista é o corrente). Pools extras são criados sob
    /// demanda quando o corrente lota — estourar o pool nunca derruba a
    /// criação de textura (antes propagava Err e vazava a imagem).
    fn descriptor_pool_new(&mut self) -> EmuResult<vk::DescriptorPool> {
        let size = vk::DescriptorPoolSize::default()
            .ty(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .descriptor_count(1024);
        let ubo_size = vk::DescriptorPoolSize::default()
            .ty(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
            .descriptor_count(64);
        let pool_sizes = [size, ubo_size];
        let ci = vk::DescriptorPoolCreateInfo::default()
            .flags(vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET)
            .pool_sizes(&pool_sizes)
            .max_sets(1024);
        // SAFETY: create_info válido.
        let pool = unsafe { self.device.create_descriptor_pool(&ci, None) }
            .map_err(|e| EmuError::Gpu(format!("create_descriptor_pool: {e}")))?;
        self.descriptor_pools.push(pool);
        Ok(pool)
    }

    fn descriptor_pool_current(&mut self) -> EmuResult<vk::DescriptorPool> {
        if let Some(p) = self.descriptor_pools.last() {
            return Ok(*p);
        }
        self.descriptor_pool_new()
    }

    /// Sampler para um `sampler_state` do stage 0 (MAG/MIN/ADDRESSU/V
    /// D3D8 empacotados), cacheado por estado. Antes era um sampler
    /// LINEAR/WRAP fixo: jogos que pedem D3DTEXF_POINT (o Bob Esponja
    /// nos fundos 2D em tiles 256×256) ganhavam bleeding linear na
    /// borda dos tiles — com WRAP, a borda mistura o texel do lado
    /// oposto e aparece a costura fina de 1px entre tiles.
    fn sampler(&mut self, state: u32) -> EmuResult<vk::Sampler> {
        if let Some(s) = self.samplers.get(&state) {
            return Ok(*s);
        }
        // D3DTEXF: NONE=0, POINT=1, LINEAR=2, ANISOTROPIC=3 (sem
        // anisotropia real aqui: LINEAR), PYRAMIDALQUAD/GAUSSIANQUAD=6/7.
        let filter = |v: u32| match v {
            2 | 3 | 6 | 7 => vk::Filter::LINEAR,
            _ => vk::Filter::NEAREST,
        };
        // D3DTADDRESS: WRAP=1, MIRROR=2, CLAMP=3, BORDER=4, MIRRORONCE=5.
        let address = |v: u32| match v {
            2 => vk::SamplerAddressMode::MIRRORED_REPEAT,
            3 => vk::SamplerAddressMode::CLAMP_TO_EDGE,
            4 => vk::SamplerAddressMode::CLAMP_TO_BORDER,
            5 => vk::SamplerAddressMode::MIRROR_CLAMP_TO_EDGE,
            _ => vk::SamplerAddressMode::REPEAT,
        };
        let ci = vk::SamplerCreateInfo::default()
            .mag_filter(filter(state & 0xFF))
            .min_filter(filter((state >> 8) & 0xFF))
            .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
            .address_mode_u(address((state >> 16) & 0xFF))
            .address_mode_v(address((state >> 24) & 0xFF))
            .address_mode_w(address((state >> 16) & 0xFF))
            .mip_lod_bias(0.0)
            .anisotropy_enable(false)
            .min_lod(0.0)
            .max_lod(15.0);
        // SAFETY: create_info válido.
        let sampler = unsafe { self.device.create_sampler(&ci, None) }
            .map_err(|e| EmuError::Gpu(format!("create_sampler: {e}")))?;
        self.samplers.insert(state, sampler);
        Ok(sampler)
    }

    /// Aloca um descriptor set para uma textura e o aponta para
    /// (`view`, sampler compartilhado). Devolve `(set, pool_dono)` — o
    /// pool vai para a textura para o destroy liberar o set. Se o pool
    /// corrente lotar (`ERROR_OUT_OF_POOL_MEMORY`), cria um pool extra
    /// de 1024 e tenta de novo (não propaga o estouro).
    fn texture_descriptor_set(
        &mut self,
        view: vk::ImageView,
        sampler_state: u32,
    ) -> EmuResult<(vk::DescriptorSet, vk::DescriptorPool)> {
        let layout = self.descriptor_set_layout()?;
        let sampler = self.sampler(sampler_state)?;
        for attempt in 0..2 {
            let pool = self.descriptor_pool_current()?;
            let ai = vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(pool)
                .set_layouts(std::slice::from_ref(&layout));
            // SAFETY: pool/layout válidos.
            let sets = match unsafe { self.device.allocate_descriptor_sets(&ai) } {
                Ok(s) => s,
                Err(e) if e == vk::Result::ERROR_OUT_OF_POOL_MEMORY && attempt == 0 => {
                    self.descriptor_pool_new()?;
                    continue;
                }
                Err(e) => return Err(EmuError::Gpu(format!("allocate_descriptor_sets: {e}"))),
            };
            let set = sets[0];
            let image_info = vk::DescriptorImageInfo::default()
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                .image_view(view)
                .sampler(sampler);
            let write = vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(0)
                .dst_array_element(0)
                .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                .image_info(std::slice::from_ref(&image_info));
            // SAFETY: set/view/sampler válidos.
            unsafe { self.device.update_descriptor_sets(&[write], &[]) };
            return Ok((set, pool));
        }
        Err(EmuError::Gpu("allocate_descriptor_sets: pool cheio".into()))
    }

    /// Cria o anel de staging com `size` bytes (um `vkAllocateMemory`) e
    /// o mapeia uma vez (persistente, como a arena de scratch).
    fn staging_ring_create(&mut self, size: u64) -> EmuResult<()> {
        let size = size.max(1);
        let (buffer, memory) = create_host_buffer(
            &self.instance,
            &self.device,
            self.physical,
            size,
            vk::BufferUsageFlags::TRANSFER_SRC,
        )?;
        // SAFETY: memória host-visible + coerente, recém-criada.
        let ptr = match unsafe {
            self.device
                .map_memory(memory, 0, size, vk::MemoryMapFlags::empty())
        } {
            Ok(p) => p,
            Err(e) => {
                // Sem vazar buffer/memória recém-criados no erro de map.
                unsafe {
                    self.device.destroy_buffer(buffer, None);
                    self.device.free_memory(memory, None);
                }
                return Err(EmuError::Gpu(format!("map_memory (anel staging): {e}")));
            }
        };
        self.staging_ring_allocs += 1;
        self.staging_ring = Some(StagingRing {
            buffer,
            memory,
            size,
            mapped: ptr as usize,
            alloc: FreeListAllocator::new(size),
            pending_frees: Vec::new(),
        });
        Ok(())
    }

    /// Destrói o anel. Pré-condição: nada em voo lendo o buffer (quem
    /// chama esperou o fence ou está no Drop com o device idle).
    fn staging_ring_destroy(&mut self) {
        if let Some(ring) = self.staging_ring.take() {
            // SAFETY: mapeamento nosso, ainda não desmapeado.
            unsafe {
                self.device.unmap_memory(ring.memory);
                self.device.destroy_buffer(ring.buffer, None);
                self.device.free_memory(ring.memory, None);
            }
        }
    }

    /// Adquire um slot de staging de `size` bytes para escrita imediata
    /// da CPU. Caminho feliz: slot do anel persistente (sem
    /// alloc/map por upload). Se o anel estiver cheio de slots em voo,
    /// espera SÓ o fence em voo (`wait_pending` recolhe os slots) e
    /// tenta de novo; se o upload excede o anel, cresce o anel (esperando
    /// antes de destruir o antigo). Qualquer falha de criação do anel cai
    /// para o buffer dedicado do caminho antigo (`Owned`, aposentado em
    /// `retired_staging`) — nunca derruba o upload por isso.
    fn staging_acquire(&mut self, size: usize) -> EmuResult<StagingLease> {
        const RING_BASE: u64 = 4 * 1024 * 1024;
        const ALIGN: u64 = 256;
        let size = size.max(1) as u64;
        let owned_fallback = |gpu: &mut Self| -> EmuResult<StagingLease> {
            let (buffer, memory) = create_host_buffer(
                &gpu.instance,
                &gpu.device,
                gpu.physical,
                size,
                vk::BufferUsageFlags::TRANSFER_SRC,
            )?;
            // SAFETY: memória host-visible + coerente, recém-criada.
            let ptr = unsafe {
                gpu.device
                    .map_memory(memory, 0, size, vk::MemoryMapFlags::empty())
                    .map_err(|e| EmuError::Gpu(format!("map_memory (staging): {e}")))?
            };
            gpu.staging_uploads_owned += 1;
            Ok(StagingLease::Owned {
                buffer,
                memory,
                ptr: ptr as usize,
            })
        };
        if self.staging_ring.is_none() {
            let want = RING_BASE.max(size.next_power_of_two());
            if self.staging_ring_create(want).is_err() {
                let _ = self.staging_ring.take();
                return owned_fallback(self);
            }
        }
        // Upload maior que o anel inteiro: cresce (espera 1ª p/ não
        // destruir buffer que a GPU ainda lê).
        if size.next_multiple_of(ALIGN) > self.staging_ring.as_ref().unwrap().alloc.capacity() {
            if size <= 256 * 1024 * 1024 {
                self.wait_pending()?;
                self.staging_ring_destroy();
                let want = RING_BASE.max(size.next_power_of_two());
                if self.staging_ring_create(want).is_err() {
                    let _ = self.staging_ring.take();
                    return owned_fallback(self);
                }
            } else {
                return owned_fallback(self);
            }
        }
        if let Some(off) = self
            .staging_ring
            .as_mut()
            .and_then(|r| r.alloc.alloc(size, ALIGN))
        {
            self.staging_uploads_via_ring += 1;
            return Ok(StagingLease::Ring { offset: off, size });
        }
        // Anel cheio/fragmentado com slots em voo: espera o submit em voo
        // (único fence) e recolhe os slots aposentados; tenta de novo.
        self.wait_pending()?;
        if let Some(ring) = &mut self.staging_ring {
            if let Some(off) = ring.alloc.alloc(size, ALIGN) {
                self.staging_uploads_via_ring += 1;
                return Ok(StagingLease::Ring { offset: off, size });
            }
        }
        // Fragmentação residual (buracos < size): dedicado p/ este upload.
        owned_fallback(self)
    }

    fn staging_buffer(&self, lease: &StagingLease) -> vk::Buffer {
        match lease {
            StagingLease::Ring { .. } => self.staging_ring.as_ref().unwrap().buffer,
            StagingLease::Owned { buffer, .. } => *buffer,
        }
    }

    /// Offset base do slot no buffer (0 no dedicado; o offset do anel no
    /// reutilizável) — somado aos offsets relativos dos níveis.
    fn staging_base(&self, lease: &StagingLease) -> u64 {
        match lease {
            StagingLease::Ring { offset, .. } => *offset,
            StagingLease::Owned { .. } => 0,
        }
    }

    /// Ponteiro host do início do slot (escrita imediata no acquire).
    fn staging_ptr(&self, lease: &StagingLease) -> *mut u8 {
        match lease {
            StagingLease::Ring { offset, .. } => {
                (self.staging_ring.as_ref().unwrap().mapped + *offset as usize) as *mut u8
            }
            StagingLease::Owned { ptr, .. } => *ptr as *mut u8,
        }
    }

    /// Aposenta o slot após o submit: slot do anel volta ao free-list no
    /// próximo `wait_pending` (fence do submit); o dedicado vai para
    /// `retired_staging` como antes.
    fn staging_retire(&mut self, lease: StagingLease) {
        match lease {
            StagingLease::Ring { offset, .. } => {
                if let Some(ring) = &mut self.staging_ring {
                    ring.pending_frees.push(offset);
                }
            }
            StagingLease::Owned {
                buffer,
                memory,
                ptr,
            } => {
                // SAFETY: mapeamento nosso deste buffer dedicado.
                unsafe { self.device.unmap_memory(memory) };
                let _ = ptr;
                self.retired_staging.push((buffer, memory));
            }
        }
    }

    /// Grava um comando único no `self.cmd` e espera a fence. Usado pelos
    /// uploads de textura (fora de qualquer render pass — o `submit` é
    /// síncrono a partir do HLE, então o `cmd` está livre).
    fn record_one_time<F>(&mut self, record: F) -> EmuResult<()>
    where
        F: FnOnce(&ash::Device, vk::CommandBuffer) -> EmuResult<()>,
    {
        self.wait_pending()?;
        let device = &self.device;
        let cmd = self.cmd;
        // SAFETY: command buffer com RESET_COMMAND_BUFFER; objetos válidos.
        unsafe {
            device
                .reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty())
                .map_err(|e| EmuError::Gpu(format!("reset_command_buffer: {e}")))?;
            let begin = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            device
                .begin_command_buffer(cmd, &begin)
                .map_err(|e| EmuError::Gpu(format!("begin_command_buffer: {e}")))?;
        }
        record(device, cmd)?;
        // SAFETY: comando gravado.
        unsafe {
            device
                .end_command_buffer(cmd)
                .map_err(|e| EmuError::Gpu(format!("end_command_buffer: {e}")))?;
        }
        self.submit_frame()
    }

    /// Copia bytes do guest para uma textura (mip 0): staging buffer +
    /// transição de layout + `copy_buffer_to_image` + volta para
    /// `SHADER_READ_ONLY_OPTIMAL`. Ignora uploads de mip > 0 (as imagens
    /// têm 1 nível) e de texturas destruídas.
    fn update_texture(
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
        self.update_texture_src(
            texture,
            mip,
            offset,
            extent,
            data,
            row_pitch,
            layer,
            offset_z,
            extent_depth,
            false,
        )
    }

    /// Como [`Self::update_texture`], com origem explícita dos dados:
    /// `src_bgra_mip = true` quando os bytes já são BGRA8 gerados pela
    /// cadeia mip da CPU (só relevante p/ texturas ASTC, que precisam
    /// transcodificar BGRA→ASTC por nível em vez de BCn→ASTC).
    #[allow(clippy::too_many_arguments)]
    fn update_texture_src(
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
        src_bgra_mip: bool,
    ) -> EmuResult<()> {
        if data.is_empty() {
            return Ok(());
        }
        let Some(tex) = self.textures.get(&texture) else {
            return Ok(());
        };
        let (format, vk_format, image, layout, kind, tex_depth, tex_levels) = (
            tex.format,
            tex.vk_format,
            tex.image,
            tex.layout,
            tex.kind,
            tex.depth,
            tex.levels,
        );
        if mip >= tex_levels {
            return Ok(());
        }
        // Retém os dados-fonte das P8 (2D/cubo) p/ reconversão quando a
        // paleta mudar (`set_palette`).
        if format == TextureFormat::P8
            && kind != TextureKind::Volume
            && self
                .textures
                .get(&texture)
                .map(|tx| mip < tx.desc_levels)
                .unwrap_or(false)
        {
            if let Some(texm) = self.textures.get_mut(&texture) {
                texm.host_p8
                    .insert((mip, layer), (data.to_vec(), row_pitch, extent, offset));
            }
        }
        // Face do cubo fora do alcance (o HLE valida 0..=5) ou fatias
        // fora da profundidade: ignora (nunca deve acontecer).
        if kind == TextureKind::Cube && layer > 5 {
            return Ok(());
        }
        let slices = match kind {
            TextureKind::Volume => extent_depth
                .max(1)
                .min(tex_depth.saturating_sub(offset_z).max(1)),
            _ => 1,
        };
        // Conversão por fatia para volumes multi-fatia: os dados são
        // fatia-major (`slices` fatias de `height` linhas com
        // `row_pitch` bytes cada); cada fatia é convertida como uma
        // imagem 2D e as saídas são concatenadas (a cópia Vulkan usa
        // `buffer_image_height = 0`, i.e. `height` linhas por fatia).
        //
        // Caminho ASTC (textura criada como `ASTC_4X4_UNORM_BLOCK`, o que
        // só acontece p/ DXT em device sem BCn): transcodifica na CPU em
        // vez de decodificar p/ BGRA. `src_bgra_mip` = nível gerado pela
        // cadeia mip (bytes BGRA); senão os bytes do guest são BCn, e o
        // nível 0 decodificado é retido p/ gerar a cadeia mip em BGRA e
        // transcodificar nível a nível (custo: decode BC + downsamples +
        // 1 encode ASTC por nível ≈ +33% de blocos sobre o nível 0).
        let is_astc = vk_format == vk::Format::ASTC_4X4_UNORM_BLOCK;
        let (bytes, eff_pitch, bgra_mip_src): (Vec<u8>, u32, Option<(Vec<u8>, u32)>) = if is_astc
            && src_bgra_mip
        {
            let b = crate::astc::transcode_bgra_image(data, row_pitch, extent.width, extent.height);
            let p = crate::astc::astc_block_row_bytes(extent.width);
            (b, p, None)
        } else if is_astc {
            let (b, p) = crate::astc::transcode_bc_image(
                format,
                data,
                row_pitch,
                extent.width,
                extent.height,
            );
            // Retém o nível 0 em BGRA só p/ a geração de mips abaixo.
            let bgra = if mip == 0 {
                Some(convert_texture_bytes(
                    format,
                    data,
                    row_pitch,
                    extent.width,
                    extent.height,
                    None,
                ))
            } else {
                None
            };
            (b, p, bgra)
        } else if kind == TextureKind::Volume && slices > 1 {
            let slice_in = (row_pitch as usize).saturating_mul(extent.height as usize);
            let mut out = Vec::with_capacity(slice_in.saturating_mul(slices as usize));
            let mut pitch = 0u32;
            for z in 0..slices as usize {
                let start = z.saturating_mul(slice_in);
                let end = start.saturating_add(slice_in).min(data.len());
                let (b, p) = convert_texture_bytes(
                    format,
                    &data[start..end],
                    row_pitch,
                    extent.width,
                    extent.height,
                    if self.palette_set {
                        Some(self.current_palette)
                    } else {
                        None
                    },
                );
                pitch = p;
                out.extend_from_slice(&b);
            }
            (out, pitch, None)
        } else {
            let (b, p) = convert_texture_bytes(
                format,
                data,
                row_pitch,
                extent.width,
                extent.height,
                if self.palette_set {
                    Some(self.current_palette)
                } else {
                    None
                },
            );
            (b, p, None)
        };
        let bpp = texel_bytes(vk_format);
        if bpp == 0 || eff_pitch == 0 {
            return Ok(());
        }
        // Dump de texturas p/ diagnóstico (`EMU_TEXDUMP=<dir>`): nível 0
        // como PPM (RGB + alfa em escala de cinza), uma vez por textura.
        // Temporário, só diagnóstico — p/ ver o texel real (ex.: a roda
        // é rosa no texel ou no difuso? a fumaça é branca com alfa?).
        if mip == 0 && kind == TextureKind::TwoD && !self.texdump_done.contains(&texture.0) {
            if let Ok(dir) = std::env::var("EMU_TEXDUMP") {
                let (px, pitch): (Vec<u8>, usize) = if is_astc {
                    match &bgra_mip_src {
                        Some((b, p)) => (b.clone(), *p as usize),
                        None => (Vec::new(), 0),
                    }
                } else {
                    (bytes.clone(), eff_pitch as usize)
                };
                if !px.is_empty() && pitch > 0 {
                    let w = extent.width as usize;
                    let h = extent.height as usize;
                    let mut rgb = Vec::with_capacity(w * h * 3);
                    let mut alpha = Vec::with_capacity(w * h);
                    let mut ok = true;
                    for y in 0..h {
                        for x in 0..w {
                            match vk_format {
                                vk::Format::B8G8R8A8_UNORM => {
                                    let i = y * pitch + x * 4;
                                    if i + 4 > px.len() {
                                        ok = false;
                                        break;
                                    }
                                    rgb.extend_from_slice(&[px[i + 2], px[i + 1], px[i]]);
                                    alpha.push(px[i + 3]);
                                }
                                vk::Format::R5G6B5_UNORM_PACK16 => {
                                    let i = y * pitch + x * 2;
                                    if i + 2 > px.len() {
                                        ok = false;
                                        break;
                                    }
                                    let v = u16::from_le_bytes([px[i], px[i + 1]]);
                                    let r = (((v >> 11) & 31) << 3 | ((v >> 11) & 31) >> 2) as u8;
                                    let g = (((v >> 5) & 63) << 2 | ((v >> 5) & 63) >> 4) as u8;
                                    let b = ((v & 31) << 3 | (v & 31) >> 2) as u8;
                                    rgb.extend_from_slice(&[r, g, b]);
                                    alpha.push(255);
                                }
                                vk::Format::A1R5G5B5_UNORM_PACK16 => {
                                    let i = y * pitch + x * 2;
                                    if i + 2 > px.len() {
                                        ok = false;
                                        break;
                                    }
                                    let v = u16::from_le_bytes([px[i], px[i + 1]]);
                                    let r = (((v >> 10) & 31) << 3 | ((v >> 10) & 31) >> 2) as u8;
                                    let g = (((v >> 5) & 31) << 3 | ((v >> 5) & 31) >> 2) as u8;
                                    let b = ((v & 31) << 3 | (v & 31) >> 2) as u8;
                                    rgb.extend_from_slice(&[r, g, b]);
                                    alpha.push(if v & 0x8000 != 0 { 255 } else { 0 });
                                }
                                _ => {
                                    ok = false;
                                    break;
                                }
                            }
                        }
                        if !ok {
                            break;
                        }
                    }
                    if ok && rgb.len() == w * h * 3 {
                        self.texdump_done.insert(texture.0);
                        let base = format!(
                            "{}/tex_{:04}_{:?}_{}x{}",
                            dir, texture.0, format, extent.width, extent.height
                        );
                        let mut f = Vec::new();
                        f.extend_from_slice(format!("P6\n{} {}\n255\n", w, h).as_bytes());
                        f.extend_from_slice(&rgb);
                        let _ = std::fs::write(format!("{base}_rgb.ppm"), &f);
                        let mut fa = Vec::new();
                        fa.extend_from_slice(format!("P5\n{} {}\n255\n", w, h).as_bytes());
                        fa.extend_from_slice(&alpha);
                        let _ = std::fs::write(format!("{base}_a.ppm"), &fa);
                    }
                }
            }
        }
        // Cadeia mip num submit só (textura nova `desc_levels<=1`): em vez
        // de um `update_texture` recursivo por nível (1 staging + 1 submit
        // + 2 barreiras por nível — ~10 submits numa 512²), todos os
        // níveis vão concatenados num staging único e sobem em UM
        // `record_one_time` (1 slot do anel, 1 submit, 1 par de barreiras
        // cobrindo a faixa contígua de níveis). Escolha vs `cmd_blit_image`
        // na GPU: o blit LINEAR mudaria o filtro (box atual → bilinear do
        // driver, qualidade diferente da cadeia histórica/testada), exige
        // `TRANSFER_SRC` + features `BLIT_SRC/LINEAR filter support` OPTIMAL
        // que teriam de ser sondadas por formato, e NÃO vale para ASTC
        // (formato comprimido não faz blit — os níveis ASTC continuam
        // transcodificados na CPU de qualquer jeito). Concatenar mantém o
        // box-filter bit a bit (BGRA e ASTC), elimina os submits e as
        // alocações por nível, e o custo restante (downsample+transcode
        // na CPU) é o mesmo de antes.
        struct LevelCopy {
            level: u32,
            w: u32,
            h: u32,
            vk_bytes: Vec<u8>,
            row_length: u32,
            dst_offset: (u32, u32),
            dst_z: u32,
            depth: u32,
        }
        let copy_z = match kind {
            TextureKind::Volume => offset_z,
            _ => 0,
        };
        let want_mips = mip == 0
            && !src_bgra_mip
            && kind != TextureKind::Volume
            && tex_levels > 1
            && self
                .textures
                .get(&texture)
                .map(|tx| tx.desc_levels <= 1 && !tx.mip_generated && !tx.rt_desc)
                .unwrap_or(false)
            && (vk_format == vk::Format::B8G8R8A8_UNORM || (is_astc && bgra_mip_src.is_some()));
        let row_length0 = if is_astc { 0 } else { eff_pitch / bpp };
        let mut levels: Vec<LevelCopy> = Vec::new();
        if want_mips {
            // Fonte BGRA do box-downsample: nível 0 decodificado (ASTC) ou
            // os próprios bytes convertidos (BGRA). Idêntico ao caminho
            // recursivo antigo.
            let (mut cur, mut cur_pitch) = if is_astc {
                let (b, p) = bgra_mip_src.clone().unwrap();
                (b, p)
            } else {
                (bytes.clone(), eff_pitch)
            };
            levels.push(LevelCopy {
                level: 0,
                w: extent.width,
                h: extent.height,
                vk_bytes: bytes,
                row_length: row_length0,
                dst_offset: offset,
                dst_z: copy_z,
                depth: slices,
            });
            let (mut cw, mut ch) = (extent.width, extent.height);
            let mut level = 1u32;
            while level < tex_levels && (cw > 1 || ch > 1) {
                let (nw, nh) = ((cw / 2).max(1), (ch / 2).max(1));
                let next = box_downsample_bgra(&cur, cur_pitch, cw, ch, nw, nh);
                let pitch = nw * 4;
                let (vk_bytes, row_length) = if is_astc {
                    let b = crate::astc::transcode_bgra_image(&next, pitch, nw, nh);
                    (b, 0)
                } else {
                    (next.clone(), nw)
                };
                levels.push(LevelCopy {
                    level,
                    w: nw,
                    h: nh,
                    vk_bytes,
                    row_length,
                    dst_offset: (0, 0),
                    dst_z: 0,
                    depth: 1,
                });
                cur = next;
                cur_pitch = pitch;
                cw = nw;
                ch = nh;
                level += 1;
            }
        } else {
            levels.push(LevelCopy {
                level: mip,
                w: extent.width,
                h: extent.height,
                vk_bytes: bytes,
                row_length: row_length0,
                dst_offset: offset,
                dst_z: copy_z,
                depth: slices,
            });
        }
        // Offsets relativos de cada nível no staging (alinhamento 256,
        // mesmo do slot do anel) e total p/ adquirir o slot.
        let mut rel_offsets: Vec<u64> = Vec::with_capacity(levels.len());
        let mut total: u64 = 0;
        for l in &levels {
            total = total.next_multiple_of(256);
            rel_offsets.push(total);
            total += l.vk_bytes.len() as u64;
        }
        // Staging pelo anel reutilizável (fallback dedicado em
        // `staging_acquire` se o anel falhar). Escrita host antes do
        // submit: o slot veio do free-list (nunca de um slot em voo — os
        // pendentes só voltam no `wait_pending`), então não há corrida
        // com a leitura da GPU do submit anterior.
        let lease = self.staging_acquire(total as usize)?;
        let staging_buf = self.staging_buffer(&lease);
        let base = self.staging_base(&lease);
        let ptr = self.staging_ptr(&lease);
        // SAFETY: slot de `total` bytes mapeado/escritável; intervalos
        // calculados acima a partir dos tamanhos reais dos níveis.
        unsafe {
            for (l, rel) in levels.iter().zip(&rel_offsets) {
                std::ptr::copy_nonoverlapping(
                    l.vk_bytes.as_ptr(),
                    ptr.add(*rel as usize),
                    l.vk_bytes.len(),
                );
            }
        }
        let copy_layer = match kind {
            TextureKind::Cube => layer,
            _ => 0,
        };
        // Faixa contígua de níveis (cadeia gerada começa no 0; upload
        // avulso é 1 nível) — uma única barreira de ida e uma de volta.
        let range = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .base_mip_level(mip)
            .level_count(levels.len() as u32)
            .base_array_layer(copy_layer)
            .layer_count(1);
        let old_layout = layout;
        let regions: Vec<vk::BufferImageCopy> = levels
            .iter()
            .zip(&rel_offsets)
            .map(|(l, rel)| {
                vk::BufferImageCopy::default()
                    .buffer_offset(base + *rel)
                    .buffer_row_length(l.row_length)
                    .buffer_image_height(0)
                    .image_subresource(vk::ImageSubresourceLayers {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        mip_level: l.level,
                        base_array_layer: copy_layer,
                        layer_count: 1,
                    })
                    .image_offset(vk::Offset3D {
                        x: l.dst_offset.0 as i32,
                        y: l.dst_offset.1 as i32,
                        z: l.dst_z as i32,
                    })
                    .image_extent(vk::Extent3D {
                        width: l.w,
                        height: l.h,
                        depth: l.depth,
                    })
            })
            .collect();
        let res = self.record_one_time(|device, cmd| {
            // SAFETY: objetos válidos; o comando é one-time e submetido
            // logo após (o slot só é recolhido após o fence).
            unsafe {
                let to_dst = vk::ImageMemoryBarrier::default()
                    .old_layout(old_layout)
                    .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(image)
                    .subresource_range(range)
                    .src_access_mask(vk::AccessFlags::SHADER_READ)
                    .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE);
                device.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[to_dst],
                );
                device.cmd_copy_buffer_to_image(
                    cmd,
                    staging_buf,
                    image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &regions,
                );
                let to_read = vk::ImageMemoryBarrier::default()
                    .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                    .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(image)
                    .subresource_range(range)
                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ);
                device.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[to_read],
                );
            }
            Ok(())
        });
        if res.is_ok() {
            self.staging_submits += 1;
        }
        // Aposenta o slot (anel: volta no próximo `wait_pending`; dedicado:
        // `retired_staging` como antes) antes de propagar erro — se o
        // submit aconteceu, a GPU ainda pode estar lendo-o.
        self.staging_retire(lease);
        res?;
        if let Some(tex) = self.textures.get_mut(&texture) {
            tex.layout = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
            if want_mips {
                tex.mip_generated = true;
            }
        }
        Ok(())
    }

    /// Módulo do vertex shader passthrough (só load/store; independe do
    /// extent — a conversão tela→NDC é feita na CPU em `prepara_vertices`).
    fn vs_module(&mut self) -> EmuResult<vk::ShaderModule> {
        if let Some(m) = self.vs_module {
            return Ok(m);
        }
        let words = spirv::passthrough_vs();
        spirv::validate_module(&words)
            .map_err(|e| EmuError::Gpu(format!("SPIR-V do VS inválido: {e}")))?;
        let module = create_shader_module(&self.device, &words)?;
        self.vs_module = Some(module);
        Ok(module)
    }

    /// Reserva `size` bytes na arena de vértices pré-transformados e
    /// devolve `(buffer, memory, offset)`. Cresce a arena se preciso: o
    /// buffer antigo é aposentado (não destruído — draws já gravados
    /// neste frame ainda o referenciam; vai para `retired_scratch`,
    /// destruído no `Drop` após `device_wait_idle`) e o offset recomeça
    /// em 0 no buffer novo.
    fn scratch_alloc(
        &mut self,
        size: vk::DeviceSize,
    ) -> EmuResult<(vk::Buffer, vk::DeviceMemory, vk::DeviceSize)> {
        let slot = self.frame_slot;
        let mut offset = self.scratch_offset[slot].next_multiple_of(16);
        let have = self.scratch[slot].as_ref().map(|s| s.size).unwrap_or(0);
        if offset + size > have {
            // Crescimento é raro: espera tudo antes de aposentar/destruir
            // a arena antiga do slot (o outro slot pode estar em voo).
            self.wait_pending()?;
            if let Some(old) = self.scratch[slot].take() {
                if let Some((mem, _)) = self.scratch_mapped[slot] {
                    if mem == old.memory {
                        // SAFETY: mapeamento nosso, ainda não desmapeado.
                        unsafe { self.device.unmap_memory(mem) };
                        self.scratch_mapped[slot] = None;
                    }
                }
                self.retired_scratch.push(old);
            }
            let new_size = size.max(64 * 1024 * 1024).next_power_of_two();
            let (buffer, memory) = create_host_buffer(
                &self.instance,
                &self.device,
                self.physical,
                new_size,
                vk::BufferUsageFlags::VERTEX_BUFFER,
            )?;
            self.scratch[slot] = Some(VkBuffer {
                buffer,
                memory,
                size: new_size,
                mapped_base: 0,
            });
            offset = 0;
        }
        let s = self.scratch[slot].as_ref().unwrap();
        self.scratch_offset[slot] = offset + size;
        Ok((s.buffer, s.memory, offset))
    }

    /// Ponteiro base do mapeamento persistente da arena (`size` = tamanho
    /// total da arena corrente): mapeia uma vez por memória e reutiliza —
    /// o `prepara_vertices` chamava map/unmap a cada draw. O mapeamento só
    /// é desfeito quando a arena é aposentada (ver `scratch_alloc`) ou no
    /// `Drop`. O ponteiro devolvido fica válido enquanto a memória for a
    /// arena corrente.
    fn scratch_write_ptr(
        &mut self,
        memory: vk::DeviceMemory,
        size: vk::DeviceSize,
    ) -> Option<*mut u8> {
        let slot = self.frame_slot;
        if let Some((mem, ptr)) = self.scratch_mapped[slot] {
            if mem == memory {
                return Some(ptr as *mut u8);
            }
            // SAFETY: mapeamento nosso anterior (arena aposentada fora do
            // caminho de `scratch_alloc`, por garantia).
            unsafe { self.device.unmap_memory(mem) };
            self.scratch_mapped[slot] = None;
        }
        // SAFETY: memória host-visible da arena de scratch.
        let ptr = unsafe {
            self.device
                .map_memory(memory, 0, size, vk::MemoryMapFlags::empty())
                .ok()?
        };
        self.scratch_mapped[slot] = Some((memory, ptr as usize));
        Some(ptr as *mut u8)
    }

    /// Copia o vertex buffer `src` para a arena de scratch já com as
    /// posições convertidas de espaço de tela para NDC, e devolve
    /// `(buffer, offset)` para amarrar no draw. O buffer do jogo não é
    /// mutado. Só o FVF 0x144 (XYZRHW, stride 28, posição em `offset 0`)
    /// é transformado — o chamador já filtrou outros FVFs. O `w`/`h` são
    /// o extent corrente do alvo (o mesmo que o viewport padrão usa).
    ///
    /// Semântica D3D8 de XYZRHW vs. clip space Vulkan: no D3D, (x, y) já
    /// são coordenadas de tela (usadas direto) e `rhw = 1/w` só serve
    /// para interpolação perspectiva; no Vulkan, `gl_Position` é sempre
    /// dividido por `w` pelo rasterizador. Se o VS repassasse o `rhw`
    /// do jogo (ex.: 0.05 no primeiro vértice do Madagascar), a divisão
    /// explodiria x/y por 20× (fora do clip) e o `z` (ex.: 20.2, em
    /// espaço de vista) também cairia fora de [0, 1] — tudo clipado,
    /// screenshot preto. Por isso o pré-transform força `rhw' = 1.0`
    /// (a divisão vira no-op, preservando a posição de tela) e
    /// `z' = clamp(z * rhw, 0, 1)` (a profundidade NDC, que preserva a
    /// ordem de profundidade; o clamp impede o clip de vértices cujo
    /// `z * rhw` passa de 1.0 por arredondamento).
    /// Copia os vértices para a arena de scratch já em NDC (conversão
    /// na CPU — ver o comentário do módulo).
    ///
    /// Sem `transform` (FVF 0x144, XYZRHW): converte cada vértice —
    /// (x, y) de tela para NDC, `rhw` para 1.0 e `z` para profundidade
    /// NDC — e emite sempre o layout canônico de 28 bytes (32 com
    /// UV `vec3`), qualquer que seja o stride de entrada: com stride
    /// 28 o buffer é copiado e convertido in loco; com stride != 28
    /// (ex.: 20, sem TEX1) cada vértice é expandido e a UV é
    /// sintetizada como (0, 0) quando o buffer não a tem. Com
    /// `tex.tex_dim() == 3` (cubo/volume), cada vértice é expandido
    /// para 32 bytes e a UV vira `(u, v, 0)`.
    ///
    /// Com `transform` (FVF 0x102, XYZ+TEX1, stride 20, FVF 0x142,
    /// XYZ+DIFFUSE+TEX1, stride 24, ou FVF 0x152,
    /// XYZ+NORMAL+DIFFUSE+TEX1, stride 36): cada vértice é expandido
    /// para o layout 0x144 (28 bytes, ou 32 com UV `vec3`): `clip = M
    /// × (x, y, z, 1)` (vetores-linha, M row-major), NDC = xyz/w com y
    /// invertido (o NDC do D3D tem y para cima, o do Vulkan para baixo;
    /// z do D3D já é [0,1] como o do Vulkan), difusa branca opaca no
    /// 0x102 (não há difusa) ou a difusa real no 0x142/0x152, e a
    /// coordenada de textura gerada por `tex` (ver `gen_texcoord`):
    /// passthrough usa a UV do vértice; os modos TCI geram a coord a
    /// partir da normal/posição em espaço de câmera (a normal do 0x152
    /// é usada para isso; no passthrough ela é descartada, como antes
    /// — o backend não faz iluminação por vértice, a difusa já carrega
    /// a cor). Vértices com w ≈ 0 (ponto no infinito) colapsam para
    /// (0, 0, 1) — o triângulo degenera e não pinta. O pipeline usado é
    /// o 0x144 (ver `record_and_submit_frame`). O tamanho convertido é
    /// o buffer inteiro (`src.size / stride` vértices, como no caminho
    /// 0x144): o draw só lê `vertex_count` vértices, o resto nunca é
    /// desenhado.
    /// Copia o intervalo do snapshot direto p/ a arena (caminho VS: a
    /// transformação é da GPU, nada a converter na CPU).
    fn upload_range_copy(&mut self, src_bytes: &[u8]) -> EmuResult<(vk::Buffer, vk::DeviceSize)> {
        let (buffer, memory, offset) = self.scratch_alloc(src_bytes.len() as vk::DeviceSize)?;
        let arena_size = self.scratch[self.frame_slot]
            .as_ref()
            .map(|s| s.size)
            .unwrap_or(0);
        let dst_base = self
            .scratch_write_ptr(memory, arena_size)
            .ok_or_else(|| EmuError::Gpu("map_memory (scratch)".into()))?;
        // SAFETY: arena host-visible; intervalo verificado pelo alloc.
        unsafe {
            std::ptr::copy_nonoverlapping(
                src_bytes.as_ptr(),
                dst_base.add(offset as usize),
                src_bytes.len(),
            );
        }
        Ok((buffer, offset))
    }

    fn prepara_vertices(
        &mut self,
        src_bytes: &[u8],
        fvf: u32,
        stride: u32,
        transform: Option<&[f32; 16]>,
        tex: &TexGen,
        diffuse_override: Option<(u32, u32)>,
        texture_transform: Option<([f32; 16], u32)>,
        diffuse_scale: u32,
        target_extent: Extent2D,
    ) -> EmuResult<(vk::Buffer, vk::DeviceSize)> {
        let stride_in = stride as usize;
        let tex_dim = tex.tex_dim() as usize;
        // Layout de saída (0x144): 16 (pos) + 4 (difusa) + tex_dim*4.
        // O stride de saída é canônico — 28 bytes (32 com UV `vec3`)
        // — INDEPENDENTE do stride de entrada: é o stride que o
        // pipeline usa (ver `record_and_submit_frame`). Um draw 0x144
        // com stride != 28 (ex.: 20, sem TEX1, como o `d3d8test.exe`)
        // é expandido vértice a vértice abaixo; sem isso o pipeline
        // leria os vértices 1+ nos offsets errados e a geometria
        // degenerava (tela sólida).
        let out_stride = 20 + tex_dim * 4;
        let size = (src_bytes.len() / stride_in * out_stride) as vk::DeviceSize;
        let (buffer, memory, offset) = self.scratch_alloc(size)?;
        // Coordenadas XYZRHW são pixels do ALVO corrente (back buffer
        // ou render target) — a conversão tela->NDC usa o extent dele.
        let w = target_extent.width as f32;
        let h = target_extent.height as f32;
        // Mapeamento persistente da arena (uma vez por memória, não por
        // draw): o ponteiro base + offset do `scratch_alloc`.
        let arena_size = self.scratch[self.frame_slot]
            .as_ref()
            .map(|s| s.size)
            .unwrap_or(0);
        let dst_base = self
            .scratch_write_ptr(memory, arena_size)
            .ok_or_else(|| EmuError::Gpu("map_memory (scratch)".into()))?;
        // SAFETY: buffers host-visible + coerentes; intervalos verificados
        // (a arena tem `offset + size` bytes; `src_bytes` é o snapshot do
        // VB no momento do Draw).
        unsafe {
            let src_ptr = src_bytes.as_ptr();
            let dst_ptr = dst_base.add(offset as usize);
            if let Some(m) = transform {
                let base_in = src_ptr;
                let base_out = dst_ptr;
                let count = src_bytes.len() / stride_in;
                // Layout de entrada pelo FVF (não pelo stride — o
                // `D3DFVF_TEXCOORDSIZE3(0)` muda o nº de componentes da
                // UV sem mudar o stride base): 0x102 (x,y,z,u,v),
                // 0x142 (x,y,z,difusa,u,v), 0x152
                // (x,y,z,normal,difusa,u,v), 0x112 (x,y,z,normal,u,v).
                // A difusa do 0x142/0x152 é real (preservada); a do
                // 0x102/0x112 não existe (branca opaca).
                let (n_off, d_off, uv_off, uv_count) = fvf_texcoord_layout(fvf);
                for i in 0..count {
                    let v = base_in.add(i * stride_in) as *const f32;
                    let x = v.read();
                    let y = v.add(1).read();
                    let z = v.add(2).read();
                    let normal =
                        n_off.map(|o| [v.add(o).read(), v.add(o + 1).read(), v.add(o + 2).read()]);
                    let diffuse = d_off.map_or(0xffff_ffff, |o| {
                        (base_in.add(i * stride_in) as *const u32).add(o).read()
                    });
                    let avail = stride_in / 4 - uv_off.min(stride_in / 4);
                    let uv_n = uv_count.min(avail);
                    let uv = std::slice::from_raw_parts(v.add(uv_off), uv_n);
                    let coord = apply_texture_transform(
                        gen_texcoord(
                            tex.tci,
                            normal,
                            [x, y, z],
                            uv,
                            tex.world_view.as_ref(),
                            tex.local_viewer,
                        ),
                        texture_transform,
                    );
                    // clip = (x, y, z, 1) · M (vetor-linha, M row-major).
                    let cx = x * m[0] + y * m[4] + z * m[8] + m[12];
                    let cy = x * m[1] + y * m[5] + z * m[9] + m[13];
                    let cz = x * m[2] + y * m[6] + z * m[10] + m[14];
                    let cw = x * m[3] + y * m[7] + z * m[11] + m[15];
                    let o = base_out.add(i * out_stride) as *mut f32;
                    if cw.abs() < 1e-12 {
                        o.write(0.0);
                        o.add(1).write(0.0);
                        o.add(2).write(1.0);
                        o.add(3).write(1.0);
                    } else {
                        // Clip NÃO dividido + w=cw: o hardware divide e
                        // interpola as varyings (UV) com correção de
                        // perspectiva. Escrever NDC já dividido com w=1
                        // (como era) quebrava a interpolação das UVs em
                        // polígonos inclinados (texturas esticadas —
                        // visível no stock Adreno/llvmpipe, onde o VS
                        // transform está desligado e este caminho roda).
                        // z: 2*cz-cw → NDC 2*cz/cw-1 (igual ao VS).
                        o.write(cx);
                        o.add(1).write(-cy);
                        o.add(2).write(2.0 * cz - cw);
                        o.add(3).write(cw);
                    }
                    // Difusa (real no 0x142, branca opaca no 0x102) +
                    // coordenada de textura (`tex_dim` componentes).
                    (base_out.add(i * out_stride) as *mut u32)
                        .add(4)
                        .write(diffuse);
                    o.add(5).write(coord[0]);
                    o.add(6).write(coord[1]);
                    if tex_dim == 3 {
                        o.add(7).write(coord[2]);
                    }
                }
            } else if tex_dim == 3 {
                // 0x144 com cubo/volume e TCI passthrough: expande cada
                // vértice para 32 bytes — (x, y) de tela para NDC,
                // `rhw` para 1.0, `z` para profundidade NDC, e a UV
                // vira `(u, v, w)`. O TCI não gera coords aqui (o
                // vértice 0x144 não tem normal e a posição é de tela).
                // A UV só existe no buffer quando `stride_in >= 28`
                // (o layout 0x144 tem 28 bytes); com stride menor
                // (ex.: 20, sem TEX1) ela é sintetizada como (0, 0)
                // em vez de ler o vértice seguinte. A 3ª componente
                // (`w`) só é lida quando o FVF declara TEXCOORDSIZE3
                // e o stride comporta o float extra (antes era
                // sempre sintetizada como 0 — direção (u, v, 0)).
                let count = src_bytes.len() / stride_in;
                let has_uv = stride_in >= 28;
                let (_, _, uv_off, uv_count) = fvf_texcoord_layout(fvf);
                let has_w = uv_count >= 3 && stride_in >= (uv_off + 3) * 4;
                for i in 0..count {
                    let v = src_ptr.add(i * stride_in) as *const f32;
                    let x = v.read();
                    let y = v.add(1).read();
                    let z = v.add(2).read();
                    let rhw = v.add(3).read();
                    let diffuse = (v as *const u32).add(4).read();
                    let (u, vv, ww) = if has_uv {
                        (
                            v.add(5).read(),
                            v.add(6).read(),
                            if has_w { v.add(uv_off + 2).read() } else { 0.0 },
                        )
                    } else {
                        (0.0, 0.0, 0.0)
                    };
                    let o = (dst_ptr).add(i * out_stride) as *mut f32;
                    o.write(x * (2.0 / w) - 1.0);
                    o.add(1).write(y * (2.0 / h) - 1.0);
                    o.add(2).write((z * rhw).clamp(0.0, 1.0)); // idem: profundidade fb = z*rhw
                    o.add(3).write(1.0);
                    (o as *mut u32).add(4).write(diffuse);
                    o.add(5).write(u);
                    o.add(6).write(vv);
                    o.add(7).write(ww);
                }
            } else if (fvf & 0xFFFF) == FVF_XYZRHW_TEX1 {
                // 0x104 (XYZRHW+TEX1, 24 bytes, sem difusa — os tiles do
                // vídeo do Bob Esponja): expande cada vértice para o
                // layout canônico de 28 bytes com difusa branca opaca
                // (como o 0x102/0x112) e a UV nos floats 4,5 do vértice
                // de entrada. O ramo genérico abaixo NÃO serve aqui: ele
                // lê a difusa no float 4 e a UV nos floats 5,6 — no
                // layout 0x104 o float 4 É o `u` e o float 6 é o `x` do
                // vértice seguinte, então a cor e a UV sairiam lixo.
                let count = src_bytes.len() / stride_in;
                for i in 0..count {
                    let v = src_ptr.add(i * stride_in) as *const f32;
                    let x = v.read();
                    let y = v.add(1).read();
                    let z = v.add(2).read();
                    let rhw = v.add(3).read();
                    let u = v.add(4).read();
                    let vv = v.add(5).read();
                    let o = (dst_ptr).add(i * out_stride) as *mut f32;
                    o.write(x * (2.0 / w) - 1.0);
                    o.add(1).write(y * (2.0 / h) - 1.0);
                    o.add(2).write((z * rhw).clamp(0.0, 1.0)); // idem: profundidade fb = z*rhw
                    o.add(3).write(1.0);
                    (o as *mut u32).add(4).write(0xffff_ffff);
                    o.add(5).write(u);
                    o.add(6).write(vv);
                }
            } else if stride_in == 28 {
                std::ptr::copy_nonoverlapping(src_ptr, dst_ptr, src_bytes.len());
                // Converte cada vértice in loco no scratch: (x, y) de tela
                // para NDC, `rhw` para 1.0 e `z` para profundidade NDC.
                let stride = stride as usize;
                let count = src_bytes.len() / stride;
                let base = dst_ptr;
                for i in 0..count {
                    let v = base.add(i * stride) as *mut f32;
                    let x = v.read();
                    let y = v.add(1).read();
                    let z = v.add(2).read();
                    let rhw = v.add(3).read();
                    v.write(x * (2.0 / w) - 1.0);
                    v.add(1).write(y * (2.0 / h) - 1.0);
                    v.add(2).write((z * rhw).clamp(0.0, 1.0)); // idem
                    v.add(3).write(1.0);
                }
            } else {
                // 0x144 com stride != 28 (ex.: 20, sem TEX1, como o
                // `d3d8test.exe`): expande cada vértice para o layout
                // canônico de 28 bytes, sintetizando a UV como (0, 0)
                // quando o buffer não a tem (`stride_in < 28`). Sem
                // isso o pipeline (stride 28) leria os vértices 1+
                // nos offsets errados e a geometria degenerava — o
                // `d3d8test.exe` saía tela sólida.
                let count = src_bytes.len() / stride_in;
                let has_uv = stride_in >= 28;
                for i in 0..count {
                    let v = src_ptr.add(i * stride_in) as *const f32;
                    let x = v.read();
                    let y = v.add(1).read();
                    let z = v.add(2).read();
                    let rhw = v.add(3).read();
                    let diffuse = (v as *const u32).add(4).read();
                    let (u, vv) = if has_uv {
                        (v.add(5).read(), v.add(6).read())
                    } else {
                        (0.0, 0.0)
                    };
                    let o = (dst_ptr).add(i * out_stride) as *mut f32;
                    o.write(x * (2.0 / w) - 1.0);
                    o.add(1).write(y * (2.0 / h) - 1.0);
                    o.add(2).write((z * rhw).clamp(0.0, 1.0)); // idem: profundidade fb = z*rhw
                    o.add(3).write(1.0);
                    (o as *mut u32).add(4).write(diffuse);
                    o.add(5).write(u);
                    o.add(6).write(vv);
                }
            }
            // Override da difusa (TFACTOR dobrado nos vértices pelo
            // stage 0 — ver `translate_stage0`): máscara ARGB sobre o
            // dword de difusa (offset 16 do layout de saída).
            if let Some((value, mask)) = diffuse_override {
                let count = src_bytes.len() / stride_in;
                for i in 0..count {
                    let d = dst_ptr.add(i * out_stride + 16) as *mut u32;
                    d.write((d.read() & !mask) | (value & mask));
                }
            }
            // MODULATE2X/4X (passe 2 DST_COLOR): a difusa de saída é
            // ×2/×4 com clamp por canal (só RGB; o alfa do passe 1
            // continua o da difusa original).
            if diffuse_scale > 1 {
                let count = src_bytes.len() / stride_in;
                for i in 0..count {
                    let d = dst_ptr.add(i * out_stride + 16) as *mut u32;
                    let v = d.read();
                    let ch = |shift: u32| (((v >> shift) & 0xFF) * diffuse_scale).min(255) << shift;
                    d.write((v & 0xff00_0000) | ch(16) | ch(8) | ch(0));
                }
            }
            // Transform de textura nos draws RHW (o ramo transformado
            // já aplicou sobre a coordenada gerada): UV de saída no
            // offset 20, entrada (u, v, w|0, 1).
            if transform.is_none() && texture_transform.is_some() {
                let count = src_bytes.len() / stride_in;
                for i in 0..count {
                    let base = dst_ptr.add(i * out_stride) as *mut f32;
                    let coord = [
                        base.add(5).read(),
                        base.add(6).read(),
                        if tex_dim == 3 {
                            base.add(7).read()
                        } else {
                            0.0
                        },
                    ];
                    let out = apply_texture_transform(coord, texture_transform);
                    base.add(5).write(out[0]);
                    base.add(6).write(out[1]);
                    if tex_dim == 3 {
                        base.add(7).write(out[2]);
                    }
                }
            }
            // Sem unmap: o mapeamento da arena é persistente (ver
            // `scratch_write_ptr`).
        }
        // `scratch_alloc` já avançou `scratch_offset`.
        Ok((buffer, offset))
    }

    /// Módulo do FS do stage 0 (modos de cor/alfa + alpha test),
    /// cacheado pela chave empacotada. Sem textura, o FS difuso com
    /// alpha test sobre o alfa da difusa.
    fn fs_stage0_module(
        &mut self,
        kind: TextureKind,
        textured: bool,
        rgb_mode: u32,
        alpha_mode: u32,
        atest_func: u32,
        aref: u32,
    ) -> EmuResult<vk::ShaderModule> {
        let dim = match kind {
            TextureKind::TwoD => 1,
            TextureKind::Volume => 2,
            TextureKind::Cube => 3,
        };
        let key = dim
            | (rgb_mode << 2)
            | (alpha_mode << 5)
            | (atest_func << 8)
            | (aref << 11)
            | (u32::from(textured) << 19);
        if let Some(m) = self.fs_cache.get(&key) {
            return Ok(*m);
        }
        let words = if textured {
            spirv::stage0_fs(dim, rgb_mode, alpha_mode, atest_func, aref)
        } else {
            spirv::diffuse_fs_atest(atest_func, aref)
        };
        spirv::validate_module(&words)
            .map_err(|e| EmuError::Gpu(format!("SPIR-V do FS stage0 inválido: {e}")))?;
        let module = create_shader_module(&self.device, &words)?;
        self.fs_cache.insert(key, module);
        Ok(module)
    }

    /// Módulo do vertex shader passthrough com UV `vec3` (cubos/volumes).
    fn vs_module3(&mut self) -> EmuResult<vk::ShaderModule> {
        if let Some(m) = self.vs_module3 {
            return Ok(m);
        }
        let words = spirv::passthrough_vs3();
        spirv::validate_module(&words)
            .map_err(|e| EmuError::Gpu(format!("SPIR-V do VS vec3 inválido: {e}")))?;
        let module = create_shader_module(&self.device, &words)?;
        self.vs_module3 = Some(module);
        Ok(module)
    }

    fn vs_xform_module(
        &mut self,
        with_col: bool,
        with_normal: bool,
        uv_dim: u32,
        push_wv: bool,
    ) -> EmuResult<vk::ShaderModule> {
        if let Some(m) = self
            .vs_xform_modules
            .get(&(with_col, with_normal, uv_dim, push_wv))
        {
            return Ok(*m);
        }
        let words = spirv::transform_vs(with_col, with_normal, uv_dim, push_wv);
        spirv::validate_module(&words)
            .map_err(|e| EmuError::Gpu(format!("SPIR-V do VS transform inválido: {e}")))?;
        let module = create_shader_module(&self.device, &words)?;
        self.vs_xform_modules
            .insert((with_col, with_normal, uv_dim, push_wv), module);
        Ok(module)
    }

    fn rhw_vs_module(&mut self, uv_dim: u32) -> EmuResult<vk::ShaderModule> {
        if let Some(m) = self.rhw_vs_modules.get(&uv_dim) {
            return Ok(*m);
        }
        let words = spirv::rhw_vs(uv_dim);
        spirv::validate_module(&words)
            .map_err(|e| EmuError::Gpu(format!("SPIR-V do VS RHW inválido: {e}")))?;
        let module = create_shader_module(&self.device, &words)?;
        self.rhw_vs_modules.insert(uv_dim, module);
        Ok(module)
    }

    /// Pipeline para (FVF, topologia, stride, texturizado, blend, kind),
    /// criado sob demanda e cacheado. Só o FVF 0x144 existe por enquanto
    /// (os 0x102, 0x142, 0x152, 0x112 e 0x104 são normalizados para 0x144/28 no
    /// `record_and_submit_frame`, porque o `prepara_vertices` expande os
    /// vértices); o chamador já filtra outros FVFs no `submit` (ver
    /// `draws_skipped_fvf`). O `kind` decide o VS/FS e o formato do
    /// atributo de texcoord: cubos/volumes usam UV `vec3` (32 bytes de
    /// stride) e os shaders `passthrough_vs3`/`cube_fs`/`volume_fs`;
    /// 2D usa UV `vec2` (28 bytes) e `passthrough_vs`/`textured_fs`.
    fn pipeline_for(
        &mut self,
        fvf: u32,
        primitive: Primitive,
        stride: u32,
        textured: bool,
        blend: (bool, Blend, Blend),
        depth_state: u32,
        kind: TextureKind,
        variant: u32,
        target_format: vk::Format,
    ) -> EmuResult<vk::Pipeline> {
        let topology = primitive_topology(primitive);
        let key = (
            fvf,
            topology,
            stride,
            textured,
            blend.0,
            blend.1,
            blend.2,
            depth_state,
            kind,
            variant,
            target_format.as_raw() as u32,
        );
        if let Some(p) = self.pipelines.get(&key) {
            return Ok(*p);
        }
        // VS por FVF: 0x144 = passthrough (CPU pré-transforma); 0x102/0x142
        // = transform na GPU (matriz via push constants; clipping e
        // interpolação perspetiva do hardware). Atributos abaixo seguem.
        let vs_transform = matches!(
            fvf,
            FVF_XYZ_TEX1 | FVF_XYZ_DIFFUSE_TEX1 | FVF_XYZ_NORMAL_TEX1 | FVF_XYZ_NORMAL_DIFFUSE_TEX1
        );
        if !vs_transform && fvf != FVF_XYZRHW_DIFFUSE_TEX1 {
            return Err(EmuError::Gpu(format!("FVF {fvf:#06x} sem pipeline")));
        }
        let vs_with_col = matches!(fvf, FVF_XYZ_DIFFUSE_TEX1 | FVF_XYZ_NORMAL_DIFFUSE_TEX1);
        let vs_with_normal = matches!(fvf, FVF_XYZ_NORMAL_TEX1 | FVF_XYZ_NORMAL_DIFFUSE_TEX1);
        // Variante empacotada: bits 0–1 = VS (0 CPU, 1 transform, 2 RHW),
        // bit 5 = push constants da world_view, bits 8–10 = modo FS de
        // cor, 11–13 = modo FS de alfa, 14–16 = alpha test func
        // (`D3DCMP_*`, 0 = desligado), 17–24 = alpha ref.
        let push_wv = variant & 32 != 0;
        let base_variant = variant & 15;
        let fs_rgb_mode = (variant >> 8) & 0x7;
        let fs_alpha_mode = (variant >> 11) & 0x7;
        let fs_atest_func = (variant >> 14) & 0x7;
        let fs_aref = (variant >> 17) & 0xFF;
        let vs = if base_variant == 2 {
            // RHW na GPU (escala via push constants; ver `spirv::rhw_vs`).
            self.rhw_vs_module(if kind == TextureKind::TwoD { 2 } else { 3 })?
        } else if vs_transform {
            self.vs_xform_module(
                vs_with_col,
                vs_with_normal,
                if kind == TextureKind::TwoD { 2 } else { 3 },
                push_wv,
            )?
        } else if kind == TextureKind::TwoD {
            self.vs_module()?
        } else {
            self.vs_module3()?
        };
        let fs = self.fs_stage0_module(
            kind,
            textured,
            fs_rgb_mode,
            fs_alpha_mode,
            fs_atest_func,
            fs_aref,
        )?;
        let layout = self.pipeline_layout()?;
        let render_pass = self.render_pass(0, target_format)?;
        // Vertex input do FVF 0x144: XYZRHW (vec4 float) + DIFFUSE
        // (B8G8R8A8 — o formato já entrega RGBA na ordem certa) + TEX1
        // (vec2 float em 2D, vec3 float em cubo/volume).
        let binding = vk::VertexInputBindingDescription::default()
            .binding(0)
            .stride(stride)
            .input_rate(vk::VertexInputRate::VERTEX);
        let (uv_format, uv_offset) = if base_variant == 2 {
            // RHW na GPU: atributo vec2 no 2D; vec3 no cubo/volume
            // (o gate `use_rhw` só deixa passar cubo quando o FVF do
            // guest declara TEXCOORDSIZE3 e o stride comporta a 3ª
            // componente — senão o cubo fica no caminho CPU).
            (
                if kind == TextureKind::TwoD {
                    vk::Format::R32G32_SFLOAT
                } else {
                    vk::Format::R32G32B32_SFLOAT
                },
                20,
            )
        } else if vs_transform {
            // UV por FVF: 0x102 pos@0/uv@12; 0x142 pos/difusa@12/uv@16;
            // 0x112 pos/normal@12/uv@24; 0x152 pos/normal@12/difusa@24/uv@28.
            (
                if kind == TextureKind::TwoD {
                    vk::Format::R32G32_SFLOAT
                } else {
                    vk::Format::R32G32B32_SFLOAT
                },
                match fvf {
                    FVF_XYZ_DIFFUSE_TEX1 => 16,
                    FVF_XYZ_NORMAL_TEX1 => 24,
                    FVF_XYZ_NORMAL_DIFFUSE_TEX1 => 28,
                    _ => 12,
                },
            )
        } else if kind == TextureKind::TwoD {
            (vk::Format::R32G32_SFLOAT, 20)
        } else {
            (vk::Format::R32G32B32_SFLOAT, 20)
        };
        // Atributos por variante (locations casam com o VS):
        // 0x102: pos0, uv1; 0x142: pos0, difusa1, uv2;
        // 0x112: pos0, normal1, uv2; 0x152: pos0, normal1, difusa2, uv3.
        // 0x144 (CPU): pos0 vec4, difusa1@16, uv2@20 (como antes).
        let attrs: Vec<vk::VertexInputAttributeDescription> = if vs_transform {
            let mut v = vec![vk::VertexInputAttributeDescription::default()
                .location(0)
                .binding(0)
                .format(vk::Format::R32G32B32_SFLOAT)
                .offset(0)];
            let mut loc = 1u32;
            if vs_with_normal {
                v.push(
                    vk::VertexInputAttributeDescription::default()
                        .location(loc)
                        .binding(0)
                        .format(vk::Format::R32G32B32_SFLOAT)
                        .offset(12),
                );
                loc += 1;
            }
            if vs_with_col {
                v.push(
                    vk::VertexInputAttributeDescription::default()
                        .location(loc)
                        .binding(0)
                        .format(vk::Format::B8G8R8A8_UNORM)
                        .offset(if vs_with_normal { 24 } else { 12 }),
                );
                loc += 1;
            }
            v.push(
                vk::VertexInputAttributeDescription::default()
                    .location(loc)
                    .binding(0)
                    .format(uv_format)
                    .offset(uv_offset),
            );
            v
        } else {
            vec![
                vk::VertexInputAttributeDescription::default()
                    .location(0)
                    .binding(0)
                    .format(vk::Format::R32G32B32A32_SFLOAT)
                    .offset(0),
                vk::VertexInputAttributeDescription::default()
                    .location(1)
                    .binding(0)
                    .format(vk::Format::B8G8R8A8_UNORM)
                    .offset(16),
                vk::VertexInputAttributeDescription::default()
                    .location(2)
                    .binding(0)
                    .format(uv_format)
                    .offset(uv_offset),
            ]
        };
        let stages = [
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::VERTEX)
                .module(vs)
                .name(c"main"),
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::FRAGMENT)
                .module(fs)
                .name(c"main"),
        ];
        let vi = vk::PipelineVertexInputStateCreateInfo::default()
            .vertex_binding_descriptions(std::slice::from_ref(&binding))
            .vertex_attribute_descriptions(&attrs);
        let ia = vk::PipelineInputAssemblyStateCreateInfo::default()
            .topology(topology)
            .primitive_restart_enable(false);
        let vp_state = vk::PipelineViewportStateCreateInfo::default()
            .viewport_count(1)
            .scissor_count(1);
        // Sem culling no primeiro frame: a ordem dos vértices em espaço
        // de tela ainda não foi validada contra o padrão D3D.
        let rs = vk::PipelineRasterizationStateCreateInfo::default()
            .polygon_mode(vk::PolygonMode::FILL)
            .cull_mode(vk::CullModeFlags::NONE)
            .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
            .line_width(1.0);
        let ms = vk::PipelineMultisampleStateCreateInfo::default()
            .rasterization_samples(vk::SampleCountFlags::TYPE_1);
        // Depth do D3D8 (`depth_state` empacotado: ZENABLE/ZWRITEENABLE/
        // ZFUNC — ver `DEPTH_STATE_DEFAULT`). Honrar o ZWRITEENABLE é o
        // que impede passes sem escrita (sombra projetada do Madagascar)
        // de envenenar o depth e apagar céu/chão tardios (z≈1) atrás do
        // clear branco. ZENABLE desligado desliga teste E escrita (D3D).
        let z_enable = depth_state & 1 != 0;
        let z_write = z_enable && depth_state & 2 != 0;
        let z_func = depth_compare_op(depth_state);
        let ds = vk::PipelineDepthStencilStateCreateInfo::default()
            .depth_test_enable(z_enable)
            .depth_write_enable(z_write)
            .depth_compare_op(z_func);
        // Blend do D3D8 (`SetRenderState`): os fatores valem para cor e
        // alfa (o D3D8 não separa os dois).
        let (blend_enable, blend_src, blend_dst) = blend;
        let blend_attach = vk::PipelineColorBlendAttachmentState::default()
            .blend_enable(blend_enable)
            .src_color_blend_factor(blend_factor(blend_src))
            .dst_color_blend_factor(blend_factor(blend_dst))
            .color_blend_op(vk::BlendOp::ADD)
            .src_alpha_blend_factor(blend_factor(blend_src))
            .dst_alpha_blend_factor(blend_factor(blend_dst))
            .alpha_blend_op(vk::BlendOp::ADD)
            .color_write_mask(vk::ColorComponentFlags::RGBA);
        let cb = vk::PipelineColorBlendStateCreateInfo::default()
            .attachments(std::slice::from_ref(&blend_attach));
        let dyn_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dyn_state = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dyn_states);
        let ci = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vi)
            .input_assembly_state(&ia)
            .viewport_state(&vp_state)
            .rasterization_state(&rs)
            .multisample_state(&ms)
            .depth_stencil_state(&ds)
            .color_blend_state(&cb)
            .dynamic_state(&dyn_state)
            .layout(layout)
            .render_pass(render_pass)
            .subpass(0);
        // SAFETY: create_info válido; módulos/layout/render pass válidos.
        // Com o `VkPipelineCache` real; se o driver rejeitar (cache velho
        // de outro device/driver), desliga o cache e tenta UMA vez sem ele
        // — criar pipeline nunca pode falhar por causa do cache persistido.
        let cache = self.pipeline_cache.unwrap_or_else(vk::PipelineCache::null);
        let created = unsafe {
            self.device
                .create_graphics_pipelines(cache, std::slice::from_ref(&ci), None)
        };
        let pipelines = match created {
            Ok(p) => {
                if cache != vk::PipelineCache::null() {
                    self.pipeline_cache_used = true;
                }
                p
            }
            Err((_, e)) if cache != vk::PipelineCache::null() => {
                eprintln!(
                    "[emu-gpu] create_graphics_pipelines com cache falhou ({e}); retry sem cache"
                );
                self.pipeline_cache = None;
                // Não vazar o handle do cache rejeitado (o Drop só destrói
                // o que restar no campo).
                // SAFETY: cache criado por nós e sem mais uso.
                unsafe { self.device.destroy_pipeline_cache(cache, None) };
                // SAFETY: idem acima.
                unsafe {
                    self.device.create_graphics_pipelines(
                        vk::PipelineCache::null(),
                        std::slice::from_ref(&ci),
                        None,
                    )
                }
                .map_err(|(_, e)| EmuError::Gpu(format!("create_graphics_pipelines: {e}")))?
            }
            Err((_, e)) => {
                return Err(EmuError::Gpu(format!("create_graphics_pipelines: {e}")));
            }
        };
        let pipeline = pipelines[0];
        self.pipelines.insert(key, pipeline);
        Ok(pipeline)
    }

    /// Copia bytes do guest para um buffer real (memória host-visible).
    /// Snapshot dos bytes do VB (cópia no momento do Draw), com cache por
    /// (buffer, versão): `UpdateBuffer` incrementa a versão e derruba a
    /// entrada, então um VB estático é copiado uma vez só, não por draw.
    /// `None` se o buffer não existe ou é grande demais (o chamador cai
    /// para a leitura viva no `Present`, como antes).
    fn vb_snapshot_range(
        &mut self,
        buffer: GpuResource,
        start: usize,
        end: usize,
    ) -> Option<std::rc::Rc<Vec<u8>>> {
        self.snap_calls += 1;
        let version = *self.vb_versions.get(&buffer).unwrap_or(&0);
        if let Some(rc) = self
            .vb_snapshots
            .get(&buffer)
            .and_then(|m| m.get(&(version, start, end)))
        {
            self.snap_hits += 1;
            return Some(rc.clone());
        }
        let vb = self.buffers.get(&buffer)?;
        if start >= end || end > vb.size as usize {
            return None;
        }
        let (mem, len) = (vb.memory, (end - start) as u64);
        // SAFETY: memória host-visible + coerente; intervalo verificado.
        // Com mapping persistente, copia direto dele (sem map/unmap).
        let bytes = unsafe {
            let mut bytes = vec![0u8; len as usize];
            if vb.mapped_base != 0 {
                std::ptr::copy_nonoverlapping(
                    (vb.mapped_base + start) as *const u8,
                    bytes.as_mut_ptr(),
                    len as usize,
                );
            } else {
                let ptr = self
                    .device
                    .map_memory(mem, start as u64, len, vk::MemoryMapFlags::empty())
                    .ok()?;
                std::ptr::copy_nonoverlapping(ptr as *const u8, bytes.as_mut_ptr(), len as usize);
                self.device.unmap_memory(mem);
            }
            bytes
        };
        if self.vb_snapshot_bytes > 128 * 1024 * 1024 {
            self.vb_snapshots.clear();
            self.vb_snapshot_bytes = 0;
        }
        self.vb_snapshot_bytes += bytes.len();
        self.snap_bytes_total += bytes.len() as u64;
        let rc = std::rc::Rc::new(bytes);
        self.vb_snapshots
            .entry(buffer)
            .or_default()
            .insert((version, start, end), rc.clone());
        Some(rc)
    }

    /// Remove do cache de snapshots todas as entradas do buffer (update
    /// invalida o conteúdo; destroy libera o recurso).
    fn vb_snapshots_evict(&mut self, buffer: GpuResource) {
        if let Some(map) = self.vb_snapshots.remove(&buffer) {
            self.evict_scanned += map.len() as u64;
            for old in map.values() {
                self.vb_snapshot_bytes = self.vb_snapshot_bytes.saturating_sub(old.len());
            }
        }
    }

    /// Intervalo de bytes do snapshot que este draw realmente usa +
    /// ajustes de `first_vertex`/`vertex_offset` para o buffer preparado a
    /// partir desse intervalo (ver `PendingDraw::vb_range`). Casos
    /// degenerados (stride 0, IB ilegível, intervalo vazio) caem para o
    /// VB inteiro com os valores originais (comportamento antigo).
    #[allow(clippy::too_many_arguments)]
    fn draw_vb_range(
        &mut self,
        vb_size: usize,
        ib: Option<GpuResource>,
        vertex_count: u32,
        first_vertex: u32,
        first_index: u32,
        vertex_offset: i32,
        index_format: u32,
        stride: u32,
    ) -> ((usize, usize), u32, i32) {
        let whole = |len: usize| ((0, len), first_vertex, vertex_offset);
        let size = vb_size as u64;
        if stride == 0 {
            return whole(vb_size);
        }
        let st = stride as u64;
        if ib.is_none() {
            // Não-indexado: vértices `[first_vertex, +vertex_count)`.
            let s = (first_vertex as u64 * st).min(size) as usize;
            let e = (((first_vertex as u64) + vertex_count as u64) * st).min(size) as usize;
            if e <= s {
                return whole(vb_size);
            }
            return ((s, e), 0, vertex_offset);
        }
        // Indexado: o intervalo vai do menor ao maior vértice realmente
        // referenciado pelos índices (já com o `base_vertex` somado). O
        // scan do IB é cacheado por (ib, intervalo, formato, versão do IB)
        // com min/max dos índices CRUS — o `vertex_offset` entra depois,
        // fora da chave.
        let Some(ibres) = ib else {
            return whole(vb_size);
        };
        let ib_version = *self.vb_versions.get(&ibres).unwrap_or(&0);
        let key = (ibres, first_index, vertex_count, index_format, ib_version);
        let (lo_raw, hi_raw) = if let Some(v) = self.ib_ranges.get(&key) {
            *v
        } else {
            let Some(ibbuf) = self.buffers.get(&ibres) else {
                return whole(vb_size);
            };
            let (ib_mem, ib_size) = (ibbuf.memory, ibbuf.size);
            let ib_mapped = ibbuf.mapped_base;
            let is32 = index_format == 102;
            let isz: u64 = if is32 { 4 } else { 2 };
            let startb = first_index as u64 * isz;
            let endb = (startb + vertex_count as u64 * isz).min(ib_size);
            if endb <= startb {
                return whole(vb_size);
            }
            // SAFETY: memória host-visible + coerente; intervalo verificado.
            let (mut lo, mut hi): (i64, i64) = (i64::MAX, i64::MIN);
            let read_ok = unsafe {
                if ib_mapped != 0 {
                    let base = (ib_mapped + startb as usize) as *const u8;
                    let n = ((endb - startb) / isz) as usize;
                    for i in 0..n {
                        let idx = if is32 {
                            (base.add(i * 4) as *const u32).read() as i64
                        } else {
                            (base.add(i * 2) as *const u16).read() as i64
                        };
                        if idx < lo {
                            lo = idx;
                        }
                        if idx > hi {
                            hi = idx;
                        }
                    }
                    n > 0
                } else {
                    match self.device.map_memory(
                        ib_mem,
                        startb,
                        endb - startb,
                        vk::MemoryMapFlags::empty(),
                    ) {
                        Ok(p) => {
                            let base = p as *const u8;
                            let n = ((endb - startb) / isz) as usize;
                            for i in 0..n {
                                let idx = if is32 {
                                    (base.add(i * 4) as *const u32).read() as i64
                                } else {
                                    (base.add(i * 2) as *const u16).read() as i64
                                };
                                if idx < lo {
                                    lo = idx;
                                }
                                if idx > hi {
                                    hi = idx;
                                }
                            }
                            self.device.unmap_memory(ib_mem);
                            n > 0
                        }
                        Err(_) => false,
                    }
                }
            };
            if !read_ok || lo == i64::MAX {
                return whole(vb_size);
            }
            if self.ib_ranges.len() > 8192 {
                self.ib_ranges.clear();
            }
            self.ib_ranges.insert(key, (lo, hi));
            (lo, hi)
        };
        let lo = lo_raw + vertex_offset as i64;
        let hi = hi_raw + vertex_offset as i64;
        let guest_lo = lo.max(0) as u64;
        let guest_hi_excl = (hi + 1).max(0) as u64;
        let s = (guest_lo * st).min(size) as usize;
        let e = (guest_hi_excl * st).min(size) as usize;
        if e <= s {
            return whole(vb_size);
        }
        let adj = (vertex_offset as i64 - guest_lo as i64) as i32;
        ((s, e), first_vertex, adj)
    }

    /// Conta um `Present` para o overlay de FPS (janela de 1 s).
    fn fps_tick(&mut self) {
        self.fps_frames += 1;
        let now = std::time::Instant::now();
        let elapsed = now.duration_since(self.fps_window_start).as_secs_f32();
        if elapsed >= 1.0 {
            self.fps_value = (self.fps_frames as f32 / elapsed).round() as u32;
            self.fps_frames = 0;
            self.fps_window_start = now;
        }
    }

    /// Prepara os quads do overlay "<N> FPS" no canto superior esquerdo
    /// (fundo escuro + texto branco, fonte bitmap 5×7 própria, escala 2×),
    /// na arena de scratch do frame. Devolve (pipeline difuso sem depth,
    /// buffer, offset, nº de vértices) para desenhar por cima dos draws.
    /// `None` se o pipeline não pôde ser criado (overlay é opcional).
    fn prepare_fps_overlay(&mut self) -> Option<(vk::Pipeline, vk::Buffer, vk::DeviceSize, u32)> {
        let pipeline = self
            .pipeline_for(
                FVF_XYZRHW_DIFFUSE_TEX1,
                Primitive::TriangleList,
                28,
                false,
                (false, Blend::One, Blend::Zero),
                0,
                TextureKind::TwoD,
                0,
                vk::Format::B8G8R8A8_UNORM,
            )
            .ok()?;
        let text = format!("{} FPS", self.fps_value);
        let scale = 3.0f32;
        let pad = 8.0f32;
        let advance = 6.0 * scale;
        let text_w = advance * text.chars().count() as f32 - scale;
        let text_h = 7.0 * scale;
        let (w, h) = (self.rt_extent.width as f32, self.rt_extent.height as f32);
        let mut bytes: Vec<u8> = Vec::new();
        let quad = |x: f32, y: f32, qw: f32, qh: f32, color: u32, bytes: &mut Vec<u8>| {
            let ndc = |px: f32, py: f32| (px * 2.0 / w - 1.0, py * 2.0 / h - 1.0);
            let (x0, y0) = ndc(x, y);
            let (x1, y1) = ndc(x + qw, y + qh);
            // Dois triângulos, layout canônico 0x144 (28 B): pos4, difusa, uv2.
            for &(vx, vy) in &[(x0, y0), (x1, y0), (x0, y1), (x1, y0), (x1, y1), (x0, y1)] {
                bytes.extend_from_slice(&vx.to_le_bytes());
                bytes.extend_from_slice(&vy.to_le_bytes());
                bytes.extend_from_slice(&0.5f32.to_le_bytes());
                bytes.extend_from_slice(&1.0f32.to_le_bytes());
                bytes.extend_from_slice(&color.to_le_bytes());
                bytes.extend_from_slice(&0.0f32.to_le_bytes());
                bytes.extend_from_slice(&0.0f32.to_le_bytes());
            }
        };
        // Fundo.
        quad(
            8.0,
            8.0,
            text_w + pad * 2.0,
            text_h + pad * 2.0,
            0xE6141414,
            &mut bytes,
        );
        // Glifos.
        for (ci, ch) in text.chars().enumerate() {
            let glyph = fps_glyph(ch);
            let gx = 8.0 + pad + ci as f32 * advance;
            let gy = 8.0 + pad;
            for (row, bits) in glyph.iter().enumerate() {
                for col in 0..5 {
                    if bits & (1 << (4 - col)) != 0 {
                        quad(
                            gx + col as f32 * scale,
                            gy + row as f32 * scale,
                            scale,
                            scale,
                            0xFFFFFFFF,
                            &mut bytes,
                        );
                    }
                }
            }
        }
        let count = (bytes.len() / 28) as u32;
        let (buffer, memory, offset) = self.scratch_alloc(bytes.len() as vk::DeviceSize).ok()?;
        let arena_size = self.scratch[self.frame_slot]
            .as_ref()
            .map(|s| s.size)
            .unwrap_or(0);
        let base = self.scratch_write_ptr(memory, arena_size)?;
        // SAFETY: arena host-visible + coerente; intervalo recém-alocado.
        unsafe {
            let ptr = base.add(offset as usize);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        }
        Some((pipeline, buffer, offset, count))
    }

    fn update_buffer(&mut self, buffer: GpuResource, offset: u64, data: &[u8]) -> EmuResult<()> {
        if data.is_empty() {
            return Ok(());
        }
        let Some(vb) = self.buffers.get(&buffer) else {
            return Ok(()); // recurso destruído ou de outro backend; ignora
        };
        let memory = vb.memory;
        let mapped_base = vb.mapped_base;
        let end = offset.saturating_add(data.len() as u64);
        if end > vb.size {
            eprintln!(
                "[vulkan] UpdateBuffer fora do buffer: offset={offset} len={} size={}",
                data.len(),
                vb.size
            );
            return Ok(());
        }
        // SAFETY: memória host-visible + coerente; intervalo verificado.
        // Com mapping persistente, escreve direto nele (sem segundo map
        // no mesmo buffer — Turnip segfaulta com map duplo).
        unsafe {
            if mapped_base != 0 {
                std::ptr::copy_nonoverlapping(
                    data.as_ptr(),
                    (mapped_base + offset as usize) as *mut u8,
                    data.len(),
                );
            } else {
                let ptr = self
                    .device
                    .map_memory(
                        memory,
                        offset,
                        data.len() as u64,
                        vk::MemoryMapFlags::empty(),
                    )
                    .map_err(|e| EmuError::Gpu(format!("map_memory: {e}")))?;
                std::ptr::copy_nonoverlapping(data.as_ptr(), ptr as *mut u8, data.len());
                self.device.unmap_memory(memory);
            }
        }
        // O conteúdo mudou: a próxima passada tira um snapshot novo.
        *self.vb_versions.entry(buffer).or_insert(0) += 1;
        self.vb_snapshots_evict(buffer);
        Ok(())
    }

    /// Grava um frame (render pass + draws pendentes) e submete, esperando
    /// a fence. `load=false` limpa o alvo com `clear` (frame do
    /// `Present`); `load=true` preserva o conteúdo (flush do `readback`,
    /// frame em voo). Ao fim, `rt_image` fica em `TRANSFER_SRC_OPTIMAL`
    /// (pronta para o `readback` copiar). `depth`/`stencil` são os
    /// valores do último `Clear(ZBUFFER)`/`Clear(STENCIL)` (1.0/0 quando
    /// não houve clear); com `load=true` são ignorados (o render pass
    /// carrega o depth, não limpa).
    // Pendências conhecidas (deliberadamente NÃO feitas aqui):
    // - renderizar direto na swapchain (hoje: rt_image + blit) — risco alto;
    // - 2–3 frames em voo (hoje: 1 cmd/fence, espera no frame seguinte);
    // - compilar pipelines em threads separadas (hoje: síncrono no record);
    // - command buffers secundários / fusão além de draws consecutivos.
    /// Grava e submete UM segmento de passe (um alvo). `color`/`depth`
    /// `None` = LOAD (preserva o conteúdo do alvo); `Some` = CLEAR com
    /// o valor. `wait=false` deixa o cmd aberto p/ o blit do Present
    /// com superfície (só segmento do back buffer).
    fn record_and_submit_frame(
        &mut self,
        seg: PassSegment,
        color: Option<ClearColor>,
        depth: Option<f32>,
        stencil: u32,
        wait: bool,
    ) -> EmuResult<()> {
        // Resolve o alvo antes dos draws: extent/formato decidem
        // pipeline, viewport e a conversão tela->NDC. Alvo destruído ou
        // sem COLOR_ATTACHMENT (formato comprimido): segmento pulado.
        let (extent, target_format, target_image, framebuffer, old_layout) = match seg.target {
            None => (
                self.rt_extent,
                vk::Format::B8G8R8A8_UNORM,
                self.rt_image,
                self.framebuffer()?,
                self.rt_layout,
            ),
            Some(res) => match self.ensure_rt_target(res)? {
                Some(v) => v,
                None => {
                    eprintln!(
                        "[vulkan] segmento p/ render target {res:?} pulado (destruído ou sem COLOR_ATTACHMENT)"
                    );
                    return Ok(());
                }
            },
        };
        let is_main = seg.target.is_none();
        let prof_t0 = if self.prof {
            Some(std::time::Instant::now())
        } else {
            None
        };
        // Pipelining (2 frames em voo): espera só a fence DESTE slot
        // (o submit de 2 frames atrás) — o frame anterior (outro slot)
        // segue na GPU enquanto gravamos este, sobrepondo CPU e GPU.
        let slot = self.frame_slot;
        self.wait_frame_slot(slot)?;
        // Arena de scratch DO SLOT: o frame anterior usou a do outro
        // slot, então zerar a deste só é seguro após a fence dele
        // (esperada acima).
        self.scratch_offset[slot] = 0;
        self.ubo_offsets[slot] = 0;
        // Drena os buffers de scratch aposentados no frame anterior:
        // o command buffer do frame anterior foi submetido + esperado
        // (fence) no fim de `record_and_submit_frame`, então nenhum
        // draw em voo os referencia mais. Sem este dreno, cada
        // crescimento da arena no meio de um frame vazava o buffer
        // antigo até o fim do processo (`retired_scratch` só era
        // destruído no `Drop`) — no Antz, o fim de corrida empurra
        // ~45 MB/s de vértices pela arena e cada refil de 64 MB
        // aposentava um buffer de 64 MB para sempre (OOM em ~130 s).
        // O dreno é por frame: o pico retido é no máximo os
        // aposentados de UM frame, não o acumulado do processo.
        let draws = seg.draws;
        let clear_rects = seg.clear_rects.clone();
        // Log de draws p/ diagnóstico (`EMU_DRAWLOG=1`, a partir do frame
        // `EMU_DRAWLOG_FROM`, default 0): uma linha por draw com FVF,
        // primitiva, nº de vértices, blend, textura ligada e o intervalo
        // da cor difusa (min/max por canal) — p/ identificar os draws de
        // partícula/folha/roda sem adivinhar. Temporário, só diagnóstico.
        let drawlog_from: u64 = std::env::var("EMU_DRAWLOG_FROM")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        self.frame_seq += 1;
        let drawlog = std::env::var_os("EMU_DRAWLOG").is_some() && self.frame_seq >= drawlog_from;
        // Resolve pipelines e vertex buffers antes de gravar (empréstimo
        // mutável); o registro depois só lê os valores resolvidos.
        // Cada draw tem seu vertex buffer pré-transformado (tela→NDC) na
        // arena de scratch — ver `prepara_vertices`.
        let mut prepared: Vec<(
            PendingDraw,
            vk::Pipeline,
            vk::Buffer,
            vk::DeviceSize,
            Option<vk::DescriptorSet>,
            // Passe 2 do MODULATE (`difusa × texel` via blend DST_COLOR):
            // só para draws texturizados com o blend do jogo desligado.
            Option<vk::Pipeline>,
            // Stride de saída do `prepara_vertices` (28/32) e bytes que a
            // cópia deste draw ocupa na arena — p/ a fusão de draws
            // consecutivos no registro (ver o loop de gravação).
            u32,
            usize,
            // Variante do draw empacotada (bits 0–1: 0 = CPU
            // `prepara_vertices`, 1 = VS de transformação, 2 = VS RHW;
            // resto = modos FS do stage 0 — ver `pipeline_for`).
            u32,
            // UBO dinâmico da world_view (só variant 1): (set, offset).
            Option<(vk::DescriptorSet, u32)>,
        )> = Vec::with_capacity(draws.len());
        for d in draws {
            self.record_draws += 1;
            // A textura pode ter sido destruída depois do Draw: nesse caso
            // o draw cai para o pipeline difuso (a textura some, o draw não).
            let prof_res_t0 = if self.prof {
                Some(std::time::Instant::now())
            } else {
                None
            };
            let descriptor_set = match d.texture {
                Some(t) if d.sampler_state == SAMPLER_STATE_DEFAULT => {
                    self.textures.get(&t).map(|tex| tex.descriptor_set)
                }
                Some(t) => {
                    // Variante por sampler_state: cria o set sob demanda
                    // sobre a mesma view (o sampler combinado vive no set).
                    let existing = self
                        .textures
                        .get(&t)
                        .and_then(|tex| tex.descriptor_variants.get(&d.sampler_state))
                        .map(|(set, _)| *set);
                    match existing {
                        Some(set) => Some(set),
                        None => {
                            let view = self.textures.get(&t).map(|tex| tex.view);
                            match view
                                .and_then(|v| self.texture_descriptor_set(v, d.sampler_state).ok())
                            {
                                Some((set, pool)) => {
                                    if let Some(tex) = self.textures.get_mut(&t) {
                                        tex.descriptor_variants
                                            .insert(d.sampler_state, (set, pool));
                                    }
                                    Some(set)
                                }
                                None => self.textures.get(&t).map(|tex| tex.descriptor_set),
                            }
                        }
                    }
                }
                None => None,
            };
            let textured = descriptor_set.is_some();
            // Tipo da textura do stage 0 (decide o FS e o formato do
            // atributo de texcoord): sem textura (ou destruída), 2D.
            let kind = d
                .texture
                .and_then(|t| self.textures.get(&t).map(|tex| tex.kind))
                .unwrap_or(TextureKind::TwoD);
            let tex = TexGen {
                kind,
                tci: (d.texcoord_index >> 16) & 0xFFFF,
                world_view: d.world_view,
                local_viewer: d.local_viewer,
            };
            // Os FVFs 0x102, 0x142, 0x152, 0x112 e 0x104 usam o pipeline
            // 0x144 (o `prepara_vertices` expande os vértices para o layout
            // 0x144): mesma chave de cache, sem pipeline novo. Vale
            // também para o passe MODULATE (que lê o mesmo buffer
            // preparado, já com a difusa real do 0x142/0x152). A
            // comparação usa o FVF base (`& 0xFFFF`) — as variantes com
            // `D3DFVF_TEXCOORDSIZE*` (ex.: 0x10102) normalizam para o
            // mesmo pipeline; o stride do pipeline é o da saída do
            // `prepara_vertices` (28 com UV `vec2`, 32 com `vec3`) —
            // o `prepara_vertices` sempre emite esse stride canônico,
            // qualquer que seja o stride de entrada do draw.
            let out_stride = if tex.tex_dim() == 3 { 32 } else { 28 };
            // VS de transformação (GPU clipa e interpola em perspectiva):
            // só p/ XYZ 0x102/0x142 2D com TCI passthrough-equivalente
            // (tci=2 gera coord da posição transformada — fica na CPU).
            // TCI inteiro no VS (passthrough/câmera/esfera/reflexão via
            // selects; wv+modo nos push constants) — qualquer tci vale.
            // Stage 0 (COLOROP/ALPHAOP/alpha test/TFACTOR) traduzido
            // p/ modos do FS. Override de difusa (TFACTOR) exige o
            // caminho CPU (`prepara_vertices` dobra o valor nos
            // vértices) — os caminhos VS/RHW na GPU ficam de fora
            // nesses draws.
            let stage0 = translate_stage0(
                d.stage0_state,
                d.alpha_test_state,
                d.texture_factor,
                textured,
                self.use_modulate_fs,
                d.blend,
                self.no_modulate,
                d.fvf & 0xFFFF,
            );
            let use_vs = self.use_vs_transform
                && stage0.diffuse_override.is_none()
                && stage0.modulate_scale <= 1
                && d.texture_transform.is_none()
                && d.transform.is_some()
                && matches!(
                    d.fvf & 0xFFFF,
                    FVF_XYZ_TEX1
                        | FVF_XYZ_DIFFUSE_TEX1
                        | FVF_XYZ_NORMAL_TEX1
                        | FVF_XYZ_NORMAL_DIFFUSE_TEX1
                )
                && tex.tex_dim() >= 2;
            // RHW (0x144) na GPU: upload é memcpy puro, escala/screen→NDC
            // no VS via push constants. 2D sempre; cubo/volume só quando
            // o FVF declara a UV com 3 componentes (TEXCOORDSIZE3) e o
            // stride comporta o flutuante extra — com stride 28 o
            // atributo vec3 leria o `x` do vértice seguinte como `w`,
            // então esses draws seguem no caminho CPU (que sintetiza
            // w=0, como antes).
            let rhw_uv3_ok =
                tex.tex_dim() == 2 || (d.stride >= 32 && fvf_texcoord_layout(d.fvf).3 >= 3);
            let use_rhw = self.use_vs_transform
                && stage0.diffuse_override.is_none()
                && stage0.modulate_scale <= 1
                && d.texture_transform.is_none()
                && d.transform.is_none()
                && (d.fvf & 0xFFFF) == FVF_XYZRHW_DIFFUSE_TEX1
                && tex.tex_dim() >= 2
                && rhw_uv3_ok
                && !use_vs;
            let variant: u32 = if use_vs {
                1
            } else if use_rhw {
                2
            } else {
                0
            } | (stage0.rgb_mode << 8)
                | (stage0.alpha_mode << 11)
                | (stage0.atest_func << 14)
                | (stage0.aref << 17);
            let (pipeline_fvf, pipeline_stride) = if use_vs {
                (d.fvf & 0xFFFF, d.stride)
            } else if use_rhw {
                (FVF_XYZRHW_DIFFUSE_TEX1, d.stride)
            } else {
                match d.fvf & 0xFFFF {
                    FVF_XYZ_TEX1
                    | FVF_XYZ_DIFFUSE_TEX1
                    | FVF_XYZ_NORMAL_DIFFUSE_TEX1
                    | FVF_XYZ_NORMAL_TEX1
                    | FVF_XYZRHW_TEX1
                    | FVF_XYZRHW_DIFFUSE_TEX1 => (FVF_XYZRHW_DIFFUSE_TEX1, out_stride),
                    _ => (d.fvf, d.stride),
                }
            };
            // MODULATE: fora do llvmpipe o FS faz `difusa × texel` em 1 passe
            // (ver `modulate_one_pass` abaixo). No llvmpipe, em dois passes:
            // a aritmética float do FS devolve 0 lá (medido), então o
            // `difusa × texel` do stage 0
            // é feito com blend de função fixa — passe 1 grava o texel
            // (blend off), passe 2 grava a difusa com `src=DST_COLOR,
            // dst=ZERO`. Só quando o blend do jogo está desligado; com o
            // blend do jogo ligado, o passe único (texel + blend do jogo)
            // é a aproximação (a difusa é ignorada — ver `textured_fs`).
            // FORA do llvmpipe o passe único usa o FS modulado mesmo com
            // blend ligado (a difusa — cor E alfa — entra no `OpFMul` e o
            // blend do jogo aplica-se sobre o resultado correto; é a
            // semântica D3D8 de COLOROP=MODULATE / ALPHAOP=MODULATE, que o
            // jogo usa para o fade das partículas e para a cor dos
            // materiais — sem isso a fumaça sai opaca e as rodas cinzas).
            // O FVF 0x102 não tem difusa (o `prepara_vertices` escreve
            // branco opaco), então o passe 2 é pulado: o texel do passe 1
            // já é o resultado final. O 0x142 e o 0x152 TÊM difusa real,
            // então o passe 2 roda para eles (como para o 0x144). O 0x112
            // e o 0x104 também não têm difusa (branco opaco) — passe 2
            // pulado, como o 0x102.
            // Depth: geometria 3D honra ZENABLE/ZWRITEENABLE/ZFUNC do
            // jogo (`d.depth_state`); os draws 2D 0x144 e 0x104 (XYZRHW,
            // pré-transformados) seguem a ordem de pintor, como antes
            // (depth desligado). O passe 2 do MODULATE redesenha a mesma
            // geometria: força LESSEQUAL p/ não falhar contra a própria
            // escrita do passe 1 quando o ZFUNC do jogo é LESS.
            let depth_state = if (d.fvf & 0xFFFF) == FVF_XYZRHW_DIFFUSE_TEX1
                || (d.fvf & 0xFFFF) == FVF_XYZRHW_TEX1
            {
                0
            } else {
                d.depth_state
            };
            let modulate_depth_state = if depth_state & 1 != 0 {
                (depth_state & !0x3C) | (4 << 2)
            } else {
                0
            };
            // Medição do prof_pipeline cobre os dois pipelines do draw
            // (o principal E o do passe MODULATE, quando houver).
            let prof_pipe_t0 = if self.prof {
                Some(std::time::Instant::now())
            } else {
                None
            };
            // MODULATE elegível (mesmas condições de sempre; o env virou o
            // campo `no_modulate`, lido no init). Fora do llvmpipe
            // (`use_modulate_fs`) o FS faz `difusa * texel` em UM passe —
            // bit 16 da variante do pipeline principal abaixo — e o passe 2
            // some; no llvmpipe (e só lá) segue o fallback de 2 passes.
            // Com blend do jogo ligado, o 1 passe modulado também vale
            // FORA do llvmpipe (`modulate_one_pass_eligible`); no llvmpipe
            // segue a aproximação antiga (texel + blend do jogo, difusa
            // ignorada — o FS lá não faz o `OpFMul`).
            // Passe 2 do MODULATE (llvmpipe, blend desligado): redesenha
            // com rgb=difusa e o mesmo alfa/alpha test do passe 1 —
            // blend `DST_COLOR`/`ZERO` multiplica o texel pela difusa
            // e o discard do alpha test casa com o do passe 1 (sem
            // isso o passe 2 multiplicava o fundo onde o passe 1
            // descartou).
            let modulate = if stage0.modulate_scale != 0 {
                let pass2_variant = (variant & !0x700) | (spirv::FS_MODE_DIF << 8);
                match self.pipeline_for(
                    pipeline_fvf,
                    d.primitive,
                    pipeline_stride,
                    true,
                    (true, Blend::DstColor, Blend::Zero),
                    modulate_depth_state,
                    kind,
                    pass2_variant
                        | if self.use_push_wv && variant & 3 == 1 {
                            32
                        } else {
                            0
                        },
                    target_format,
                ) {
                    Ok(p) => Some(p),
                    Err(e) => {
                        eprintln!("[vulkan] passe MODULATE ignorado: {e}");
                        None
                    }
                }
            } else {
                None
            };
            let pipe_res = self.pipeline_for(
                pipeline_fvf,
                d.primitive,
                pipeline_stride,
                textured,
                d.blend,
                depth_state,
                kind,
                variant
                    | if self.use_push_wv && variant & 3 == 1 {
                        32
                    } else {
                        0
                    },
                target_format,
            );
            if let Some(t) = prof_pipe_t0 {
                self.prof_pipeline_ns += t.elapsed().as_nanos() as u64;
            }
            let p = match pipe_res {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("[vulkan] draw ignorado: {e}");
                    continue;
                }
            };
            // O draw usa o snapshot do VB no momento do Draw (ver
            // `PendingDraw::vb_snapshot`); sem snapshot (não deve
            // acontecer), lê o VB vivo como antes.
            let vb_bytes: Vec<u8>;
            // Snapshot (cacheado) fatiado ao intervalo do draw; o fallback
            // vivo também é fatiado pelo mesmo intervalo.
            let src_bytes: &[u8] = if let Some(snap) = &d.vb_snapshot {
                let s = d.vb_range.0.min(snap.len());
                let e = d.vb_range.1.min(snap.len());
                if e <= s {
                    continue;
                }
                &snap[s..e]
            } else {
                match self.buffers.get(&d.vb) {
                    Some(vb) => {
                        let mem = vb.memory;
                        let size = vb.size;
                        let vb_mapped = vb.mapped_base;
                        if size == 0 || size > 64 * 1024 * 1024 {
                            continue;
                        }
                        // SAFETY: memória host-visible + coerente. Com
                        // mapping persistente, copia direto dele.
                        let bytes = unsafe {
                            let mut b = vec![0u8; size as usize];
                            if vb_mapped != 0 {
                                std::ptr::copy_nonoverlapping(
                                    vb_mapped as *const u8,
                                    b.as_mut_ptr(),
                                    size as usize,
                                );
                                Some(b)
                            } else {
                                match self.device.map_memory(
                                    mem,
                                    0,
                                    size,
                                    vk::MemoryMapFlags::empty(),
                                ) {
                                    Ok(p) => {
                                        std::ptr::copy_nonoverlapping(
                                            p as *const u8,
                                            b.as_mut_ptr(),
                                            size as usize,
                                        );
                                        self.device.unmap_memory(mem);
                                        Some(b)
                                    }
                                    Err(_) => None,
                                }
                            }
                        };
                        let Some(bytes) = bytes else { continue };
                        vb_bytes = bytes;
                        let s = d.vb_range.0.min(vb_bytes.len());
                        let e = d.vb_range.1.min(vb_bytes.len());
                        if e <= s {
                            continue;
                        }
                        &vb_bytes[s..e]
                    }
                    None => continue, // buffer destruído depois do Draw; ignora
                }
            };
            if let Some(t) = prof_res_t0 {
                self.prof_resolve_ns += t.elapsed().as_nanos() as u64;
            }
            let prof_t0 = if self.prof {
                Some(std::time::Instant::now())
            } else {
                None
            };
            let prep_res = if use_vs || use_rhw {
                self.upload_range_copy(src_bytes)
            } else {
                self.prepara_vertices(
                    src_bytes,
                    d.fvf,
                    d.stride,
                    d.transform.as_ref(),
                    &tex,
                    stage0.diffuse_override,
                    d.texture_transform,
                    stage0.modulate_scale,
                    extent,
                )
            };
            if let Some(t) = prof_t0 {
                self.prof_prepara_ns += t.elapsed().as_nanos() as u64;
            }
            match prep_res {
                Ok((buf, off)) => {
                    let (prep_stride, prep_bytes) = if variant & 3 != 0 {
                        (d.stride, src_bytes.len())
                    } else {
                        let s = 20 + tex.tex_dim() * 4;
                        (s, src_bytes.len() / d.stride as usize * s as usize)
                    };
                    // UBO da world_view (só variant 1): escrita já na
                    // fase de resolve (o loop de gravação tem borrow
                    // imutável do device). Falha aqui = draw ignorado.
                    let ubo_info = if variant & 3 == 1 && d.transform.is_some() && !self.use_push_wv
                    {
                        let wv = d.world_view.unwrap_or([0.0; 16]);
                        match self.ubo_write_wv(slot, &wv) {
                            Ok(v) => Some(v),
                            Err(e) => {
                                eprintln!("[vulkan] draw ignorado (ubo): {e}");
                                continue;
                            }
                        }
                    } else {
                        None
                    };
                    if drawlog {
                        // Intervalo da difusa no VB de entrada (D3D A8R8G8B8
                        // LE: byte3=alfa): 0x144→off 16, 0x142→off 12,
                        // 0x152→off 24; 0x102/0x112 não têm difusa.
                        let dif_off: Option<usize> = match d.fvf & 0xFFFF {
                            FVF_XYZRHW_DIFFUSE_TEX1 => Some(16),
                            FVF_XYZ_DIFFUSE_TEX1 => Some(12),
                            FVF_XYZ_NORMAL_DIFFUSE_TEX1 => Some(24),
                            _ => None,
                        };
                        let (mut dmin, mut dmax) = ([255u32; 4], [0u32; 4]);
                        let mut dif_n = 0usize;
                        if let Some(off) = dif_off {
                            let st = d.stride as usize;
                            if st > 0 {
                                for v in src_bytes.chunks(st) {
                                    if v.len() < off + 4 {
                                        break;
                                    }
                                    let c = u32::from_le_bytes([
                                        v[off],
                                        v[off + 1],
                                        v[off + 2],
                                        v[off + 3],
                                    ]);
                                    let ch = [
                                        (c >> 24) & 0xFF,
                                        (c >> 16) & 0xFF,
                                        (c >> 8) & 0xFF,
                                        c & 0xFF,
                                    ];
                                    for k in 0..4 {
                                        dmin[k] = dmin[k].min(ch[k]);
                                        dmax[k] = dmax[k].max(ch[k]);
                                    }
                                    dif_n += 1;
                                }
                            }
                        }
                        // Intervalo pos/UV dos quads RHW (0x104: uv@16;
                        // 0x144: uv@20) — p/ costuras de tile (x=767 do
                        // Bob Esponja): quad que termina em 767 ou UV que
                        // passa de 1 aparece aqui.
                        let uv_off: Option<usize> = match d.fvf & 0xFFFF {
                            FVF_XYZRHW_TEX1 => Some(16),
                            FVF_XYZRHW_DIFFUSE_TEX1 => Some(20),
                            _ => None,
                        };
                        let (mut pmin, mut pmax) = ([f32::MAX; 4], [f32::MIN; 4]);
                        if let Some(uo) = uv_off {
                            let st = d.stride as usize;
                            if st > 0 {
                                for v in src_bytes.chunks(st) {
                                    if v.len() < uo + 8 {
                                        break;
                                    }
                                    let f = |o: usize| {
                                        f32::from_le_bytes([v[o], v[o + 1], v[o + 2], v[o + 3]])
                                    };
                                    for (k, val) in
                                        [f(0), f(4), f(uo), f(uo + 4)].iter().enumerate()
                                    {
                                        pmin[k] = pmin[k].min(*val);
                                        pmax[k] = pmax[k].max(*val);
                                    }
                                }
                            }
                        }
                        let tex_s = match d
                            .texture
                            .and_then(|t| self.textures.get(&t).map(|tx| (tx.format, tx.extent)))
                        {
                            Some((f, e)) => format!("{f:?} {}x{}", e.width, e.height),
                            None => "none".to_string(),
                        };
                        // Bbox NDC (x,y,depth,w) + UV dos
                        // vértices 3D transformados na CPU.
                        let (mut nmin, mut nmax) = ([f32::MAX; 4], [f32::MIN; 4]);
                        let (mut umin, mut umax) = ([f32::MAX; 2], [f32::MIN; 2]);
                        if let Some(m) = d.transform {
                            let st = d.stride as usize;
                            let (_, _, uv_off, _) = fvf_texcoord_layout(d.fvf);
                            if st >= 12 {
                                for v in src_bytes.chunks(st) {
                                    if v.len() < st {
                                        break;
                                    }
                                    let f = |o: usize| {
                                        f32::from_le_bytes([v[o], v[o + 1], v[o + 2], v[o + 3]])
                                    };
                                    let (x, y, z) = (f(0), f(4), f(8));
                                    let cx = x * m[0] + y * m[4] + z * m[8] + m[12];
                                    let cy = x * m[1] + y * m[5] + z * m[9] + m[13];
                                    let cz = x * m[2] + y * m[6] + z * m[10] + m[14];
                                    let cw = x * m[3] + y * m[7] + z * m[11] + m[15];
                                    let vals = if cw.abs() > 1e-12 {
                                        [cx / cw, -cy / cw, cz / cw, cw]
                                    } else {
                                        [cx, -cy, cz, cw]
                                    };
                                    for k in 0..4 {
                                        nmin[k] = nmin[k].min(vals[k]);
                                        nmax[k] = nmax[k].max(vals[k]);
                                    }
                                    if st >= (uv_off + 2) * 4 {
                                        for k in 0..2 {
                                            let val = f((uv_off + k) * 4);
                                            umin[k] = umin[k].min(val);
                                            umax[k] = umax[k].max(val);
                                        }
                                    }
                                }
                            }
                        }
                        eprintln!(
                            "[drawlog] fr={} fvf={:#06x} prim={:?} vc={} blend={:?}/{:?}/{:?} stage0={:#x} atest={:#x} depth={:#x} tfactor={:#010x} vp={:?} mod2={} tid={:?} tex={} dif_n={} dif_min={:?} dif_max={:?} xyuv_min={:?} xyuv_max={:?} ndc_min={nmin:?} ndc_max={nmax:?} uv_min={umin:?} uv_max={umax:?}",
                            self.frame_seq,
                            d.fvf & 0xFFFF,
                            d.primitive,
                            d.vertex_count,
                            d.blend.0,
                            d.blend.1,
                            d.blend.2,
                            d.stage0_state,
                            d.alpha_test_state,
                            d.depth_state,
                            d.texture_factor,
                            d.viewport.map(|v| (v.x, v.y, v.width, v.height)),
                            modulate.is_some(),
                            d.texture.map(|t| t.0),
                            tex_s,
                            dif_n,
                            dmin,
                            dmax,
                            pmin,
                            pmax,
                        );
                    }
                    prepared.push((
                        d,
                        p,
                        buf,
                        off,
                        descriptor_set,
                        modulate,
                        prep_stride,
                        prep_bytes,
                        variant,
                        ubo_info,
                    ));
                }
                Err(e) => {
                    eprintln!("[vulkan] draw ignorado: {e}");
                }
            }
        } // Overlay de FPS sobre o frame (só back buffer).
        let fps_overlay = if is_main {
            self.prepare_fps_overlay()
        } else {
            None
        };
        let mode = (color.is_none() as u8) | ((depth.is_none() as u8) << 1);
        let render_pass = self.render_pass(mode, target_format)?;
        let clear = color.unwrap_or(ClearColor {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        });
        let depth = depth.unwrap_or(1.0);
        let prof_cmd_t0 = if self.prof {
            Some(std::time::Instant::now())
        } else {
            None
        };
        let vp = self.viewport.unwrap_or(Viewport {
            x: 0.0,
            y: 0.0,
            width: extent.width as f32,
            height: extent.height as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        });
        let device = &self.device;
        let cmd = self.frame_cmds[slot];
        // SAFETY: command buffer com RESET_COMMAND_BUFFER; objetos válidos.
        unsafe {
            device
                .reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty())
                .map_err(|e| EmuError::Gpu(format!("reset_command_buffer: {e}")))?;
            let begin = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            device
                .begin_command_buffer(cmd, &begin)
                .map_err(|e| EmuError::Gpu(format!("begin_command_buffer: {e}")))?;

            let range = vk::ImageSubresourceRange::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .base_mip_level(0)
                .level_count(1)
                .base_array_layer(0)
                .layer_count(1);
            let (src_stage, src_access) = match old_layout {
                vk::ImageLayout::UNDEFINED => (
                    vk::PipelineStageFlags::TOP_OF_PIPE,
                    vk::AccessFlags::empty(),
                ),
                // Textura alvo voltando de amostrada (shadow map do
                // frame anterior lido no passe principal).
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL => (
                    vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::AccessFlags::SHADER_READ,
                ),
                _ => (
                    vk::PipelineStageFlags::TRANSFER,
                    vk::AccessFlags::TRANSFER_READ,
                ),
            };
            let to_attachment = vk::ImageMemoryBarrier::default()
                .old_layout(old_layout)
                .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(target_image)
                .subresource_range(range)
                .src_access_mask(src_access)
                .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE);
            device.cmd_pipeline_barrier(
                cmd,
                src_stage,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_attachment],
            );

            let clear_values = [
                vk::ClearValue {
                    color: vk::ClearColorValue {
                        float32: [clear.r, clear.g, clear.b, clear.a],
                    },
                },
                vk::ClearValue {
                    depth_stencil: vk::ClearDepthStencilValue { depth, stencil },
                },
            ];
            let rp_begin = vk::RenderPassBeginInfo::default()
                .render_pass(render_pass)
                .framebuffer(framebuffer)
                .render_area(vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent: vk::Extent2D {
                        width: extent.width,
                        height: extent.height,
                    },
                })
                .clear_values(&clear_values);
            device.cmd_begin_render_pass(cmd, &rp_begin, vk::SubpassContents::INLINE);

            // Clears parciais do segmento (retângulo do viewport/rects
            // do D3D8) sobre o conteúdo preservado, antes dos draws.
            for &((l, t, r, b), c, d, st) in &clear_rects {
                let l = l.clamp(0, extent.width as i32);
                let t = t.clamp(0, extent.height as i32);
                let r = r.clamp(l, extent.width as i32);
                let b = b.clamp(t, extent.height as i32);
                if r <= l || b <= t {
                    continue;
                }
                let rect = vk::Rect2D {
                    offset: vk::Offset2D { x: l, y: t },
                    extent: vk::Extent2D {
                        width: (r - l) as u32,
                        height: (b - t) as u32,
                    },
                };
                let mut attachments = Vec::new();
                if let Some(c) = c {
                    attachments.push(
                        vk::ClearAttachment::default()
                            .aspect_mask(vk::ImageAspectFlags::COLOR)
                            .color_attachment(0)
                            .clear_value(vk::ClearValue {
                                color: vk::ClearColorValue {
                                    float32: [c.r, c.g, c.b, c.a],
                                },
                            }),
                    );
                }
                if d.is_some() || st.is_some() {
                    attachments.push(
                        vk::ClearAttachment::default()
                            .aspect_mask(vk::ImageAspectFlags::DEPTH)
                            .clear_value(vk::ClearValue {
                                depth_stencil: vk::ClearDepthStencilValue {
                                    depth: d.unwrap_or(1.0),
                                    stencil: st.unwrap_or(0),
                                },
                            }),
                    );
                }
                if !attachments.is_empty() {
                    let clear_rect = vk::ClearRect::default()
                        .rect(rect)
                        .base_array_layer(0)
                        .layer_count(1);
                    device.cmd_clear_attachments(
                        cmd,
                        &attachments,
                        std::slice::from_ref(&clear_rect),
                    );
                }
            }

            let viewport = vk::Viewport {
                x: vp.x,
                y: vp.y,
                width: vp.width,
                height: vp.height,
                min_depth: vp.min_depth,
                max_depth: vp.max_depth,
            };
            device.cmd_set_viewport(cmd, 0, std::slice::from_ref(&viewport));
            let scissor = vk::Rect2D {
                offset: vk::Offset2D {
                    x: vp.x.max(0.0) as i32,
                    y: vp.y.max(0.0) as i32,
                },
                extent: vk::Extent2D {
                    width: (vp.width.max(0.0) as u32).min(extent.width),
                    height: (vp.height.max(0.0) as u32).min(extent.height),
                },
            };
            device.cmd_set_scissor(cmd, 0, std::slice::from_ref(&scissor));

            // Cache de binds: draws seguidos com o mesmo pipeline/textura/IB
            // são a norma (runs do mesmo material), e cada `cmd_bind_*` é
            // uma chamada ao driver. O VB muda por draw (offset novo na
            // arena), exceto no passe 2 do MODULATE logo abaixo.
            let mut last_pipeline: Option<vk::Pipeline> = None;
            let mut last_set: Option<vk::DescriptorSet> = None;
            let mut last_vb: Option<(vk::Buffer, vk::DeviceSize)> = None;
            let mut last_ib: Option<(vk::Buffer, vk::IndexType)> = None;
            let mut last_push: Option<PushKey> = None;
            let mut last_vp: Option<Viewport> = None;
            // Fusão de draws consecutivos do mesmo estado (sem MODULATE):
            // runs com pipeline/textura/IB iguais e vértices contíguos na
            // arena viram UM cmd_draw — economiza bind+draw por draw dentro
            // do run (a ordem de pintura se mantém: as cópias estão na arena
            // na ordem dos draws e o draw fundido as rasteriza em sequência).
            let mut pi = 0usize;
            if let Some(t) = prof_cmd_t0 {
                self.prof_cmdsetup_ns += t.elapsed().as_nanos() as u64;
            }
            let prof_loop_t0 = if self.prof {
                Some(std::time::Instant::now())
            } else {
                None
            };
            while pi < prepared.len() {
                let (
                    d,
                    pipeline,
                    vb_buf,
                    vb_off,
                    descriptor_set,
                    modulate,
                    prep_stride,
                    prep_bytes,
                    draw_kind,
                    ubo_info,
                ) = &prepared[pi];
                let mut run_end = pi + 1;
                let mut total_count = d.vertex_count;
                let mut run_bytes = *prep_bytes as u64;
                // Só não-indexados por ora: a fusão indexada mudava pixels
                // (15k px no A/B de screenshot 1B — interior de UI sumia),
                // apesar das condições de contiguidade/verificação de
                // vertex_offset; não-indexados são pixel-idênticos no A/B.
                if modulate.is_none() && self.merge_draws && d.ib.is_none() && *draw_kind != 1 {
                    while run_end < prepared.len() {
                        let (dn, pn, bn, on, sn, mn, _stn, bsn, kindn, _ubon) = &prepared[run_end];
                        if mn.is_some()
                            || *kindn == 1
                            || *pn != *pipeline
                            || sn != descriptor_set
                            || *bn != *vb_buf
                            || dn.viewport != d.viewport
                        {
                            break;
                        }
                        if *on != *vb_off + run_bytes {
                            break;
                        }
                        let ok = if d.ib.is_some() {
                            dn.ib == d.ib
                                && dn.index_format == d.index_format
                                && dn.first_index == d.first_index + total_count
                                && dn.vertex_offset + ((*on - *vb_off) / *prep_stride as u64) as i32
                                    == d.vertex_offset
                        } else {
                            dn.ib.is_none()
                        };
                        if !ok {
                            break;
                        }
                        total_count += dn.vertex_count;
                        run_bytes += *bsn as u64;
                        run_end += 1;
                    }
                }
                let prof_bind_t0 = if self.prof {
                    Some(std::time::Instant::now())
                } else {
                    None
                };
                let merged = run_end - pi;
                // Viewport por draw: passes de sombra (122×122/128×128)
                // não podem rasterizar em tela cheia. XYZRHW
                // (`transform=None`) já vem em coordenadas de tela —
                // viewport inteiro para ele, como no D3D8.
                let eff_vp = if d.transform.is_some() {
                    scale_viewport_to_target(d.viewport.unwrap_or(vp), extent)
                } else {
                    Viewport {
                        x: 0.0,
                        y: 0.0,
                        width: extent.width as f32,
                        height: extent.height as f32,
                        min_depth: 0.0,
                        max_depth: 1.0,
                    }
                };
                if last_vp != Some(eff_vp) {
                    let viewport = vk::Viewport {
                        x: eff_vp.x,
                        y: eff_vp.y,
                        width: eff_vp.width,
                        height: eff_vp.height,
                        min_depth: eff_vp.min_depth,
                        max_depth: eff_vp.max_depth,
                    };
                    device.cmd_set_viewport(cmd, 0, std::slice::from_ref(&viewport));
                    let scissor = vk::Rect2D {
                        offset: vk::Offset2D {
                            x: eff_vp.x.max(0.0) as i32,
                            y: eff_vp.y.max(0.0) as i32,
                        },
                        extent: vk::Extent2D {
                            width: (eff_vp.width.max(0.0) as u32).min(extent.width),
                            height: (eff_vp.height.max(0.0) as u32).min(extent.height),
                        },
                    };
                    device.cmd_set_scissor(cmd, 0, std::slice::from_ref(&scissor));
                    last_vp = Some(eff_vp);
                }
                if last_pipeline != Some(*pipeline) {
                    self.binds_pipe += 1;
                    device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, *pipeline);
                    last_pipeline = Some(*pipeline);
                }
                // Textura ligada: amarra o descriptor set dela (set 0) antes
                // do draw — o FS texturizado amostra dele.
                if let Some(set) = descriptor_set {
                    if last_set != Some(*set) {
                        let layout = self.pipeline_layout;
                        if let Some(layout) = layout {
                            self.binds_set0 += 1;
                            self.binds_set += 1;
                            device.cmd_bind_descriptor_sets(
                                cmd,
                                vk::PipelineBindPoint::GRAPHICS,
                                layout,
                                0,
                                std::slice::from_ref(set),
                                &[],
                            );
                            last_set = Some(*set);
                        }
                    }
                }
                // O buffer amarrado é o scratch pré-transformado (tela→NDC);
                // `vb_off` é o offset da cópia deste draw na arena.
                if last_vb != Some((*vb_buf, *vb_off)) {
                    self.binds_vb += 1;
                    device.cmd_bind_vertex_buffers(
                        cmd,
                        0,
                        std::slice::from_ref(vb_buf),
                        std::slice::from_ref(vb_off),
                    );
                    last_vb = Some((*vb_buf, *vb_off));
                }
                // Matriz do VS de transformação (push constants; o passe 2
                // do MODULATE reutiliza os mesmos valores).
                if *draw_kind == 1 {
                    if let Some(m) = &d.transform {
                        let adj = adjusted_matrix(m);
                        let tci = (d.texcoord_index >> 16) & 0xFFFF;
                        let viewer = if d.local_viewer { 1u32 } else { 0u32 };
                        // world_view já escrita no UBO dinâmico na fase
                        // de resolve (ver `prepared`); aqui só amarra o
                        // set 1 com o offset dinâmico do draw.
                        if let Some((ubo_set, dyn_off)) = ubo_info {
                            if let Some(layout) = self.pipeline_layout {
                                self.binds_set1 += 1;
                                self.binds_set += 1;
                                device.cmd_bind_descriptor_sets(
                                    cmd,
                                    vk::PipelineBindPoint::GRAPHICS,
                                    layout,
                                    1,
                                    std::slice::from_ref(ubo_set),
                                    &[*dyn_off],
                                );
                            }
                        }
                        let wv = d.world_view.unwrap_or([0.0; 16]);
                        let key = PushKey::Xform(adj, wv, tci, viewer);
                        if last_push != Some(key) {
                            if let Some(layout) = self.pipeline_layout {
                                if self.use_push_wv {
                                    let mut words = [0u32; 34];
                                    for (i, f) in adj.iter().enumerate() {
                                        words[i] = f.to_bits();
                                    }
                                    for (i, f) in wv.iter().enumerate() {
                                        words[16 + i] = f.to_bits();
                                    }
                                    words[32] = tci;
                                    words[33] = viewer;
                                    let bytes = unsafe {
                                        std::slice::from_raw_parts(words.as_ptr() as *const u8, 136)
                                    };
                                    device.cmd_push_constants(
                                        cmd,
                                        layout,
                                        vk::ShaderStageFlags::VERTEX,
                                        0,
                                        bytes,
                                    );
                                } else {
                                    let mut words = [0u32; 18];
                                    for (i, f) in adj.iter().enumerate() {
                                        words[i] = f.to_bits();
                                    }
                                    words[16] = tci;
                                    words[17] = viewer;
                                    let bytes = unsafe {
                                        std::slice::from_raw_parts(words.as_ptr() as *const u8, 72)
                                    };
                                    device.cmd_push_constants(
                                        cmd,
                                        layout,
                                        vk::ShaderStageFlags::VERTEX,
                                        0,
                                        bytes,
                                    );
                                }
                            }
                            last_push = Some(key);
                        }
                    }
                }
                if *draw_kind == 2 {
                    let sb = (
                        2.0 / extent.width.max(1) as f32,
                        2.0 / extent.height.max(1) as f32,
                    );
                    let key = PushKey::Rhw(sb.0, sb.1);
                    if last_push != Some(key) {
                        if let Some(layout) = self.pipeline_layout {
                            let words = [sb.0.to_bits(), sb.1.to_bits(), 0, 0];
                            let bytes = unsafe {
                                std::slice::from_raw_parts(words.as_ptr() as *const u8, 16)
                            };
                            device.cmd_push_constants(
                                cmd,
                                layout,
                                vk::ShaderStageFlags::VERTEX,
                                0,
                                bytes,
                            );
                        }
                        last_push = Some(key);
                    }
                }
                if let Some(t) = prof_bind_t0 {
                    self.prof_binds_ns += t.elapsed().as_nanos() as u64;
                }
                let prof_draw_t0 = if self.prof {
                    Some(std::time::Instant::now())
                } else {
                    None
                };
                if let Some(ib_res) = d.ib {
                    let Some(ib) = self.buffers.get(&ib_res) else {
                        pi = run_end;
                        continue;
                    };
                    let ty = if d.index_format == 102 {
                        vk::IndexType::UINT32
                    } else {
                        vk::IndexType::UINT16
                    };
                    if last_ib != Some((ib.buffer, ty)) {
                        self.binds_ib += 1;
                        device.cmd_bind_index_buffer(cmd, ib.buffer, 0, ty);
                        last_ib = Some((ib.buffer, ty));
                    }
                    self.draw_calls_rec += 1;
                    device.cmd_draw_indexed(cmd, total_count, 1, d.first_index, d.vertex_offset, 0);
                } else {
                    self.draw_calls_rec += 1;
                    device.cmd_draw(cmd, total_count, 1, d.first_vertex, 0);
                }
                let _ = merged;
                // Passe 2 do MODULATE: redesenha a mesma geometria com o
                // pipeline difuso e blend `src=DST_COLOR, dst=ZERO` — o
                // framebuffer já tem o texel do passe 1, então o resultado
                // é `difusa × texel` (cor e alfa). Sem depth, o segundo
                // passe cobre exatamente os mesmos pixels do primeiro.
                if let Some(mod_pipeline) = modulate {
                    if last_pipeline != Some(*mod_pipeline) {
                        self.binds_pipe += 1;
                        device.cmd_bind_pipeline(
                            cmd,
                            vk::PipelineBindPoint::GRAPHICS,
                            *mod_pipeline,
                        );
                        last_pipeline = Some(*mod_pipeline);
                    }
                    if last_vb != Some((*vb_buf, *vb_off)) {
                        self.binds_vb += 1;
                        device.cmd_bind_vertex_buffers(
                            cmd,
                            0,
                            std::slice::from_ref(vb_buf),
                            std::slice::from_ref(vb_off),
                        );
                        last_vb = Some((*vb_buf, *vb_off));
                    }
                    if let Some(ib_res) = d.ib {
                        let Some(ib) = self.buffers.get(&ib_res) else {
                            pi = run_end;
                            continue;
                        };
                        let ty = if d.index_format == 102 {
                            vk::IndexType::UINT32
                        } else {
                            vk::IndexType::UINT16
                        };
                        if last_ib != Some((ib.buffer, ty)) {
                            self.binds_ib += 1;
                            device.cmd_bind_index_buffer(cmd, ib.buffer, 0, ty);
                            last_ib = Some((ib.buffer, ty));
                        }
                        self.draw_calls_rec += 1;
                        device.cmd_draw_indexed(
                            cmd,
                            d.vertex_count,
                            1,
                            d.first_index,
                            d.vertex_offset,
                            0,
                        );
                    } else {
                        self.draw_calls_rec += 1;
                        device.cmd_draw(cmd, d.vertex_count, 1, d.first_vertex, 0);
                    }
                }
                if let Some(t) = prof_draw_t0 {
                    self.prof_draws_ns += t.elapsed().as_nanos() as u64;
                }
                pi = run_end;
            }
            if let Some(t) = prof_loop_t0 {
                self.prof_recordloop_ns += t.elapsed().as_nanos() as u64;
            }
            // Overlay de FPS por cima de tudo (pipeline sem depth test).
            if let Some((pipe, buf, off, count)) = fps_overlay {
                let viewport = vk::Viewport {
                    x: 0.0,
                    y: 0.0,
                    width: extent.width as f32,
                    height: extent.height as f32,
                    min_depth: 0.0,
                    max_depth: 1.0,
                };
                device.cmd_set_viewport(cmd, 0, std::slice::from_ref(&viewport));
                let scissor = vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent: vk::Extent2D {
                        width: extent.width,
                        height: extent.height,
                    },
                };
                device.cmd_set_scissor(cmd, 0, std::slice::from_ref(&scissor));
                self.binds_pipe += 1;
                device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, pipe);
                self.binds_vb += 1;
                device.cmd_bind_vertex_buffers(
                    cmd,
                    0,
                    std::slice::from_ref(&buf),
                    std::slice::from_ref(&off),
                );
                self.draw_calls_rec += 1;
                device.cmd_draw(cmd, count, 1, 0, 0);
            }

            device.cmd_end_render_pass(cmd);

            // Saída do passe: back buffer fica TRANSFER_SRC (blit do
            // Present/readback); render target volta a SHADER_READ_ONLY
            // p/ ser amostrado nos segmentos seguintes (shadow map).
            let (final_layout, dst_stage, dst_access) = if is_main {
                (
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::AccessFlags::TRANSFER_READ,
                )
            } else {
                (
                    vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                    vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::AccessFlags::SHADER_READ,
                )
            };
            let to_src = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .new_layout(final_layout)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(target_image)
                .subresource_range(range)
                .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                .dst_access_mask(dst_access);
            device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                dst_stage,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_src],
            );

            if wait {
                device
                    .end_command_buffer(cmd)
                    .map_err(|e| EmuError::Gpu(format!("end_command_buffer: {e}")))?;
            }
        }
        if is_main {
            self.rt_layout = vk::ImageLayout::TRANSFER_SRC_OPTIMAL;
        } else if let Some(res) = seg.target {
            if let Some(tex) = self.textures.get_mut(&res) {
                tex.layout = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
                tex.rt_rendered = true;
            }
        }
        if let Some(t) = prof_cmd_t0 {
            self.prof_cmd_ns += t.elapsed().as_nanos() as u64;
        }
        if wait {
            let prof_sub_t0 = if self.prof {
                Some(std::time::Instant::now())
            } else {
                None
            };
            self.submit_frame_slot(slot)?;
            self.frame_slot ^= 1;
            if let Some(t) = prof_sub_t0 {
                self.prof_submit_ns += t.elapsed().as_nanos() as u64;
            }
        }
        if let Some(t) = prof_t0 {
            self.prof_record_ns += t.elapsed().as_nanos() as u64;
        }
        // `!wait`: o cmd fica aberto para o chamador gravar o blit em cima
        // e submeter uma vez só (Present com superfície).
        Ok(())
    }
}

/// Tradução das ops do stage 0 (COLOROP/ALPHAOP + alpha test) para o
/// FS: modos `spirv::FS_MODE_*` de cor e alfa, alpha test e o override
/// da difusa quando um arg é TFACTOR (a CPU dobra o TFACTOR nos
/// vértices — o FS só conhece texel × difusa).
struct Stage0Fs {
    rgb_mode: u32,
    alpha_mode: u32,
    atest_func: u32,
    aref: u32,
    /// `(valor, máscara)` ARGB aplicado à difusa de cada vértice.
    diffuse_override: Option<(u32, u32)>,
    /// MODULATE/MODULATE2X/MODULATE4X de cor no llvmpipe: passe 2 com
    /// blend `DST_COLOR` multiplicando pela difusa × escala (1/2/4;
    /// 0 = sem passe 2). O FS lá não faz `OpFMul`, e ignorar a difusa
    /// lavava o Madagascar (silhuetas distantes com difusa escura
    /// azulada saíam texel puro, céu/chão brancos). Com blend
    /// SrcAlpha/InvSrcAlpha o passe 2 também multiplica o fundo onde
    /// o alfa do texel é parcial — aproximação bem menor que ignorar
    /// a difusa; blend aditivo fica de fora (multiplicar o fundo
    /// apagaria a cena).
    modulate_scale: u32,
}

/// Fonte de um arg do stage 0 (`D3DTA_*`): 0=DIFFUSE, 1=CURRENT
/// (no stage 0 é a difusa), 2=TEXTURE, 3=TFACTOR, 4=SPECULAR
/// (aproximado pela difusa — não rastreamos a especular).
#[derive(Clone, Copy, PartialEq)]
enum Stage0Src {
    Tex,
    Dif,
    Tfactor,
}

fn stage0_src(arg: u32) -> Stage0Src {
    match arg {
        2 => Stage0Src::Tex,
        3 => Stage0Src::Tfactor,
        _ => Stage0Src::Dif,
    }
}

/// Modo FS de um canal (cor ou alfa) a partir da op + args, e o
/// override de difusa necessário (máscara do canal: RGB ou alfa).
/// `fs_arith` = FS com aritmética float funcional (fora do llvmpipe);
/// sem ela, MODULATE/ADD caem para o texel (e o MODULATE de cor com
/// blend desligado vira o passe 2 — decidido pelo chamador).
fn stage0_channel_mode(
    op: u32,
    arg1: u32,
    arg2: u32,
    channel_mask: u32,
    texture_factor: u32,
    fs_arith: bool,
) -> (u32, Option<(u32, u32)>, u32) {
    use spirv::{
        FS_MODE_ADD, FS_MODE_DIF, FS_MODE_MODULATE, FS_MODE_MODULATE2X, FS_MODE_MODULATE4X,
        FS_MODE_TEX,
    };
    let (s1, s2) = (stage0_src(arg1), stage0_src(arg2));
    let select = |s: Stage0Src| match s {
        Stage0Src::Tex => (FS_MODE_TEX, None, 0),
        Stage0Src::Dif => (FS_MODE_DIF, None, 0),
        Stage0Src::Tfactor => (FS_MODE_DIF, Some((texture_factor, channel_mask)), 0),
    };
    match op {
        1 => (FS_MODE_DIF, None, 0), // DISABLE: sai a difusa
        2 => select(s1),             // SELECTARG1
        3 => select(s2),             // SELECTARG2
        4 | 5 | 6 | 7 | 8 | 9 => {
            // MODULATE/MODULATE2X/MODULATE4X/ADD/ADDSIGNED(-2X aprox. ADD)
            let combine = match op {
                4 => FS_MODE_MODULATE,
                5 => FS_MODE_MODULATE2X,
                6 => FS_MODE_MODULATE4X,
                _ => FS_MODE_ADD,
            };
            let (mode, ov) = match (s1, s2) {
                (Stage0Src::Tex, Stage0Src::Dif) | (Stage0Src::Dif, Stage0Src::Tex) => {
                    (combine, None)
                }
                (Stage0Src::Tex, Stage0Src::Tfactor) | (Stage0Src::Tfactor, Stage0Src::Tex) => {
                    (combine, Some((texture_factor, channel_mask)))
                }
                (Stage0Src::Tex, Stage0Src::Tex) => (FS_MODE_TEX, None),
                (Stage0Src::Tfactor, Stage0Src::Tfactor) => {
                    (FS_MODE_DIF, Some((texture_factor, channel_mask)))
                }
                // dif×dif / dif×tfactor: sem segundo slot p/ a difusa;
                // aproxima pela difusa.
                _ => (FS_MODE_DIF, None),
            };
            if fs_arith {
                (mode, ov, 0)
            } else if matches!(
                mode,
                FS_MODE_MODULATE | FS_MODE_MODULATE2X | FS_MODE_MODULATE4X
            ) {
                // llvmpipe: texel no passe 1; passe 2 multiplica pela
                // difusa × escala da op (decisão final no chamador).
                let scale = match op {
                    4 => 1,
                    5 => 2,
                    _ => 4,
                };
                (FS_MODE_TEX, ov, scale)
            } else if mode == FS_MODE_DIF {
                (mode, ov, 0)
            } else {
                (FS_MODE_TEX, ov, 0)
            }
        }
        // Ops exóticas (SUBTRACT, DOTPRODUCT3, LERP...): aproxima pela
        // difusa, como o DISABLE.
        _ => (FS_MODE_DIF, None, 0),
    }
}

fn translate_stage0(
    stage0_state: u32,
    alpha_test_state: u32,
    texture_factor: u32,
    textured: bool,
    fs_arith: bool,
    blend: (bool, Blend, Blend),
    no_modulate: bool,
    fvf_base: u32,
) -> Stage0Fs {
    let (rgb_mode, rgb_ov, rgb_mod) = stage0_channel_mode(
        stage0_state & 0xF,
        (stage0_state >> 4) & 0x7,
        (stage0_state >> 7) & 0x7,
        0x00ff_ffff,
        texture_factor,
        fs_arith,
    );
    let (alpha_mode, alpha_ov, _) = stage0_channel_mode(
        (stage0_state >> 10) & 0xF,
        (stage0_state >> 14) & 0x7,
        (stage0_state >> 17) & 0x7,
        0xff00_0000,
        texture_factor,
        fs_arith,
    );
    // Funde os overrides (RGB e alfa têm máscaras disjuntas).
    let diffuse_override = match (rgb_ov, alpha_ov) {
        (Some((v1, m1)), Some((v2, m2))) => Some(((v1 & m1) | (v2 & m2), m1 | m2)),
        (Some(o), None) | (None, Some(o)) => Some(o),
        (None, None) => None,
    };
    let atest_func = if alpha_test_state & 1 != 0 {
        (alpha_test_state >> 9) & 0xF
    } else {
        0
    };
    Stage0Fs {
        rgb_mode: if textured {
            rgb_mode
        } else {
            spirv::FS_MODE_DIF
        },
        alpha_mode: if textured {
            alpha_mode
        } else {
            spirv::FS_MODE_DIF
        },
        atest_func: if atest_func == 8 { 0 } else { atest_func },
        aref: (alpha_test_state >> 1) & 0xFF,
        diffuse_override,
        modulate_scale: if textured
            && rgb_mod != 0
            && (!blend.0 || (blend.1 == Blend::SrcAlpha && blend.2 == Blend::InvSrcAlpha))
            && !no_modulate
            && fvf_base != FVF_XYZ_TEX1
            && fvf_base != FVF_XYZ_NORMAL_TEX1
            && fvf_base != FVF_XYZRHW_TEX1
        {
            rgb_mod
        } else {
            0
        },
    }
}

/// Mapeia um fator de blend do emulador para o fator Vulkan.
/// Glifo 5×7 do overlay de FPS (7 linhas, 5 bits — bit 4 = pixel esquerdo).
/// Só o alfabeto do texto "<N> FPS".
/// MODULATE elegível para um draw texturizado: o FS de 1 passe
/// (`difusa × texel`, bit 16 da variante) vale sempre que o draw tem
/// difusa (FVF 0x102/0x112/0x104 não têm) e o `no_modulate` não foi pedido.
/// Com blend do jogo ligado, só vale fora do llvmpipe (`use_modulate_fs`
/// — o FS lá não faz o `OpFMul`); com blend desligado vale em todo
/// device (no llvmpipe o 1 passe vira o fallback de 2 passes com blend
/// `DST_COLOR`/`ZERO`, no resto é o FS modulado). Função pura p/ o
/// teste unitário — a decisão é a mesma no `record_and_submit_frame`.
fn modulate_one_pass_eligible(
    textured: bool,
    no_modulate: bool,
    blend_on: bool,
    use_modulate_fs: bool,
    fvf_base: u32,
) -> bool {
    textured
        && !no_modulate
        && (!blend_on || use_modulate_fs)
        && fvf_base != FVF_XYZ_TEX1
        && fvf_base != FVF_XYZ_NORMAL_TEX1
        && fvf_base != FVF_XYZRHW_TEX1
}

fn fps_glyph(c: char) -> [u8; 7] {
    match c {
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
        ],
        '3' => [
            0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        '6' => [
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
        ],
        'F' => [
            0b11111, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000, 0b10000,
        ],
        'P' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'S' => [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        _ => [0; 7],
    }
}

/// Modo de apresentação do swapchain: MAILBOX se houver (sem travar no
/// vsync, triple-buffer), senão FIFO. Com `EMU_PRESENT_IMMEDIATE=1`,
/// IMMEDIATE tem prioridade (sem limite de refresh — útil para medir o
/// throughput real do emulador na janela; pode dar tearing).
/// `VK_MAKE_VERSION`/`VK_MAKE_API_VERSION` (variante 0) → `"major.minor.patch"`.
fn format_vk_version(v: u32) -> String {
    format!("{}.{}.{}", v >> 22, (v >> 12) & 0x3ff, v & 0xfff)
}

fn choose_present_mode(modes: &[vk::PresentModeKHR]) -> vk::PresentModeKHR {
    if std::env::var("EMU_PRESENT_IMMEDIATE").is_ok()
        && modes.contains(&vk::PresentModeKHR::IMMEDIATE)
    {
        return vk::PresentModeKHR::IMMEDIATE;
    }
    if modes.contains(&vk::PresentModeKHR::MAILBOX) {
        vk::PresentModeKHR::MAILBOX
    } else {
        vk::PresentModeKHR::FIFO
    }
}

fn blend_factor(b: Blend) -> vk::BlendFactor {
    match b {
        Blend::Zero => vk::BlendFactor::ZERO,
        Blend::One => vk::BlendFactor::ONE,
        Blend::SrcAlpha => vk::BlendFactor::SRC_ALPHA,
        Blend::InvSrcAlpha => vk::BlendFactor::ONE_MINUS_SRC_ALPHA,
        Blend::SrcColor => vk::BlendFactor::SRC_COLOR,
        Blend::InvSrcColor => vk::BlendFactor::ONE_MINUS_SRC_COLOR,
        Blend::DstAlpha => vk::BlendFactor::DST_ALPHA,
        Blend::InvDstAlpha => vk::BlendFactor::ONE_MINUS_DST_ALPHA,
        Blend::DstColor => vk::BlendFactor::DST_COLOR,
        Blend::InvDstColor => vk::BlendFactor::ONE_MINUS_DST_COLOR,
    }
}

/// Mapeia a topologia D3D para a topologia Vulkan.
fn primitive_topology(p: Primitive) -> vk::PrimitiveTopology {
    match p {
        Primitive::PointList => vk::PrimitiveTopology::POINT_LIST,
        Primitive::LineList => vk::PrimitiveTopology::LINE_LIST,
        Primitive::LineStrip => vk::PrimitiveTopology::LINE_STRIP,
        Primitive::TriangleList => vk::PrimitiveTopology::TRIANGLE_LIST,
        Primitive::TriangleStrip => vk::PrimitiveTopology::TRIANGLE_STRIP,
        Primitive::TriangleFan => vk::PrimitiveTopology::TRIANGLE_FAN,
    }
}

/// Bytes por texel de um formato Vulkan de textura (0 = desconhecido).
fn texel_bytes(format: vk::Format) -> u32 {
    match format {
        vk::Format::B8G8R8A8_UNORM => 4,
        vk::Format::R5G6B5_UNORM_PACK16
        | vk::Format::A1R5G5B5_UNORM_PACK16
        | vk::Format::A4R4G4B4_UNORM_PACK16 => 2,
        // ASTC 4×4: 16 bytes / 16 texels = 1 byte/texel médio. Só usado
        // como guarda de validade no upload — a cópia comprimida usa
        // `bufferRowLength = 0` (ver `update_texture`).
        vk::Format::ASTC_4X4_UNORM_BLOCK => 1,
        _ => 0,
    }
}

/// Mapeia o formato do emulador para o formato Vulkan da imagem.
/// Devolve `(vk_format, converte_para_bgra8_na_cpu)`:
/// - 32 bits BGRA vai direto (`B8G8R8A8_UNORM` — o layout de bytes do
///   `A8R8G8B8` do D3D é idêntico ao BGRA8);
/// - `A8`/`L8`/`A8L8` viram BGRA8 na CPU (o FS é agnóstico a formato e
///   sempre amostra BGRA8);
/// - 16 bits vão para os formatos packed correspondentes — EXCETO o
///   `A4R4G4B4`, que vira BGRA8 na CPU: o formato Vulkan
///   `A4R4G4B4_UNORM_PACK16` é Vulkan 1.3 (o app usa 1.1) e o Adreno não
///   o aceita; criar a imagem com ele é uso inválido (validation error)
///   e derruba o device;
/// - o resto (`P8`, DXT, `V8U8`, profundidade) não tem equivalente aqui:
///   `None` — o chamador cria um placeholder branco e loga.
#[allow(dead_code)] // usado pelos testes de conversão abaixo
fn texture_vk_format(format: TextureFormat) -> (Option<vk::Format>, bool) {
    texture_vk_format_astc(format, false)
}

/// Como [`texture_vk_format`], mas com `use_astc`: quando o device não
/// tem BCn utilizável e suporta ASTC LDR 4×4 (ver
/// `VulkanGpu::bc_use_astc`), DXT1/3/5 viram `ASTC_4X4_UNORM_BLOCK` —
/// o upload transcodifica BCn→ASTC na CPU (`crate::astc`) em vez de
/// decodificar para BGRA8. Com BCn presente o caminho é o histórico
/// (decode BGRA), sem mudança.
fn texture_vk_format_astc(format: TextureFormat, use_astc: bool) -> (Option<vk::Format>, bool) {
    use TextureFormat::*;
    match format {
        A8R8G8B8 | X8R8G8B8 => (Some(vk::Format::B8G8R8A8_UNORM), false),
        R5G6B5 => (Some(vk::Format::R5G6B5_UNORM_PACK16), false),
        X1R5G5B5 | A1R5G5B5 => (Some(vk::Format::A1R5G5B5_UNORM_PACK16), false),
        A4R4G4B4 => (Some(vk::Format::B8G8R8A8_UNORM), true),
        A8 | L8 | A8L8 => (Some(vk::Format::B8G8R8A8_UNORM), true),
        // DXT1/3/5: ASTC transcodificado na CPU, ou decode p/ BGRA8.
        Dxt1 | Dxt3 | Dxt5 if use_astc => (Some(vk::Format::ASTC_4X4_UNORM_BLOCK), false),
        Dxt1 | Dxt3 | Dxt5 => (Some(vk::Format::B8G8R8A8_UNORM), true),
        P8 => (Some(vk::Format::B8G8R8A8_UNORM), true),
        _ => (None, false),
    }
}

/// Converte os bytes do guest para o layout da imagem Vulkan.
/// Devolve `(bytes, row_pitch)` — o pitch pode mudar (`A8`/`L8`/`A8L8`
/// viram BGRA8, 4 bytes por pixel).
/// - `X8R8G8B8`: o byte X (alfa) vai para 0xFF — sem alfa no D3D, e um 0x00
///   ali deixaria a textura transparente com o blend ligado;
/// - `X1R5G5B5`: o bit X (alfa) vai para 1, pelo mesmo motivo;
/// - `A8` → BGRA8 branco com alfa = valor; `L8` → BGRA8 (L,L,L,255);
///   `A8L8` → BGRA8 (L,L,L,A);
/// - demais: os bytes vão como estão.
/// Downsample 2×2 (box) de BGRA8 com replicação de borda — p/ gerar a
/// cadeia mip de texturas de nível único no primeiro upload.
fn box_downsample_bgra(src: &[u8], pitch: u32, w: u32, h: u32, nw: u32, nh: u32) -> Vec<u8> {
    let (w, h, nw, nh) = (w as usize, h as usize, nw as usize, nh as usize);
    let sp = pitch as usize;
    let mut out = vec![0u8; nw * 4 * nh];
    for y in 0..nh {
        for x in 0..nw {
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for dy in 0..2usize {
                for dx in 0..2usize {
                    let sx = (2 * x + dx).min(w - 1);
                    let sy = (2 * y + dy).min(h - 1);
                    let i = sy * sp + sx * 4;
                    if i + 4 <= src.len() {
                        for c in 0..4 {
                            acc[c] += src[i + c] as u32;
                        }
                        n += 1;
                    }
                }
            }
            let o = (y * nw + x) * 4;
            if n > 0 {
                for c in 0..4 {
                    out[o + c] = (acc[c] / n) as u8;
                }
            }
        }
    }
    out
}

fn convert_texture_bytes(
    format: TextureFormat,
    data: &[u8],
    row_pitch: u32,
    width: u32,
    height: u32,
    palette: Option<[u32; 256]>,
) -> (Vec<u8>, u32) {
    use TextureFormat::*;
    match format {
        X8R8G8B8 => {
            let mut out = data.to_vec();
            let stride = row_pitch as usize;
            for y in 0..height as usize {
                for x in 0..width as usize {
                    let i = y * stride + x * 4 + 3;
                    if i < out.len() {
                        out[i] = 0xFF;
                    }
                }
            }
            (out, row_pitch)
        }
        X1R5G5B5 => {
            let mut out = data.to_vec();
            let stride = row_pitch as usize;
            for y in 0..height as usize {
                for x in 0..width as usize {
                    let i = y * stride + x * 2;
                    if i + 1 < out.len() {
                        let v = u16::from_le_bytes([out[i], out[i + 1]]) | 0x8000;
                        out[i..i + 2].copy_from_slice(&v.to_le_bytes());
                    }
                }
            }
            (out, row_pitch)
        }
        A4R4G4B4 => {
            // 16 bits: A|R|G|B, 4 bits cada (u16 little-endian) — expande
            // para BGRA8 na CPU (nibble * 17). Ver `texture_vk_format`.
            let in_stride = row_pitch as usize;
            let mut out = vec![0u8; (width as usize) * 4 * (height as usize)];
            for y in 0..height as usize {
                for x in 0..width as usize {
                    let i = y * in_stride + x * 2;
                    if i + 1 >= data.len() {
                        break;
                    }
                    let v = u16::from_le_bytes([data[i], data[i + 1]]);
                    let a = ((v >> 12) & 0xF) as u8;
                    let r = ((v >> 8) & 0xF) as u8;
                    let g = ((v >> 4) & 0xF) as u8;
                    let b = (v & 0xF) as u8;
                    let o = (y * width as usize + x) * 4;
                    out[o] = b * 17;
                    out[o + 1] = g * 17;
                    out[o + 2] = r * 17;
                    out[o + 3] = a * 17;
                }
            }
            (out, width * 4)
        }
        A8 | L8 | A8L8 => {
            let in_bpp = match format {
                A8 | L8 => 1,
                _ => 2,
            };
            let in_stride = row_pitch as usize;
            let mut out = vec![0u8; (width as usize) * 4 * (height as usize)];
            for y in 0..height as usize {
                for x in 0..width as usize {
                    let i = y * in_stride + x * in_bpp;
                    if i + in_bpp > data.len() {
                        break;
                    }
                    let o = (y * width as usize + x) * 4;
                    match format {
                        A8 => {
                            let a = data[i];
                            out[o..o + 4].copy_from_slice(&[0xFF, 0xFF, 0xFF, a]);
                        }
                        L8 => {
                            let l = data[i];
                            out[o..o + 4].copy_from_slice(&[l, l, l, 0xFF]);
                        }
                        _ => {
                            let l = data[i];
                            let a = data[i + 1];
                            out[o..o + 4].copy_from_slice(&[l, l, l, a]);
                        }
                    }
                }
            }
            (out, width * 4)
        }
        Dxt1 | Dxt3 | Dxt5 => decode_dxt(format, data, row_pitch, width, height),
        P8 => {
            // Índice → cor da paleta (`PALETTEENTRY`: R|G<<8|B<<16|flags<<24
            // em u32 LE); sem paleta ainda, cinza pelo índice (a troca de
            // paleta reconverte via dados retidos — ver `set_palette`).
            let in_stride = row_pitch as usize;
            let mut out = vec![0u8; (width as usize) * 4 * (height as usize)];
            for y in 0..height as usize {
                for x in 0..width as usize {
                    let i = y * in_stride + x;
                    if i >= data.len() {
                        break;
                    }
                    let idx = data[i];
                    let (r, g, b) = match palette {
                        Some(pal) => {
                            let e = pal[idx as usize];
                            (
                                (e & 0xFF) as u8,
                                ((e >> 8) & 0xFF) as u8,
                                ((e >> 16) & 0xFF) as u8,
                            )
                        }
                        None => (idx, idx, idx),
                    };
                    let o = (y * width as usize + x) * 4;
                    out[o] = b;
                    out[o + 1] = g;
                    out[o + 2] = r;
                    out[o + 3] = 0xFF;
                }
            }
            (out, width * 4)
        }
        _ => (data.to_vec(), row_pitch),
    }
}

/// Decodifica um bloco BC1/BC2/BC3 (DXT1/3/5) 4×4 para RGBA8
/// (canais expandidos dos endpoints RGB565 nos campos, depois *255/31
/// etc. — aritmética inteira nos campos, como nos decodificadores de
/// referência). Devolve `(pixels BGRA8, pitch = width*4)`.
fn decode_dxt(
    format: TextureFormat,
    data: &[u8],
    row_pitch: u32,
    width: u32,
    height: u32,
) -> (Vec<u8>, u32) {
    let (w, h) = (width as usize, height as usize);
    let mut out = vec![0u8; w * 4 * h];
    if w == 0 || h == 0 {
        return (out, width * 4);
    }
    let block_bytes: usize = match format {
        TextureFormat::Dxt1 => 8,
        _ => 16,
    };
    let blocks_x = w.div_ceil(4);
    let exp5 = |v: u32| ((v << 3) | (v >> 2)) as u8;
    let exp6 = |v: u32| ((v << 2) | (v >> 4)) as u8;
    let expand = |c: u16| -> [u8; 3] {
        let c = c as u32;
        [exp5((c >> 11) & 31), exp6((c >> 5) & 63), exp5(c & 31)]
    };
    for by in 0..h.div_ceil(4) {
        for bx in 0..blocks_x {
            let base = by * row_pitch as usize + bx * block_bytes;
            if base + block_bytes > data.len() {
                continue;
            }
            let blk = &data[base..base + block_bytes];
            // Paleta de cores (RGB) e seus alphas por índice 0..4.
            let mut alphas = [255u8; 4];
            let color_off;
            if format == TextureFormat::Dxt3 {
                for i in 0..16 {
                    let byte = blk[i / 2];
                    let nib = if i % 2 == 0 { byte & 0xF } else { byte >> 4 };
                    alphas[i % 4] = 0; // preenchido abaixo por índice de texel
                    let _ = nib;
                }
                // DXT3: alpha explícito por texel (tratado na escrita).
                color_off = 8;
            } else if format == TextureFormat::Dxt5 {
                color_off = 8;
            } else {
                color_off = 0;
            }
            let (c0, c1) = (
                u16::from_le_bytes([blk[color_off], blk[color_off + 1]]),
                u16::from_le_bytes([blk[color_off + 2], blk[color_off + 3]]),
            );
            let indices = u32::from_le_bytes([
                blk[color_off + 4],
                blk[color_off + 5],
                blk[color_off + 6],
                blk[color_off + 7],
            ]);
            let rgb0 = expand(c0);
            let rgb1 = expand(c1);
            let mut palette = [rgb0, rgb1, [0; 3], [0; 3]];
            if c0 > c1 || format != TextureFormat::Dxt1 {
                for ch in 0..3 {
                    palette[2][ch] = ((2 * rgb0[ch] as u32 + rgb1[ch] as u32) / 3) as u8;
                    palette[3][ch] = ((rgb0[ch] as u32 + 2 * rgb1[ch] as u32) / 3) as u8;
                }
            } else {
                for ch in 0..3 {
                    palette[2][ch] = ((rgb0[ch] as u32 + rgb1[ch] as u32) / 2) as u8;
                }
                alphas[3] = 0;
            }
            // Alphas completos do DXT5 (8 entradas).
            let mut alpha8 = [255u8; 8];
            if format == TextureFormat::Dxt5 {
                let a0 = blk[0] as u32;
                let a1 = blk[1] as u32;
                alpha8 = if a0 > a1 {
                    [
                        a0 as u8,
                        ((6 * a0 + a1) / 7) as u8,
                        ((5 * a0 + 2 * a1) / 7) as u8,
                        ((4 * a0 + 3 * a1) / 7) as u8,
                        ((3 * a0 + 4 * a1) / 7) as u8,
                        ((2 * a0 + 5 * a1) / 7) as u8,
                        ((a0 + 6 * a1) / 7) as u8,
                        a1 as u8,
                    ]
                } else {
                    [
                        a0 as u8,
                        ((4 * a0 + a1) / 5) as u8,
                        ((3 * a0 + 2 * a1) / 5) as u8,
                        ((2 * a0 + 3 * a1) / 5) as u8,
                        ((a0 + 4 * a1) / 5) as u8,
                        a1 as u8,
                        0,
                        255,
                    ]
                };
            }
            for ty in 0..4usize {
                for tx in 0..4usize {
                    let px = bx * 4 + tx;
                    let py = by * 4 + ty;
                    if px >= w || py >= h {
                        continue;
                    }
                    let texel = ty * 4 + tx;
                    let ci = ((indices >> (2 * texel)) & 3) as usize;
                    let [r, g, b] = palette[ci];
                    let a = match format {
                        TextureFormat::Dxt3 => {
                            let byte = blk[texel / 2];
                            let nib = if texel % 2 == 0 {
                                byte & 0xF
                            } else {
                                byte >> 4
                            };
                            nib * 17
                        }
                        TextureFormat::Dxt5 => {
                            let bits = u64::from_le_bytes([
                                blk[2], blk[3], blk[4], blk[5], blk[6], blk[7], 0, 0,
                            ]);
                            alpha8[((bits >> (3 * texel)) & 7) as usize]
                        }
                        _ => alphas[ci],
                    };
                    let o = (py * w + px) * 4;
                    out[o] = b;
                    out[o + 1] = g;
                    out[o + 2] = r;
                    out[o + 3] = a;
                }
            }
        }
    }
    (out, width * 4)
}

/// Cria um módulo de shader a partir de palavras SPIR-V.
fn create_shader_module(device: &ash::Device, words: &[u32]) -> EmuResult<vk::ShaderModule> {
    let ci = vk::ShaderModuleCreateInfo::default().code(words);
    // SAFETY: `words` é SPIR-V válido (verificado por `validate_module`).
    unsafe { device.create_shader_module(&ci, None) }
        .map_err(|e| EmuError::Gpu(format!("create_shader_module: {e}")))
}

impl GpuBackend for VulkanGpu {
    fn init(&mut self) -> EmuResult<String> {
        Ok(self.device_name.clone())
    }

    fn create_texture(&mut self, desc: TextureDesc) -> EmuResult<GpuResource> {
        // As imagens têm 1 nível de mip (só o nível 0 é enviado; ver
        // `update_texture`): o sampler usa `maxLod = 0`, então a amostragem
        // nunca lê outro nível.
        // Tipo da imagem: `faces == 6` → cubemap (imagem 2D com
        // `VK_IMAGE_CREATE_CUBE_COMPATIBLE_BIT` e 6 layers, uma por
        // face, na ordem `D3DCUBEMAP_FACE_*`); `depth > 1` → imagem 3D
        // real (`VK_IMAGE_TYPE_3D`); senão 2D. `faces` fora de {1, 6}
        // cai para 2D (o HLE só passa 1 ou 6).
        let kind = if desc.faces == 6 {
            TextureKind::Cube
        } else if desc.depth > 1 {
            TextureKind::Volume
        } else {
            TextureKind::TwoD
        };
        if std::env::var_os("EMU_TEXLOG").is_some() {
            eprintln!(
                "[texlog] fmt={:?} {}x{} levels={} faces={} depth={}",
                desc.format,
                desc.extent.width,
                desc.extent.height,
                desc.levels,
                desc.faces,
                desc.depth
            );
        }
        // DXT→ASTC só em 2D/cubo: bloco ASTC 2D não é válido em imagem 3D.
        let (vk_format, _) = texture_vk_format_astc(
            desc.format,
            self.bc_use_astc() && kind != TextureKind::Volume,
        );
        let vk_format = match vk_format {
            Some(f) => f,
            None => {
                let name = format!("{:?}", desc.format);
                if self.unsupported_tex_logged.insert(name.clone()) {
                    eprintln!(
                        "[vulkan] formato de textura sem equivalente Vulkan: {name} — placeholder branco"
                    );
                }
                vk::Format::B8G8R8A8_UNORM
            }
        };
        let extent = vk::Extent3D {
            width: desc.extent.width.max(1),
            height: desc.extent.height.max(1),
            depth: match kind {
                TextureKind::Volume => desc.depth.max(1),
                _ => 1,
            },
        };
        let (view_type, layer_count) = match kind {
            TextureKind::Cube => (vk::ImageViewType::CUBE, 6),
            TextureKind::Volume => (vk::ImageViewType::TYPE_3D, 1),
            TextureKind::TwoD => (vk::ImageViewType::TYPE_2D, 1),
        };
        // Níveis mip da imagem: o pedido do desc (clampado pelo tamanho);
        // pedido=1 (só nível 0, o caso dos jogos desta suíte) vira cadeia
        // completa GERADA na CPU no primeiro upload (ver `update_texture`)
        // — amostrar nível 0 cru em minificação é o sparkle/aliasing que
        // o PS2 não tem (lá a cadeia vem do asset). Custo: +33% de memória
        // de textura e um downsample por textura estática.
        let max_levels = {
            let m = extent.width.max(extent.height).max(1);
            32 - m.leading_zeros()
        };
        let rt_desc = desc.usage == emu_api::gpu::TextureUsage::RenderTarget;
        // Render target: 1 nível só — renderizar escreve o nível 0 e
        // mips velhos (upload/geração CPU) seriam amostrados na
        // minificação (sampler maxLod=15), borrando o shadow map com
        // conteúdo anterior ao passe.
        let levels = if rt_desc {
            1
        } else if desc.levels <= 1 {
            max_levels.max(1)
        } else {
            desc.levels.clamp(1, max_levels.max(1))
        };
        // COLOR_ATTACHMENT em toda textura 2D cujo formato suporta:
        // qualquer superfície de textura pode virar alvo via
        // SetRenderTarget (o D3D8 exige D3DUSAGE_RENDERTARGET na
        // criação, mas jogos nem sempre declaram — e o custo é só o
        // bit de usage). Formatos comprimidos (DXT/ASTC) não suportam.
        let rt_capable = kind == TextureKind::TwoD
            && unsafe {
                self.instance
                    .get_physical_device_format_properties(self.physical, vk_format)
            }
            .optimal_tiling_features
            .contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT);
        let usage = vk::ImageUsageFlags::SAMPLED
            | vk::ImageUsageFlags::TRANSFER_DST
            | if rt_capable {
                vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC
            } else {
                vk::ImageUsageFlags::empty()
            };
        let mut ci = vk::ImageCreateInfo::default()
            .image_type(match kind {
                TextureKind::Volume => vk::ImageType::TYPE_3D,
                _ => vk::ImageType::TYPE_2D,
            })
            .format(vk_format)
            .extent(extent)
            .mip_levels(levels)
            .array_layers(layer_count)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        if kind == TextureKind::Cube {
            ci = ci.flags(vk::ImageCreateFlags::CUBE_COMPATIBLE);
        }
        // SAFETY: ci válido.
        let image = unsafe { self.device.create_image(&ci, None) }
            .map_err(|e| EmuError::Gpu(format!("create_image (textura): {e}")))?;
        // SAFETY: image válida.
        let req = unsafe { self.device.get_image_memory_requirements(image) };
        // Prefere DEVICE_LOCAL; cai para HOST_VISIBLE se o device não tiver.
        let mem_type = find_memory_type(
            &self.instance,
            self.physical,
            req.memory_type_bits,
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        )
        .or_else(|_| {
            find_memory_type(
                &self.instance,
                self.physical,
                req.memory_type_bits,
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
            )
        })?;
        let alloc = vk::MemoryAllocateInfo::default()
            .allocation_size(req.size)
            .memory_type_index(mem_type);
        // SAFETY: alloc válido.
        let memory = unsafe { self.device.allocate_memory(&alloc, None) }
            .map_err(|e| EmuError::Gpu(format!("allocate_memory (textura): {e}")))?;
        // SAFETY: image e memory válidos.
        unsafe { self.device.bind_image_memory(image, memory, 0) }
            .map_err(|e| EmuError::Gpu(format!("bind_image_memory (textura): {e}")))?;
        let view = match create_image_view_typed(
            &self.device,
            image,
            vk_format,
            vk::ImageAspectFlags::COLOR,
            view_type,
            layer_count,
            levels,
        ) {
            Ok(v) => v,
            Err(e) => {
                // Sem leak: imagem/memória já alocadas morrem aqui.
                unsafe {
                    self.device.destroy_image(image, None);
                    self.device.free_memory(memory, None);
                }
                return Err(e);
            }
        };
        let (descriptor_set, descriptor_pool) =
            match self.texture_descriptor_set(view, SAMPLER_STATE_DEFAULT) {
                Ok(x) => x,
                Err(e) => {
                    // Sem leak (o vazamento original: pool cheio propagava Err
                    // com imagem+memória+view vivas para sempre).
                    unsafe {
                        self.device.destroy_image_view(view, None);
                        self.device.destroy_image(image, None);
                        self.device.free_memory(memory, None);
                    }
                    return Err(e);
                }
            };
        // Limpa a imagem para branco opaco e deixa em
        // `SHADER_READ_ONLY_OPTIMAL`: draws antes de qualquer upload
        // amostram branco (o visual difuso de antes é preservado).
        let range = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .base_mip_level(0)
            .level_count(levels)
            .base_array_layer(0)
            .layer_count(layer_count);
        let clear_res = self.record_one_time(|device, cmd| {
            // SAFETY: objetos válidos; o comando é one-time e esperado.
            unsafe {
                let to_dst = vk::ImageMemoryBarrier::default()
                    .old_layout(vk::ImageLayout::UNDEFINED)
                    .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(image)
                    .subresource_range(range)
                    .src_access_mask(vk::AccessFlags::empty())
                    .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE);
                device.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::TOP_OF_PIPE,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[to_dst],
                );
                // Formato comprimido (ASTC) não tem COLOR_ATTACHMENT de
                // forma confiável e `cmdClearColorImage` aborta em drivers
                // móveis (Turnip: assert em tu6_format_color). Sem o clear
                // branco, draws antes do 1º upload amostram conteúdo
                // indefinido — aceitável: textura DXT só é desenhada
                // depois do upload do jogo.
                if vk_format != vk::Format::ASTC_4X4_UNORM_BLOCK {
                    let clear = vk::ClearColorValue {
                        float32: [1.0, 1.0, 1.0, 1.0],
                    };
                    device.cmd_clear_color_image(
                        cmd,
                        image,
                        vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                        &clear,
                        &[range],
                    );
                }
                let to_read = vk::ImageMemoryBarrier::default()
                    .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                    .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(image)
                    .subresource_range(range)
                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ);
                device.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[to_read],
                );
            }
            Ok(())
        });
        if let Err(e) = clear_res {
            // Sem leak também aqui: libera o set e destrói imagem/view/mem.
            unsafe {
                let _ = self
                    .device
                    .free_descriptor_sets(descriptor_pool, &[descriptor_set]);
                self.device.destroy_image_view(view, None);
                self.device.destroy_image(image, None);
                self.device.free_memory(memory, None);
            }
            return Err(e);
        }
        let r = GpuResource(self.next_id);
        self.next_id += 1;
        self.textures.insert(
            r,
            VkTexture {
                image,
                memory,
                view,
                descriptor_set,
                descriptor_pool,
                descriptor_variants: HashMap::new(),
                format: desc.format,
                vk_format,
                extent: desc.extent,
                layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                kind,
                depth: match kind {
                    TextureKind::Volume => desc.depth.max(1),
                    _ => 1,
                },
                levels,
                host_p8: std::collections::HashMap::new(),
                desc_levels: desc.levels,
                mip_generated: false,
                rt_capable,
                rt_desc,
                rt_rendered: false,
                rt_view: None,
                rt_framebuffer: None,
                rt_depth_image: None,
                rt_depth_memory: None,
                rt_depth_view: None,
            },
        );
        Ok(r)
    }

    fn create_buffer(&mut self, desc: BufferDesc) -> EmuResult<GpuResource> {
        // Memória host-visible + coerente: `UpdateBuffer` copia direto
        // (llvmpipe e GPUs reais aceitam vertex buffer host-visible).
        let usage = match desc.usage {
            BufferUsage::Vertex => vk::BufferUsageFlags::VERTEX_BUFFER,
            BufferUsage::Index => vk::BufferUsageFlags::INDEX_BUFFER,
            BufferUsage::Constant => vk::BufferUsageFlags::UNIFORM_BUFFER,
        } | vk::BufferUsageFlags::TRANSFER_DST;
        let size = desc.size.max(1);
        let (buffer, memory) =
            create_host_buffer(&self.instance, &self.device, self.physical, size, usage)?;
        let r = GpuResource(self.next_id);
        self.next_id += 1;
        // Mapping persistente p/ Vertex/Index (snapshot/scan leem sem
        // map/unmap por chamada; Constant segue no caminho atual).
        let mapped_base = if matches!(desc.usage, BufferUsage::Vertex | BufferUsage::Index) {
            // SAFETY: memória host-visible recém-alocada, ainda sem uso.
            unsafe {
                self.device
                    .map_memory(memory, 0, size, vk::MemoryMapFlags::empty())
            }
            .map(|p| p as usize)
            .unwrap_or(0)
        } else {
            0
        };
        self.buffers.insert(
            r,
            VkBuffer {
                buffer,
                memory,
                size,
                mapped_base,
            },
        );
        Ok(r)
    }

    fn create_pipeline(&mut self, _key: &PipelineKey) -> EmuResult<GpuPipeline> {
        let p = GpuPipeline(self.next_id);
        self.next_id += 1;
        Ok(p)
    }

    fn submit(&mut self, cmd: GpuCommand) -> EmuResult<()> {
        match cmd {
            GpuCommand::Clear {
                color,
                depth,
                stencil,
                rect,
            } => {
                // Clear parcial (retângulo menor que o alvo — no D3D8
                // o `Clear` sem retângulos limpa só o viewport): fecha
                // o segmento corrente e o clear vira `clear_rects` do
                // próximo, executado sobre o conteúdo preservado. É o
                // passe de sombra do Madagascar: limpa branco em
                // 512×512 sobre o back buffer sem apagar o céu.
                let (tw, th) = match self.cur_target {
                    Some(res) => self
                        .textures
                        .get(&res)
                        .map(|t| (t.extent.width as i32, t.extent.height as i32))
                        .unwrap_or((self.rt_extent.width as i32, self.rt_extent.height as i32)),
                    None => (self.rt_extent.width as i32, self.rt_extent.height as i32),
                };
                let partial = rect.filter(|&(l, t, r, b)| {
                    !(l <= 0 && t <= 0 && r >= tw && b >= th)
                });
                if let Some(rect) = partial {
                    let seg = self.close_current_segment();
                    self.pending_passes.push(FrameOp::Pass(seg));
                    self.cur_clear_rects.push((rect, color, depth, stencil));
                    return Ok(());
                }
                // Um Clear de COR do alvo inteiro apaga o alvo: draws
                // pendentes de antes dele seriam apagados pelo clear.
                // Um Clear só de depth/stencil NÃO apaga a cor: os
                // draws pendentes ficam, e o valor de depth/stencil
                // vale para o próximo render pass (o backend é
                // diferido — os draws só executam no `Present`).
                if let Some(color) = color {
                    if !self.pending_draws.is_empty() {
                        self.pending_draws.clear();
                    }
                    self.cur_clear_rects.clear();
                    self.clear_pending = Some(color);
                }
                if let Some(d) = depth {
                    self.depth_clear_pending = Some(d);
                }
                if let Some(s) = stencil {
                    self.stencil_clear_pending = Some(s);
                }
                Ok(())
            }
            GpuCommand::CopyRects { src, dst, rects } => {
                // Na ordem do frame: fecha o segmento corrente (os
                // draws da fonte executam antes da cópia).
                let seg = self.close_current_segment();
                self.pending_passes.push(FrameOp::Pass(seg));
                self.pending_passes.push(FrameOp::Copy { src, dst, rects });
                Ok(())
            }
            GpuCommand::SetViewport(vp) => {
                self.viewport = Some(vp);
                Ok(())
            }
            GpuCommand::UpdateBuffer {
                buffer,
                offset,
                data,
            } => self.update_buffer(buffer, offset, &data),
            GpuCommand::UpdateTexture {
                texture,
                mip,
                offset,
                extent,
                data,
                row_pitch,
                layer,
                offset_z,
                extent_depth,
            } => self.update_texture(
                texture,
                mip,
                offset,
                extent,
                &data,
                row_pitch,
                layer,
                offset_z,
                extent_depth,
            ),
            GpuCommand::SetBlend { enable, src, dst } => {
                self.blend = (enable, src, dst);
                Ok(())
            }
            GpuCommand::BlitToRenderTarget {
                data,
                row_pitch,
                extent,
                dst_rect,
            } => {
                // Blit diferido para o render target corrente: vira um quad
                // texturizado em `pending_draws` (FVF 0x104, blend off —
                // cópia opaca), na ordem do frame (depois do Clear, antes
                // dos draws que vierem depois dele). A textura temporária
                // vem do anel `blit_textures` (o upload não pode
                // sobrescrever a textura de um blit ainda pendente).
                // O retângulo de destino é recortado para o extent do RT;
                // fora dele não há o que pintar.
                let (rt_w, rt_h) = match self.cur_target {
                    Some(res) => self
                        .textures
                        .get(&res)
                        .map(|t| (t.extent.width, t.extent.height))
                        .unwrap_or((self.rt_extent.width, self.rt_extent.height)),
                    None => (self.rt_extent.width, self.rt_extent.height),
                };
                let (dl, dt, dr, db) = dst_rect;
                let (dl, dt) = (dl.min(rt_w), dt.min(rt_h));
                let (dr, db) = (dr.min(rt_w).max(dl), db.min(rt_h).max(dt));
                if dr <= dl || db <= dt || extent.width == 0 || extent.height == 0 {
                    return Ok(());
                }
                let w = extent.width;
                let h = extent.height;
                let slot = self.blit_next;
                self.blit_next = (slot + 1) % self.blit_textures.len();
                let tex = match self.blit_textures[slot] {
                    (Some(t), tw, th) if tw == w && th == h => t,
                    _ => {
                        let t = self.create_texture(TextureDesc {
                            format: TextureFormat::A8R8G8B8,
                            extent: Extent2D {
                                width: w,
                                height: h,
                            },
                            levels: 1,
                            usage: emu_api::gpu::TextureUsage::Sampled,
                            faces: 1,
                            depth: 1,
                        })?;
                        self.blit_textures[slot] = (Some(t), w, h);
                        t
                    }
                };
                self.update_texture(
                    tex,
                    0,
                    (0, 0),
                    Extent2D {
                        width: w,
                        height: h,
                    },
                    &data,
                    row_pitch,
                    0,
                    0,
                    1,
                )?;
                // Quad triangle strip na ordem dos tiles do jogo
                // (v0 = inferior-esquerdo, v1 = superior-esquerdo,
                // v2 = inferior-direito, v3 = superior-direito; v=0 no
                // topo, v=1 embaixo). FVF 0x104 (XYZRHW+TEX1, stride 24).
                // A UV segue o recorte: se o destino foi cortado pelo RT,
                // só a parte visível da origem é amostrada.
                let (dl0, dt0, dr0, db0) = dst_rect;
                let (x0, y0, x1, y1) = (dl as f32, dt as f32, dr as f32, db as f32);
                let (u0, u1) = (
                    (dl - dl0) as f32 / (dr0 - dl0).max(1) as f32,
                    (dr - dl0) as f32 / (dr0 - dl0).max(1) as f32,
                );
                let (v0, v1) = (
                    (dt - dt0) as f32 / (db0 - dt0).max(1) as f32,
                    (db - dt0) as f32 / (db0 - dt0).max(1) as f32,
                );
                let mut verts = Vec::with_capacity(4 * 6 * 4);
                for (x, y, u, v) in [
                    (x0, y1, u0, v1),
                    (x0, y0, u0, v0),
                    (x1, y1, u1, v1),
                    (x1, y0, u1, v0),
                ] {
                    verts.extend_from_slice(&x.to_le_bytes());
                    verts.extend_from_slice(&y.to_le_bytes());
                    verts.extend_from_slice(&0.0f32.to_le_bytes());
                    verts.extend_from_slice(&1.0f32.to_le_bytes());
                    verts.extend_from_slice(&u.to_le_bytes());
                    verts.extend_from_slice(&v.to_le_bytes());
                }
                self.pending_draws.push(PendingDraw {
                    vb: GpuResource(0),
                    vb_snapshot: Some(std::rc::Rc::new(verts)),
                    vb_range: (0, 4 * 6 * 4),
                    ib: None,
                    texture: Some(tex),
                    blend: (false, Blend::One, Blend::Zero),
                    vertex_count: 4,
                    first_vertex: 0,
                    first_index: 0,
                    vertex_offset: 0,
                    index_format: 0,
                    transform: None,
                    world_view: None,
                    texcoord_index: 0,
                    local_viewer: true,
                    sampler_state: SAMPLER_STATE_DEFAULT,
                    depth_state: DEPTH_STATE_DEFAULT,
                    stage0_state: STAGE0_STATE_DEFAULT,
                    alpha_test_state: 0,
                    texture_factor: 0xffff_ffff,
                    texture_transform: None,
                    viewport: None,
                    primitive: Primitive::TriangleStrip,
                    fvf: FVF_XYZRHW_TEX1,
                    stride: 24,
                });
                Ok(())
            }
            GpuCommand::Draw {
                vertex_buffer,
                index_buffer,
                texture,
                vertex_count,
                first_vertex,
                first_index,
                vertex_offset,
                index_format,
                primitive,
                fvf,
                stride,
                transform,
                world_view,
                texcoord_index,
                local_viewer,
                sampler_state,
                depth_state,
                stage0_state,
                alpha_test_state,
                texture_factor,
                texture_transform,
                viewport,
            } => {
                // Só os FVFs 0x144 (XYZRHW+DIFFUSE+TEX1), 0x102
                // (XYZ+TEX1), 0x142 (XYZ+DIFFUSE+TEX1), 0x152
                // (XYZ+NORMAL+DIFFUSE+TEX1), 0x112 (XYZ+NORMAL+TEX1)
                // e 0x104 (XYZRHW+TEX1 — o vídeo do Bob Esponja),
                // expandidos para o layout 0x144 em
                // `prepara_vertices`, têm pipeline; outros FVFs são
                // ignorados com contador (não pintam nada). A comparação
                // usa o FVF base (`fvf & 0xFFFF`) — as variantes com
                // `D3DFVF_TEXCOORDSIZE*` (ex.: 0x10102, TEXCOORDSIZE3)
                // têm o mesmo layout de vértice e o mesmo pipeline; só
                // o nº de componentes da UV muda (ver
                // `fvf_texcoord_layout`).
                let fvf_base = fvf & 0xFFFF;
                if fvf_base != FVF_XYZRHW_DIFFUSE_TEX1
                    && fvf_base != FVF_XYZ_TEX1
                    && fvf_base != FVF_XYZ_DIFFUSE_TEX1
                    && fvf_base != FVF_XYZ_NORMAL_DIFFUSE_TEX1
                    && fvf_base != FVF_XYZ_NORMAL_TEX1
                    && fvf_base != FVF_XYZRHW_TEX1
                {
                    self.draws_skipped_fvf += 1;
                    if self.skipped_fvf_logged.insert(fvf) {
                        eprintln!(
                            "[vulkan] draw ignorado: FVF {fvf:#06x} sem pipeline (só 0x144/0x102/0x142/0x152/0x112/0x104)"
                        );
                    }
                    return Ok(());
                }
                if vertex_count == 0 {
                    return Ok(());
                }
                // A textura pode ter sido destruída depois do Draw — o
                // frame cai para o pipeline difuso (ver
                // `record_and_submit_frame`).
                // Snapshot do VB no momento do Draw: o jogo pode
                // sobrescrever o VB (dinâmico) entre este Draw e o
                // Present; o `prepara_vertices` roda só no Present, então
                // sem o snapshot ele leria o conteúdo já sobrescrito.
                // O `UpdateBuffer` do `Unlock` já foi aplicado (o submit
                // é síncrono e ordenado), então o VB tem o conteúdo
                // deste Draw agora.
                // Só o intervalo de vértices deste draw é preparado no
                // Present (o VB inteiro era transformado a cada draw) — e o
                // snapshot copia só esse intervalo, não o VB inteiro.
                let vb_size = self
                    .buffers
                    .get(&vertex_buffer)
                    .map(|vb| vb.size as usize)
                    .unwrap_or(0);
                let prof_range_t0 = if self.prof {
                    Some(std::time::Instant::now())
                } else {
                    None
                };
                let (range0, first_vertex, vertex_offset) = self.draw_vb_range(
                    vb_size,
                    index_buffer,
                    vertex_count,
                    first_vertex,
                    first_index,
                    vertex_offset,
                    index_format,
                    stride,
                );
                if let Some(t) = prof_range_t0 {
                    self.prof_range_ns += t.elapsed().as_nanos() as u64;
                }
                let prof_t0 = if self.prof {
                    Some(std::time::Instant::now())
                } else {
                    None
                };
                let snapped = self.vb_snapshot_range(vertex_buffer, range0.0, range0.1);
                if let Some(t) = prof_t0 {
                    self.prof_snapshot_ns += t.elapsed().as_nanos() as u64;
                }
                let (vb_snapshot, vb_range) = match snapped {
                    Some(rc) => {
                        let l = rc.len();
                        (Some(rc), (0, l))
                    }
                    None => (None, range0),
                };
                self.pending_draws.push(PendingDraw {
                    vb: vertex_buffer,
                    vb_snapshot,
                    vb_range,
                    ib: index_buffer,
                    texture,
                    blend: self.blend,
                    vertex_count,
                    first_vertex,
                    first_index,
                    vertex_offset,
                    index_format,
                    primitive,
                    fvf,
                    stride,
                    transform,
                    world_view,
                    texcoord_index,
                    local_viewer,
                    sampler_state,
                    depth_state,
                    stage0_state,
                    alpha_test_state,
                    texture_factor,
                    texture_transform,
                    viewport,
                });
                Ok(())
            }
            GpuCommand::Present => {
                self.fps_tick();
                // Executa todos os segmentos do frame em ordem (cada
                // alvo com seu Clear/draws isolados).
                let segments = self.take_segments();
                if self.has_surface {
                    self.present_surface(segments)?;
                } else {
                    self.execute_segments(segments, true, false)?;
                }
                Ok(())
            }
            GpuCommand::SetRenderTarget(target) => {
                // Troca de alvo fecha o segmento corrente: Clear/draws
                // do alvo anterior ficam preservados p/ executar antes
                // dos do novo alvo (ordem do frame).
                if target != self.cur_target {
                    let seg = self.close_current_segment();
                    self.pending_passes.push(FrameOp::Pass(seg));
                    self.cur_target = target;
                }
                Ok(())
            }
            GpuCommand::Sync | GpuCommand::SetPipeline(_) => Ok(()),
        }
    }

    fn present_status(&self) -> Option<String> {
        if !self.has_surface {
            return None;
        }
        Some(format!(
            "present ok={} recreated={} suboptimal={} recreate_us_avg={} acquire_err={} blit_err={} submit_err={} present_err={} xform={}->{} first={} last={}",
            self.present_ok,
            self.present_recreated,
            self.present_suboptimal,
            if self.present_recreated > 0 {
                self.present_recreate_ns / self.present_recreated / 1000
            } else {
                0
            },
            self.present_err_acquire,
            self.present_err_blit,
            self.present_err_submit,
            self.present_err_present,
            transform_name(self.surface_transform),
            transform_name(self.pre_transform),
            self.present_first_err,
            self.present_last_err
        ))
    }

    fn flush(&mut self) -> EmuResult<()> {
        // SAFETY: device válido.
        unsafe { self.device.device_wait_idle() }
            .map_err(|e| EmuError::Gpu(format!("device_wait_idle: {e}")))?;
        self.frame_pending = false;
        self.frame_pending_slot = [false, false];
        // Device idle: recolhe staging aposentado e slots do anel já.
        self.wait_pending()?;
        Ok(())
    }

    fn resize(&mut self, extent: Extent2D) -> EmuResult<()> {
        if extent == self.rt_extent {
            return Ok(());
        }
        // Extent degenerado (0 em alguma dimensão — janela minimizada ou
        // evento de resize com dados ruins): não há alvo válido a criar;
        // ignora e mantém o alvo atual. Sem isto, um resize 2097153x0
        // (bug de parse do XConfigureEvent, já corrigido) criava uma
        // imagem de altura 0 e derrubava o processo.
        if extent.width == 0 || extent.height == 0 {
            eprintln!(
                "[vulkan] resize ignorado: extent degenerado {}x{}",
                extent.width, extent.height
            );
            return Ok(());
        }
        // O alvo de render (rt_image/rt_view/rt_buffer) nasce com o
        // tamanho do init (display default 1024x768). Sem recriá-lo, um
        // back buffer maior (Antz Video=6, 1280x1024) renderiza num alvo
        // 1024x768: o jogo posiciona para 1280 (logo 640px vira 62% da
        // largura e invade o texto) e o readback/screenshot interpreta
        // as linhas 1024 com pitch 1280 (logo repetido 5x, copyright
        // "sumido" — os dados acabam na linha 614). Recria o alvo inteiro
        // no novo tamanho; o framebuffer é recriado sob demanda (ver
        // `framebuffer()`), e VS/pipelines são independentes do extent
        // (o VS é só load/store; a escala tela→NDC usa o extent corrente
        // em `prepara_vertices`).
        // SAFETY: device válido; espera o trabalho anterior terminar
        // antes de destruir recursos (nada em voo).
        unsafe { self.device.device_wait_idle() }
            .map_err(|e| EmuError::Gpu(format!("device_wait_idle: {e}")))?;
        self.frame_pending = false;
        // SAFETY: recursos válidos; device idle, nada em uso. O
        // framebuffer vai primeiro (referencia a view antiga).
        unsafe {
            if let Some(fb) = self.framebuffer.take() {
                self.device.destroy_framebuffer(fb, None);
            }
            self.device.destroy_image_view(self.rt_view, None);
            self.device.destroy_image(self.rt_image, None);
            self.device.free_memory(self.rt_memory, None);
            self.device.destroy_buffer(self.rt_buffer, None);
            self.device.free_memory(self.rt_buffer_memory, None);
        }
        // Mesmo cálculo do init: LINEAR se o formato aceita como attachment.
        let fmt_props = unsafe {
            self.instance
                .get_physical_device_format_properties(self.physical, vk::Format::B8G8R8A8_UNORM)
        };
        let rt_tiling = if fmt_props
            .linear_tiling_features
            .contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT)
        {
            vk::ImageTiling::LINEAR
        } else {
            vk::ImageTiling::OPTIMAL
        };
        let (rt_image, rt_memory) = create_rt_image(
            &self.instance,
            &self.device,
            self.physical,
            vk::Format::B8G8R8A8_UNORM,
            extent,
            rt_tiling,
        )?;
        let rt_view = create_image_view(
            &self.device,
            rt_image,
            vk::Format::B8G8R8A8_UNORM,
            vk::ImageAspectFlags::COLOR,
        )?;
        let rt_row_pitch = extent.width as vk::DeviceSize * 4;
        let buf_size = rt_row_pitch * extent.height as vk::DeviceSize;
        let (rt_buffer, rt_buffer_memory) = create_host_buffer(
            &self.instance,
            &self.device,
            self.physical,
            buf_size,
            vk::BufferUsageFlags::TRANSFER_DST,
        )?;
        self.rt_image = rt_image;
        self.rt_memory = rt_memory;
        self.rt_view = rt_view;
        self.rt_buffer = rt_buffer;
        self.rt_buffer_memory = rt_buffer_memory;
        self.rt_row_pitch = rt_row_pitch;
        self.rt_extent = extent;
        self.rt_layout = vk::ImageLayout::UNDEFINED;
        self.fb_extent = None;
        Ok(())
    }

    fn readback(&mut self) -> EmuResult<Vec<u8>> {
        if !self.pending_draws.is_empty()
            || !self.pending_passes.is_empty()
            || self.clear_pending.is_some()
            || self.depth_clear_pending.is_some()
        {
            // Frame em voo (draws depois do último Present, como no fim
            // de um run por orçamento): executa os segmentos pendentes
            // sobre o último frame apresentado (LOAD quando o jogo não
            // limpou; o Clear do jogo, se houve, vale). O Present
            // seguinte preserva via `main_flushed`.
            let segments = self.take_segments();
            self.execute_segments(segments, false, false)?;
        } else {
            // Garante que o trabalho anterior terminou antes de copiar.
            // NÃO re-submete `self.cmd` aqui: ele pode conter comandos
            // obsoletos de um upload de textura (o staging buffer já foi
            // destruído — re-submeter é use-after-free e segfault; medido
            // no run de 2B, que caía dentro de `readback`). O `flush()` do
            // emu-cli já espera o device; isto é só uma garantia extra.
            // SAFETY: device válido.
            unsafe { self.device.device_wait_idle() }
                .map_err(|e| EmuError::Gpu(format!("device_wait_idle: {e}")))?;
            self.frame_pending = false;
        }
        self.wait_pending()?;
        let device = &self.device;
        let cmd = self.cmd;
        // SAFETY: objetos válidos.
        unsafe {
            device
                .reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty())
                .map_err(|e| EmuError::Gpu(format!("reset_command_buffer: {e}")))?;
            let begin = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            device
                .begin_command_buffer(cmd, &begin)
                .map_err(|e| EmuError::Gpu(format!("begin: {e}")))?;
            let region = vk::BufferImageCopy::default()
                .buffer_offset(0)
                .buffer_row_length(0)
                .buffer_image_height(0)
                .image_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .image_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
                .image_extent(vk::Extent3D {
                    width: self.rt_extent.width,
                    height: self.rt_extent.height,
                    depth: 1,
                });
            device.cmd_copy_image_to_buffer(
                cmd,
                self.rt_image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                self.rt_buffer,
                &[region],
            );
            device
                .end_command_buffer(cmd)
                .map_err(|e| EmuError::Gpu(format!("end: {e}")))?;
            device.reset_fences(&[self.fence]).ok();
            let submit = vk::SubmitInfo::default().command_buffers(std::slice::from_ref(&cmd));
            device
                .queue_submit(self.queue, &[submit], self.fence)
                .map_err(|e| EmuError::Gpu(format!("queue_submit: {e}")))?;
            device
                .wait_for_fences(&[self.fence], true, u64::MAX)
                .map_err(|e| EmuError::Gpu(format!("wait: {e}")))?;

            let size = self.rt_row_pitch * self.rt_extent.height as vk::DeviceSize;
            let ptr = device
                .map_memory(self.rt_buffer_memory, 0, size, vk::MemoryMapFlags::empty())
                .map_err(|e| EmuError::Gpu(format!("map_memory: {e}")))?;
            let row_bytes = self.rt_extent.width as usize * 4;
            let mut out = Vec::with_capacity(row_bytes * self.rt_extent.height as usize);
            for y in 0..self.rt_extent.height as usize {
                let src = (ptr as *const u8).add(y * self.rt_row_pitch as usize);
                // SAFETY: dentro do buffer mapeado de `size` bytes.
                out.extend_from_slice(std::slice::from_raw_parts(src, row_bytes));
            }
            device.unmap_memory(self.rt_buffer_memory);
            self.frame_pending = false;
            Ok(out)
        }
    }

    fn destroy(&mut self, res: GpuResource) -> EmuResult<()> {
        self.vb_snapshots_evict(res);
        self.vb_versions.remove(&res);
        if let Some(vb) = self.buffers.remove(&res) {
            // Espera o frame em voo (se houver): um submit já gravado pode
            // ainda ler este buffer (VB/IB) — destruir antes seria
            // use-after-free na GPU, igual ao caso da textura abaixo.
            // Draws pendentes que o referenciam são ignorados na gravação.
            let _ = self.wait_pending();
            // SAFETY: buffer e memória válidos, nada em voo os lendo.
            unsafe {
                if vb.mapped_base != 0 {
                    self.device.unmap_memory(vb.memory);
                }
                self.device.destroy_buffer(vb.buffer, None);
                self.device.free_memory(vb.memory, None);
            }
        }
        if let Some(tex) = self.textures.remove(&res) {
            // Espera o frame em voo (se houver): um submit já gravado pode
            // ainda referenciar o set/imagem — liberar antes seria
            // use-after-free na GPU. (Não havia wait_pending aqui antes;
            // o destroy de imagem também se beneficia da espera.)
            let _ = self.wait_pending();
            // Draws pendentes (ainda não submetidos) com esta textura caem
            // para o pipeline difuso (ver `record_and_submit_frame`).
            // SAFETY: após o wait acima, nenhum trabalho em voo usa o set.
            unsafe {
                let _ = self
                    .device
                    .free_descriptor_sets(tex.descriptor_pool, &[tex.descriptor_set]);
                for (set, pool) in tex.descriptor_variants.values() {
                    let _ = self.device.free_descriptor_sets(*pool, &[*set]);
                }
                if let Some(fb) = tex.rt_framebuffer {
                    self.device.destroy_framebuffer(fb, None);
                }
                if let Some(v) = tex.rt_view {
                    self.device.destroy_image_view(v, None);
                }
                if let Some(v) = tex.rt_depth_view {
                    self.device.destroy_image_view(v, None);
                }
                if let Some(i) = tex.rt_depth_image {
                    self.device.destroy_image(i, None);
                }
                if let Some(m) = tex.rt_depth_memory {
                    self.device.free_memory(m, None);
                }
                self.device.destroy_image_view(tex.view, None);
                self.device.destroy_image(tex.image, None);
                self.device.free_memory(tex.memory, None);
            }
            if self.cur_target == Some(res) {
                self.cur_target = None;
            }
        }
        Ok(())
    }

    fn name(&self) -> &'static str {
        "vulkan"
    }

    fn set_palette(&mut self, palette: [u32; 256]) {
        self.current_palette = palette;
        self.palette_set = true;
        // Reconverte as texturas P8 já enviadas com os novos dados retidos.
        let p8_textures: Vec<GpuResource> = self
            .textures
            .iter()
            .filter(|(_, t)| t.format == TextureFormat::P8 && !t.host_p8.is_empty())
            .map(|(r, _)| *r)
            .collect();
        for r in p8_textures {
            let entries: Vec<((u32, u32), Vec<u8>, u32, Extent2D, (u32, u32))> =
                match self.textures.get(&r) {
                    Some(tex) => tex
                        .host_p8
                        .iter()
                        .map(|(k, (d, p, e, o))| (*k, d.clone(), *p, *e, *o))
                        .collect(),
                    None => Vec::new(),
                };
            for ((mip, layer), data, pitch, extent, offset) in entries {
                let _ = self.update_texture(r, mip, offset, extent, &data, pitch, layer, 0, 1);
            }
        }
    }

    fn prof_timings(&self) -> String {
        if !self.prof {
            return String::new();
        }
        let s = |ns: u64| format!("{:.2}s", ns as f64 / 1e9);
        let base = format!(
            "snapshot={} prepara={} record={} wait={} resolve={} cmd={} submit={} range={} pipeline={}",
            s(self.prof_snapshot_ns),
            s(self.prof_prepara_ns),
            s(self.prof_record_ns),
            s(self.prof_wait_ns),
            s(self.prof_resolve_ns),
            s(self.prof_cmd_ns),
            s(self.prof_submit_ns),
            s(self.prof_range_ns),
            s(self.prof_pipeline_ns)
        );
        format!(
            "{base} staging_ring_allocs={} via_ring={} owned={} submits={} pools={} snapcalls={} snaphits={} snapmb={:.1} recdraws={} evictscan={} snapcache={} cmdsetup={} recloop={} qsubmit={} bindpipe={} bindset={} bindvb={} bindib={} drawcalls={} bindseg={} drawseg={} bindset0={} bindset1={}",
            self.staging_ring_allocs,
            self.staging_uploads_via_ring,
            self.staging_uploads_owned,
            self.staging_submits,
            self.descriptor_pools.len(),
            self.snap_calls,
            self.snap_hits,
            self.snap_bytes_total as f64 / 1048576.0,
            self.record_draws,
            self.evict_scanned,
            self.vb_snapshots.values().map(|m| m.len()).sum::<usize>(),
            s(self.prof_cmdsetup_ns),
            s(self.prof_recordloop_ns),
            s(self.prof_queue_submit_ns),
            self.binds_pipe,
            self.binds_set,
            self.binds_vb,
            self.binds_ib,
            self.draw_calls_rec,
            s(self.prof_binds_ns),
            s(self.prof_draws_ns),
            self.binds_set0,
            self.binds_set1,
        )
    }
}

impl Drop for VulkanGpu {
    fn drop(&mut self) {
        // SAFETY: destrói tudo o que foi criado; ignora erros no drop.
        unsafe {
            let _ = self.device.device_wait_idle();
            let _ = self.queue_family;
            // Serializa o pipeline cache se um caminho foi dado E ele foi
            // usado. Escrita via `.tmp` + rename (nunca um arquivo truncado
            // pela metade se o processo morrer no meio).
            if self.pipeline_cache_used {
                if let (Some(cache), Some(path)) = (self.pipeline_cache, &self.pipeline_cache_path)
                {
                    match self.device.get_pipeline_cache_data(cache) {
                        Ok(data) if !data.is_empty() => {
                            // Nome único por processo: duas instâncias com o
                            // mesmo caminho não disputam o mesmo `.tmp`
                            // (escritas entrelaçadas gerariam cache rasgado).
                            let tmp = format!("{path}.tmp{}", std::process::id());
                            if std::fs::write(&tmp, &data).is_ok() {
                                let _ = std::fs::rename(&tmp, path);
                            }
                        }
                        _ => {}
                    }
                }
            }
            for (buf, mem) in self.retired_staging.drain(..) {
                self.device.destroy_buffer(buf, None);
                self.device.free_memory(mem, None);
            }
            for (_, vb) in self.buffers.drain() {
                if vb.mapped_base != 0 {
                    self.device.unmap_memory(vb.memory);
                }
                self.device.destroy_buffer(vb.buffer, None);
                self.device.free_memory(vb.memory, None);
            }
            for (_, tex) in self.textures.drain() {
                if let Some(fb) = tex.rt_framebuffer {
                    self.device.destroy_framebuffer(fb, None);
                }
                if let Some(v) = tex.rt_view {
                    self.device.destroy_image_view(v, None);
                }
                if let Some(v) = tex.rt_depth_view {
                    self.device.destroy_image_view(v, None);
                }
                if let Some(i) = tex.rt_depth_image {
                    self.device.destroy_image(i, None);
                }
                if let Some(m) = tex.rt_depth_memory {
                    self.device.free_memory(m, None);
                }
                self.device.destroy_image_view(tex.view, None);
                self.device.destroy_image(tex.image, None);
                self.device.free_memory(tex.memory, None);
            }
            for (_, p) in self.pipelines.drain() {
                self.device.destroy_pipeline(p, None);
            }
            if let Some(cache) = self.pipeline_cache.take() {
                self.device.destroy_pipeline_cache(cache, None);
            }
            if let Some(l) = self.pipeline_layout.take() {
                self.device.destroy_pipeline_layout(l, None);
            }
            for pool in self.descriptor_pools.drain(..) {
                self.device.destroy_descriptor_pool(pool, None);
            }
            // Anel de staging (device já idle pelo `device_wait_idle` acima).
            if let Some(ring) = self.staging_ring.take() {
                self.device.unmap_memory(ring.memory);
                self.device.destroy_buffer(ring.buffer, None);
                self.device.free_memory(ring.memory, None);
            }
            if let Some(l) = self.descriptor_set_layout.take() {
                self.device.destroy_descriptor_set_layout(l, None);
            }
            for (_, s) in self.samplers.drain() {
                self.device.destroy_sampler(s, None);
            }
            if let Some(fb) = self.framebuffer.take() {
                self.device.destroy_framebuffer(fb, None);
            }
            if let Some(v) = self.depth_view.take() {
                self.device.destroy_image_view(v, None);
            }
            if let Some(i) = self.depth_image.take() {
                self.device.destroy_image(i, None);
            }
            if let Some(m) = self.depth_memory.take() {
                self.device.free_memory(m, None);
            }
            for (_, rp) in self.render_passes.drain() {
                self.device.destroy_render_pass(rp, None);
            }
            for slot in 0..2 {
                for a in self.ubo_slots[slot].drain(..) {
                    self.device.destroy_buffer(a.buffer, None);
                    self.device.free_memory(a.memory, None);
                }
            }
            for (buf, mem) in self.retired_ubos.drain(..) {
                self.device.destroy_buffer(buf, None);
                self.device.free_memory(mem, None);
            }
            if let Some(l) = self.ubo_set_layout.take() {
                self.device.destroy_descriptor_set_layout(l, None);
            }
            for slot in 0..2 {
                self.device.destroy_fence(self.frame_fences[slot], None);
                self.device
                    .destroy_semaphore(self.frame_image_available[slot], None);
                self.device
                    .destroy_semaphore(self.frame_render_finished[slot], None);
            }
            for slot in 0..2 {
                if let Some((mem, _)) = self.scratch_mapped[slot].take() {
                    self.device.unmap_memory(mem);
                }
                if let Some(s) = self.scratch[slot].take() {
                    self.device.destroy_buffer(s.buffer, None);
                    self.device.free_memory(s.memory, None);
                }
            }
            for s in self.retired_scratch.drain(..) {
                self.device.destroy_buffer(s.buffer, None);
                self.device.free_memory(s.memory, None);
            }
            if let Some(m) = self.vs_module.take() {
                self.device.destroy_shader_module(m, None);
            }
            if let Some(m) = self.vs_module3.take() {
                self.device.destroy_shader_module(m, None);
            }
            for m in self.fs_cache.values() {
                self.device.destroy_shader_module(*m, None);
            }
            self.device.destroy_buffer(self.rt_buffer, None);
            self.device.free_memory(self.rt_buffer_memory, None);
            self.device.destroy_image_view(self.rt_view, None);
            self.device.destroy_image(self.rt_image, None);
            self.device.free_memory(self.rt_memory, None);
            for v in &self.swap_views {
                self.device.destroy_image_view(*v, None);
            }
            if let Some(swl) = &self.swapchain_loader {
                if self.swapchain != vk::SwapchainKHR::null() {
                    swl.destroy_swapchain(self.swapchain, None);
                }
            }
            self.device.destroy_semaphore(self.image_available, None);
            self.device.destroy_semaphore(self.render_finished, None);
            self.device.destroy_fence(self.fence, None);
            self.device.destroy_command_pool(self.cmd_pool, None);
            self.device.destroy_device(None);
            if let Some(sl) = &self.surface_loader {
                if self.surface != vk::SurfaceKHR::null() {
                    sl.destroy_surface(self.surface, None);
                }
            }
            self.instance.destroy_instance(None);
        }
    }
}

fn choose_extent(caps: &vk::SurfaceCapabilitiesKHR, w: u32, h: u32) -> Extent2D {
    if caps.current_extent.width != u32::MAX {
        Extent2D {
            width: caps.current_extent.width,
            height: caps.current_extent.height,
        }
    } else {
        Extent2D {
            width: w.clamp(caps.min_image_extent.width, caps.max_image_extent.width),
            height: h.clamp(caps.min_image_extent.height, caps.max_image_extent.height),
        }
    }
}

/// O preTransform do swapchain: IDENTITY sempre que suportado (a spec
/// garante que IDENTITY está em `supported_transforms`). O emulador
/// renderiza na orientação do display (landscape, ex. 2400x1080) e o blit
/// escreve o frame "em pé" na swap image — se o preTransform fosse o
/// `current_transform` da surface, o presentation engine aplicaria a
/// rotação na apresentação: num celular de orientação nativa portrait em
/// landscape, a surface reporta ROTATE_90 e o jogo inteiro saía de lado
/// na tela. Com IDENTITY o engine não gira nada e o frame aparece como
/// foi escrito. No X11 o `current_transform` já é IDENTITY, então é
/// no-op lá. Fallback para `current_transform` se IDENTITY não for
/// suportado (não deve acontecer).
fn choose_pre_transform(caps: &vk::SurfaceCapabilitiesKHR) -> vk::SurfaceTransformFlagsKHR {
    if caps
        .supported_transforms
        .contains(vk::SurfaceTransformFlagsKHR::IDENTITY)
    {
        vk::SurfaceTransformFlagsKHR::IDENTITY
    } else {
        caps.current_transform
    }
}

/// Nome curto de um transform, para o diagnóstico no `present_status()`.
fn transform_name(t: vk::SurfaceTransformFlagsKHR) -> &'static str {
    if t == vk::SurfaceTransformFlagsKHR::IDENTITY {
        "IDENTITY"
    } else if t == vk::SurfaceTransformFlagsKHR::ROTATE_90 {
        "ROTATE_90"
    } else if t == vk::SurfaceTransformFlagsKHR::ROTATE_180 {
        "ROTATE_180"
    } else if t == vk::SurfaceTransformFlagsKHR::ROTATE_270 {
        "ROTATE_270"
    } else {
        "OTHER"
    }
}

/// Parâmetros de geração de coordenadas de textura do stage 0 para
/// `prepara_vertices` (ver `GpuCommand::Draw`).
#[derive(Debug, Clone, Copy)]
struct TexGen {
    /// Tipo da textura amarrada no stage 0 (decide `vec2` vs `vec3`).
    kind: TextureKind,
    /// Modo TCI do `D3DTSS_TEXCOORDINDEX` do stage 0 (bits 16+):
    /// 0 = passthrough, 1 = CAMERASPACENORMAL, 2 = CAMERASPACEPOSITION,
    /// 3 = CAMERASPACEREFLECTIONVECTOR, 4 = SPHEREMAP.
    tci: u32,
    /// world × view (row-major); `None` = TCI passthrough.
    world_view: Option<[f32; 16]>,
    /// `D3DRS_LOCALVIEWER` (só importa para o vetor de reflexão).
    local_viewer: bool,
}

impl TexGen {
    /// Nº de componentes da coordenada de textura de saída: 3 sempre
    /// que a textura do stage 0 é cubo/volume (o pipeline usa UV
    /// `vec3` e o `prepara_vertices` expande para 32 bytes — inclusive
    /// com SPHEREMAP, cujo `gen_texcoord` já devolve `[u, v, 0.0]`);
    /// 2 nos demais casos (textura 2D — o D3D8 usa os dois primeiros
    /// componentes da coord gerada, mesmo com TCI `vec3`).
    fn tex_dim(&self) -> u32 {
        if self.kind != TextureKind::TwoD {
            3
        } else {
            2
        }
    }
}

/// Layout dos componentes de um vértice no FVF, em floats a partir do
/// início do vértice: `(normal, difusa, uv, nº de componentes da UV)`.
/// Só cobre os FVFs suportados (0x102/0x142/0x152/0x112 e variantes
/// com `D3DFVF_TEXCOORDSIZE*` no conjunto 0). `XYZRHW` (0x004) ocupa
/// 4 floats; `XYZ` ocupa 3.
/// Escala o viewport do jogo para o alvo quando ele é "tela cheia"
/// numa resolução menor de mesmo aspecto (Antz: viewport 640×480,
/// back buffer interno 1024×768; no celular a resolução interna é
/// ainda maior e a geometria sumia num canto, sobrando só o clear).
/// Sub-retângulo de aspecto diferente (passe de sombra 512×512 do
/// Madagascar) é honrado como está. Viewport ancorado fora da origem
/// também é honrado (recorte intencional).
fn scale_viewport_to_target(vp: Viewport, extent: Extent2D) -> Viewport {
    let (tw, th) = (extent.width as f32, extent.height as f32);
    if vp.x == 0.0
        && vp.y == 0.0
        && vp.width > 0.0
        && vp.height > 0.0
        && (vp.width < tw || vp.height < th)
        && (vp.width * th - vp.height * tw).abs() <= tw.max(th)
    {
        Viewport {
            width: tw,
            height: th,
            ..vp
        }
    } else {
        vp
    }
}

/// `D3DRS_ZFUNC` (`D3DCMP_*`, bits 2–5 do `depth_state` empacotado)
/// → `vk::CompareOp`. Valor desconhecido cai no default do D3D8
/// (LESSEQUAL).
fn depth_compare_op(depth_state: u32) -> vk::CompareOp {
    match (depth_state >> 2) & 0xF {
        1 => vk::CompareOp::NEVER,
        2 => vk::CompareOp::LESS,
        3 => vk::CompareOp::EQUAL,
        5 => vk::CompareOp::GREATER,
        6 => vk::CompareOp::NOT_EQUAL,
        7 => vk::CompareOp::GREATER_OR_EQUAL,
        8 => vk::CompareOp::ALWAYS,
        _ => vk::CompareOp::LESS_OR_EQUAL, // 4 = D3DCMP_LESSEQUAL
    }
}

fn fvf_texcoord_layout(fvf: u32) -> (Option<usize>, Option<usize>, usize, usize) {
    let pos = if fvf & 0x004 != 0 { 4 } else { 3 };
    let has_normal = fvf & 0x010 != 0;
    let has_diffuse = fvf & 0x040 != 0;
    let normal_off = if has_normal { Some(pos) } else { None };
    let diffuse_off = if has_diffuse {
        Some(pos + if has_normal { 3 } else { 0 })
    } else {
        None
    };
    let uv_off = pos + if has_normal { 3 } else { 0 } + if has_diffuse { 1 } else { 0 };
    let uv_count = match (fvf >> 16) & 3 {
        0 => 2,
        1 => 3,
        2 => 4,
        _ => 1,
    };
    (normal_off, diffuse_off, uv_off, uv_count)
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len < 1e-12 {
        [0.0, 0.0, 0.0]
    } else {
        [v[0] / len, v[1] / len, v[2] / len]
    }
}

/// `p · M` (vetor-linha, M row-major) para um ponto (w = 1).
fn transform_point(m: &[f32; 16], p: [f32; 3]) -> [f32; 3] {
    [
        p[0] * m[0] + p[1] * m[4] + p[2] * m[8] + m[12],
        p[0] * m[1] + p[1] * m[5] + p[2] * m[9] + m[13],
        p[0] * m[2] + p[1] * m[6] + p[2] * m[10] + m[14],
    ]
}

/// `d · M_rot` (só a rotação 3×3, vetor-linha) para uma direção.
fn transform_dir(m: &[f32; 16], d: [f32; 3]) -> [f32; 3] {
    [
        d[0] * m[0] + d[1] * m[4] + d[2] * m[8],
        d[0] * m[1] + d[1] * m[5] + d[2] * m[9],
        d[0] * m[2] + d[1] * m[6] + d[2] * m[10],
    ]
}

/// Vetor de reflexão em espaço de câmera: `R = 2(N·E)N − E`, onde `N`
/// é a normal em espaço de câmera (normalizada) e `E` o vetor
/// posição→olho normalizado (`LOCALVIEWER`: `normalize(−P_cam)`;
/// senão `(0, 0, 1)`). Fallbacks (documentados — o D3D8 real não os
/// especifica): normal zero → `(0, 0, 1)` (a face POSITIVE_Z);
/// vértice no olho com LOCALVIEWER → `E = (0, 0, 1)`.
fn reflection_vector(n_cam: [f32; 3], p_cam: [f32; 3], local_viewer: bool) -> [f32; 3] {
    let n = normalize3(n_cam);
    if n == [0.0, 0.0, 0.0] {
        return [0.0, 0.0, 1.0];
    }
    let e = if local_viewer {
        let neg = normalize3([-p_cam[0], -p_cam[1], -p_cam[2]]);
        if neg == [0.0, 0.0, 0.0] {
            [0.0, 0.0, 1.0]
        } else {
            neg
        }
    } else {
        [0.0, 0.0, 1.0]
    };
    let d = n[0] * e[0] + n[1] * e[1] + n[2] * e[2];
    [
        2.0 * d * n[0] - e[0],
        2.0 * d * n[1] - e[1],
        2.0 * d * n[2] - e[2],
    ]
}

/// Gera a coordenada de textura do stage 0 para um vértice, na CPU
/// (regra do llvmpipe: nenhuma aritmética float nos shaders). `tci` é
/// o modo do `D3DTSS_TEXCOORDINDEX` (bits 16+); `normal` é a normal do
/// vértice (se houver no FVF); `pos` a posição do vértice; `uv` a
/// texcoord do vértice (conjunto 0); `world_view` a matriz world × view
/// (row-major). Modos:
/// - 0 (PASSTHRU): a UV do vértice (`[u, v, w]`; componentes que
///   faltam viram 0).
/// - 1 (CAMERASPACENORMAL): a normal em espaço de câmera.
/// - 2 (CAMERASPACEPOSITION): a posição em espaço de câmera.
/// - 3 (CAMERASPACEREFLECTIONVECTOR): `R = 2(N·E)N − E`.
/// - 4 (SPHEREMAP): `(Nx/2 + 0.5, Ny/2 + 0.5, 0)` da normal em espaço
///   de câmera.
/// Sem normal ou sem `world_view`, os modos 1/3/4 caem para passthrough
/// (o vértice não tem os dados para gerar a coord); o modo 2 sem
/// `world_view` usa a posição do vértice. Modo desconhecido:
/// passthrough.
/// Aplica a matriz de textura do stage 0 à coordenada (gerada por
/// TCI ou UV do vértice): `out = (u, v, w, 1) · M` (vetor-linha);
/// com `D3DTTFF_PROJECTED` (256) divide pelo w resultante — o
/// mapeamento projetivo da sombra. Sem aritmética em shader (CPU).
fn apply_texture_transform(coord: [f32; 3], tt: Option<([f32; 16], u32)>) -> [f32; 3] {
    let Some((m, flags)) = tt else {
        return coord;
    };
    let (x, y, z) = (coord[0], coord[1], coord[2]);
    let mut out = [
        x * m[0] + y * m[4] + z * m[8] + m[12],
        x * m[1] + y * m[5] + z * m[9] + m[13],
        x * m[2] + y * m[6] + z * m[10] + m[14],
    ];
    let w = x * m[3] + y * m[7] + z * m[11] + m[15];
    if flags & 256 != 0 && w.abs() > 1e-12 {
        out = [out[0] / w, out[1] / w, out[2] / w];
    }
    out
}

fn gen_texcoord(
    tci: u32,
    normal: Option<[f32; 3]>,
    pos: [f32; 3],
    uv: &[f32],
    world_view: Option<&[f32; 16]>,
    local_viewer: bool,
) -> [f32; 3] {
    let passthrough = || {
        [
            uv.first().copied().unwrap_or(0.0),
            uv.get(1).copied().unwrap_or(0.0),
            uv.get(2).copied().unwrap_or(0.0),
        ]
    };
    match tci {
        1 | 3 | 4 => {
            let (Some(n), Some(wv)) = (normal, world_view) else {
                return passthrough();
            };
            let n_cam = normalize3(transform_dir(wv, n));
            match tci {
                1 => n_cam,
                3 => {
                    let p_cam = transform_point(wv, pos);
                    reflection_vector(n_cam, p_cam, local_viewer)
                }
                // 4 = SPHEREMAP.
                _ => [n_cam[0] * 0.5 + 0.5, n_cam[1] * 0.5 + 0.5, 0.0],
            }
        }
        2 => match world_view {
            Some(wv) => transform_point(wv, pos),
            None => pos,
        },
        _ => passthrough(),
    }
}

/// Matriz do draw ajustada p/ o clip space do Vulkan: y negado e z
/// remapeado de [0,w] (D3D) para [-w,w] com profundidade final [0,1]
/// após a divisão (z' = 0.5*(z+w)). A matriz sobe row-major nos bytes
/// do push constant e é lida como column-major pelo shader
/// (`M * vec4(pos,1)` equivale a `pos * M` row-major — ver `spirv::transform_vs`).
/// Chave do último push de constantes (transformação ou escala RHW).
#[derive(Clone, Copy, PartialEq)]
enum PushKey {
    Xform([f32; 16], [f32; 16], u32, u32),
    Rhw(f32, f32),
}

fn adjusted_matrix(m: &[f32; 16]) -> [f32; 16] {
    // A matriz sobe row-major e é lida column-major pelo shader:
    // result_i = Σ_j mem[j*4+i] · v_j. Negar o Y e remapear o Z mexe
    // nos termos mem[j*4+1] (linha 1) e mem[j*4+2] (linha 2) — índices
    // espaçados de 4, NÃO contíguos. Z: D3D clip z∈[0,w] → Vulkan
    // z∈[-w,w] com z' = 2z−w (o framebuffer remapeia NDC [-1,1]→[0,1],
    // então a profundidade final = z/w D3D, idêntica à do caminho CPU).
    let mut o = *m;
    for k in 0..4 {
        o[k * 4 + 1] = -m[k * 4 + 1];
        o[k * 4 + 2] = 2.0 * m[k * 4 + 2] - m[k * 4 + 3];
    }
    o
}

fn create_image_view(
    device: &ash::Device,
    image: vk::Image,
    format: vk::Format,
    aspect: vk::ImageAspectFlags,
) -> EmuResult<vk::ImageView> {
    create_image_view_typed(
        device,
        image,
        format,
        aspect,
        vk::ImageViewType::TYPE_2D,
        1,
        1,
    )
}

/// View de imagem com tipo e nº de layers explícitos: cubos usam
/// `TYPE_CUBE` com 6 layers (uma por face, na ordem
/// `D3DCUBEMAP_FACE_*`); volumes 3D usam `TYPE_3D` com 1 layer.
fn create_image_view_typed(
    device: &ash::Device,
    image: vk::Image,
    format: vk::Format,
    aspect: vk::ImageAspectFlags,
    view_type: vk::ImageViewType,
    layer_count: u32,
    level_count: u32,
) -> EmuResult<vk::ImageView> {
    let ci = vk::ImageViewCreateInfo::default()
        .image(image)
        .view_type(view_type)
        .format(format)
        .subresource_range(vk::ImageSubresourceRange {
            aspect_mask: aspect,
            base_mip_level: 0,
            level_count,
            base_array_layer: 0,
            layer_count,
        });
    // SAFETY: ci válido; device válido.
    unsafe { device.create_image_view(&ci, None) }
        .map_err(|e| EmuError::Gpu(format!("create_image_view: {e}")))
}

fn find_memory_type(
    instance: &Instance,
    physical: vk::PhysicalDevice,
    type_bits: u32,
    props: vk::MemoryPropertyFlags,
) -> EmuResult<u32> {
    // SAFETY: physical válido.
    let mem_props = unsafe { instance.get_physical_device_memory_properties(physical) };
    for i in 0..mem_props.memory_type_count {
        let supported = type_bits & (1 << i) != 0;
        let has = mem_props.memory_types[i as usize]
            .property_flags
            .contains(props);
        if supported && has {
            return Ok(i);
        }
    }
    Err(EmuError::Gpu("nenhum tipo de memória adequado".into()))
}

fn create_rt_image(
    instance: &Instance,
    device: &ash::Device,
    physical: vk::PhysicalDevice,
    format: vk::Format,
    extent: Extent2D,
    tiling: vk::ImageTiling,
) -> EmuResult<(vk::Image, vk::DeviceMemory)> {
    let ci = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(format)
        .extent(vk::Extent3D {
            width: extent.width,
            height: extent.height,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(tiling)
        .usage(
            vk::ImageUsageFlags::COLOR_ATTACHMENT
                | vk::ImageUsageFlags::TRANSFER_SRC
                | vk::ImageUsageFlags::TRANSFER_DST,
        )
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED);
    // SAFETY: ci válido.
    let image = unsafe { device.create_image(&ci, None) }
        .map_err(|e| EmuError::Gpu(format!("create_image: {e}")))?;
    // SAFETY: image válida.
    let req = unsafe { device.get_image_memory_requirements(image) };
    let mem_type = find_memory_type(
        instance,
        physical,
        req.memory_type_bits,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    let alloc = vk::MemoryAllocateInfo::default()
        .allocation_size(req.size)
        .memory_type_index(mem_type);
    // SAFETY: alloc válido.
    let memory = unsafe { device.allocate_memory(&alloc, None) }
        .map_err(|e| EmuError::Gpu(format!("allocate_memory: {e}")))?;
    // SAFETY: image e memory válidos.
    unsafe { device.bind_image_memory(image, memory, 0) }
        .map_err(|e| EmuError::Gpu(format!("bind_image_memory: {e}")))?;
    Ok((image, memory))
}

fn create_host_buffer(
    instance: &Instance,
    device: &ash::Device,
    physical: vk::PhysicalDevice,
    size: vk::DeviceSize,
    usage: vk::BufferUsageFlags,
) -> EmuResult<(vk::Buffer, vk::DeviceMemory)> {
    let ci = vk::BufferCreateInfo::default()
        .size(size)
        .usage(usage)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    // SAFETY: ci válido.
    let buffer = unsafe { device.create_buffer(&ci, None) }
        .map_err(|e| EmuError::Gpu(format!("create_buffer: {e}")))?;
    // SAFETY: buffer válido.
    let req = unsafe { device.get_buffer_memory_requirements(buffer) };
    let mem_type = find_memory_type(
        instance,
        physical,
        req.memory_type_bits,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;
    let alloc = vk::MemoryAllocateInfo::default()
        .allocation_size(req.size)
        .memory_type_index(mem_type);
    // SAFETY: alloc válido.
    let memory = unsafe { device.allocate_memory(&alloc, None) }
        .map_err(|e| EmuError::Gpu(format!("allocate_memory: {e}")))?;
    // SAFETY: buffer e memory válidos.
    unsafe { device.bind_buffer_memory(buffer, memory, 0) }
        .map_err(|e| EmuError::Gpu(format!("bind_buffer_memory: {e}")))?;
    Ok((buffer, memory))
}

#[cfg(test)]
mod tests {
    use super::*;
    use emu_api::gpu::Primitive;

    /// Stride do FVF 0x144 (XYZRHW 16 + DIFFUSE 4 + TEX1 8).
    const FVF_144_STRIDE: u32 = 28;

    #[test]
    fn format_vk_version_formata_major_minor_patch() {
        assert_eq!(format_vk_version(vk::make_api_version(0, 1, 3, 0)), "1.3.0");
        assert_eq!(format_vk_version(vk::make_version(0, 65, 2)), "0.65.2");
    }

    #[test]
    fn scale_viewport_tela_cheia_mesmo_aspecto_escala_p_alvo() {
        let target = Extent2D {
            width: 1024,
            height: 768,
        };
        let vp = |x, y, width, height| Viewport {
            x,
            y,
            width,
            height,
            min_depth: 0.0,
            max_depth: 1.0,
        };
        // Antz: viewport 640×480 num alvo 1024×768 escala p/ o alvo.
        let scaled = scale_viewport_to_target(vp(0.0, 0.0, 640.0, 480.0), target);
        assert_eq!((scaled.width, scaled.height), (1024.0, 768.0));
        // Passe de sombra 512×512 (aspecto diferente) é honrado.
        let shadow = scale_viewport_to_target(vp(0.0, 0.0, 512.0, 512.0), target);
        assert_eq!((shadow.width, shadow.height), (512.0, 512.0));
        // Recorte ancorado fora da origem é honrado.
        let crop = scale_viewport_to_target(vp(10.0, 0.0, 640.0, 480.0), target);
        assert_eq!((crop.x, crop.width, crop.height), (10.0, 640.0, 480.0));
    }

    /// Desenha um triângulo branco (FVF 0x144) e confere que o readback
    /// tem pixels não-pretos. Só roda com `EMU_TEST_VULKAN=1` — sem
    /// Vulkan na máquina o teste pula em silêncio (o pipeline é validado
    /// de verdade pelos runs do jogo).
    #[test]
    fn draw_triangulo_fvf144_pinta_pixels() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();

        let vb = gpu
            .create_buffer(BufferDesc {
                size: 3 * FVF_144_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        // Triângulo grande, difuso branco opaco (0xFFFFFFFF), u=v=0.
        let mut data = Vec::new();
        for (x, y) in [(10.0f32, 10.0f32), (310.0, 10.0), (160.0, 190.0)] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes()); // z (0 = near plane exato, clipado no Turnip)
            data.extend_from_slice(&1.0f32.to_le_bytes()); // rhw
            data.extend_from_slice(&0xffff_ffffu32.to_le_bytes()); // difuso
            data.extend_from_slice(&0.0f32.to_le_bytes()); // u
            data.extend_from_slice(&0.0f32.to_le_bytes()); // v
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: None,
            vertex_count: 3,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleList,
            fvf: FVF_XYZRHW_DIFFUSE_TEX1,
            stride: FVF_144_STRIDE,
            transform: None,
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let nonblack = px
            .chunks_exact(4)
            .filter(|p| p[0] != 0 || p[1] != 0 || p[2] != 0)
            .count();
        assert!(
            nonblack > 1000,
            "triângulo deveria pintar pixels, só {nonblack} não-pretos"
        );
    }

    /// Alpha test no FS (discard por comparação float): triângulo com
    /// alfa difusa 128 passa em GREATER ref 64 e é descartado em
    /// GREATER ref 200. Prova se o compare+Kill executa neste device
    /// (llvmpipe incluso).
    #[test]
    fn alpha_test_descarta_por_ref() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        for (aref, expect_paint) in [(64u32, true), (200u32, false)] {
            let mut gpu = VulkanGpu::new(VulkanConfig {
                surface: SurfaceKind::Headless,
                width: 320,
                height: 200,
                driver_path: None,
                pipeline_cache_path: None,
            })
            .unwrap();
            gpu.init().unwrap();
            let vb = gpu
                .create_buffer(BufferDesc {
                    size: 3 * FVF_144_STRIDE as u64,
                    usage: BufferUsage::Vertex,
                    dynamic: false,
                })
                .unwrap();
            let mut data = Vec::new();
            for (x, y) in [(10.0f32, 10.0f32), (310.0, 10.0), (160.0, 190.0)] {
                data.extend_from_slice(&x.to_le_bytes());
                data.extend_from_slice(&y.to_le_bytes());
                data.extend_from_slice(&0.5f32.to_le_bytes());
                data.extend_from_slice(&1.0f32.to_le_bytes());
                // difusa vermelha, alfa 128 (ARGB 0x80FF0000)
                data.extend_from_slice(&0x80ff_0000u32.to_le_bytes());
                data.extend_from_slice(&0.0f32.to_le_bytes());
                data.extend_from_slice(&0.0f32.to_le_bytes());
            }
            gpu.submit(GpuCommand::UpdateBuffer {
                buffer: vb,
                offset: 0,
                data,
            })
            .unwrap();
            gpu.submit(GpuCommand::Draw {
                vertex_buffer: vb,
                index_buffer: None,
                texture: None,
                vertex_count: 3,
                first_vertex: 0,
                first_index: 0,
                vertex_offset: 0,
                index_format: 0,
                primitive: Primitive::TriangleList,
                fvf: FVF_XYZRHW_DIFFUSE_TEX1,
                stride: FVF_144_STRIDE,
                transform: None,
                world_view: None,
                texcoord_index: 0,
                local_viewer: true,
                sampler_state: SAMPLER_STATE_DEFAULT,
                depth_state: DEPTH_STATE_DEFAULT,
                stage0_state: STAGE0_STATE_DEFAULT,
                // enable + ref + GREATER(5)
                alpha_test_state: 1 | (aref << 1) | (5 << 9),
                texture_factor: 0xffff_ffff,
                texture_transform: None,
                viewport: None,
            })
            .unwrap();
            gpu.submit(GpuCommand::Present).unwrap();
            let px = gpu.readback().unwrap();
            // Só vermelho (o overlay FPS também pinta pixels).
            let nonblack = px
                .chunks_exact(4)
                .filter(|p| p[2] > 100 && p[0] < 50 && p[1] < 50)
                .count();
            if expect_paint {
                assert!(
                    nonblack > 1000,
                    "aref={aref}: deveria pintar, {nonblack} px"
                );
            } else {
                assert_eq!(nonblack, 0, "aref={aref}: deveria descartar tudo");
            }
        }
    }

    /// Regressão (revisão cube/volume, B1): triângulo FVF 0x144 com
    /// stride 20 (XYZRHW+DIFFUSE, sem TEX1 — como o `d3d8test.exe`).
    /// O pipeline usa stride 28 e o `prepara_vertices` expande o
    /// buffer para o layout canônico de 28 bytes (UV sintetizada como
    /// (0, 0)); antes do fix o pipeline lia os vértices 1+ nos
    /// offsets errados (o `z` virava NaN dos bits da difusa) e o
    /// triângulo degenerava — tela sólida, 0 pixels não-pretos.
    #[test]
    fn draw_triangulo_fvf144_stride20_pinta_pixels() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();

        const STRIDE20: u32 = 20;
        let vb = gpu
            .create_buffer(BufferDesc {
                size: 3 * STRIDE20 as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        // Triângulo grande, difuso branco opaco (0xFFFFFFFF), sem UV.
        let mut data = Vec::new();
        for (x, y) in [(10.0f32, 10.0f32), (310.0, 10.0), (160.0, 190.0)] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes()); // z (0 = near plane exato, clipado no Turnip)
            data.extend_from_slice(&1.0f32.to_le_bytes()); // rhw
            data.extend_from_slice(&0xffff_ffffu32.to_le_bytes()); // difuso
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: None,
            vertex_count: 3,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleList,
            fvf: FVF_XYZRHW_DIFFUSE_TEX1,
            stride: STRIDE20,
            transform: None,
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let nonblack = px
            .chunks_exact(4)
            .filter(|p| p[0] != 0 || p[1] != 0 || p[2] != 0)
            .count();
        assert!(
            nonblack > 1000,
            "triângulo 0x144/stride 20 deveria pintar pixels, só {nonblack} não-pretos"
        );
    }

    /// Sonda de orientação: triângulo FVF 0x144 só no canto superior
    /// esquerdo (x,y ∈ [10,100] num alvo 320×200). Os pixels pintados
    /// TÊM de estar na metade de cima do readback — se caírem embaixo, o
    /// mapeamento tela→NDC inverte Y (o frame do jogo sai de cabeça
    /// para baixo, ver `fvf102-findings.md` §3).
    #[test]
    fn orientacao_y_triangulo_canto_superior_esquerdo() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();

        let vb = gpu
            .create_buffer(BufferDesc {
                size: 3 * FVF_144_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y) in [(10.0f32, 10.0f32), (100.0, 10.0), (10.0, 100.0)] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes()); // z (0 = near plane exato, clipado no Turnip)
            data.extend_from_slice(&1.0f32.to_le_bytes()); // rhw
            data.extend_from_slice(&0xffff_ffffu32.to_le_bytes()); // difuso
            data.extend_from_slice(&0.0f32.to_le_bytes()); // u
            data.extend_from_slice(&0.0f32.to_le_bytes()); // v
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: None,
            vertex_count: 3,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleList,
            fvf: FVF_XYZRHW_DIFFUSE_TEX1,
            stride: FVF_144_STRIDE,
            transform: None,
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let w = 320usize;
        let mut top = 0usize;
        let mut bottom = 0usize;
        for (i, p) in px.chunks_exact(4).enumerate() {
            if p[0] != 0 || p[1] != 0 || p[2] != 0 {
                if (i / w) < 100 {
                    top += 1;
                } else {
                    bottom += 1;
                }
            }
        }
        assert!(
            top > 1000 && bottom == 0,
            "triângulo do canto superior-esquerdo deveria pintar só a metade de cima: topo={top} baixo={bottom}"
        );
    }

    /// Triângulo com UVs (0,0),(1,0),(0,1) sobre uma textura 2×2
    /// A8R8G8B8: o centro do triângulo amostra o texel inferior-esquerdo.
    /// Confere que o FS texturizado amostra a textura e multiplica pela
    /// difusa (branca) — sem textura o triângulo seria branco.
    #[test]
    fn draw_triangulo_texturizado_amostra_texels() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();

        // Textura 2×2: TL=vermelho, TR=verde, BL=azul, BR=branco (BGRA8 na
        // memória: B,G,R,A — `A8R8G8B8` do D3D tem o mesmo layout).
        let tex = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::A8R8G8B8,
                extent: Extent2D {
                    width: 2,
                    height: 2,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::Sampled,
                faces: 1,
                depth: 1,
            })
            .unwrap();
        // Linhas: y=0 (topo): vermelho, verde; y=1: azul, branco.
        let tex_data: Vec<u8> = vec![
            0x00, 0x00, 0xFF, 0xFF, // vermelho (B=0,G=0,R=255)
            0x00, 0xFF, 0x00, 0xFF, // verde
            0xFF, 0x00, 0x00, 0xFF, // azul
            0xFF, 0xFF, 0xFF, 0xFF, // branco
        ];
        gpu.submit(GpuCommand::UpdateTexture {
            texture: tex,
            mip: 0,
            offset: (0, 0),
            extent: Extent2D {
                width: 2,
                height: 2,
            },
            data: tex_data,
            row_pitch: 8,
            layer: 0,
            offset_z: 0,
            extent_depth: 1,
        })
        .unwrap();

        let vb = gpu
            .create_buffer(BufferDesc {
                size: 3 * FVF_144_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        // Triângulo grande, difusa branca, UVs (0,0),(1,0),(0.5,1): o
        // centro (160,100) tem UV ≈ (0.5, 0.5) — entre os 4 texels.
        let mut data = Vec::new();
        for (x, y, u, v) in [
            (10.0f32, 10.0f32, 0.0f32, 0.0f32),
            (310.0, 10.0, 1.0, 0.0),
            (160.0, 190.0, 0.5, 1.0),
        ] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes()); // z (0 = near plane exato, clipado no Turnip)
            data.extend_from_slice(&1.0f32.to_le_bytes()); // rhw
            data.extend_from_slice(&0xffff_ffffu32.to_le_bytes()); // difuso
            data.extend_from_slice(&u.to_le_bytes());
            data.extend_from_slice(&v.to_le_bytes());
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: Some(tex),
            vertex_count: 3,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleList,
            fvf: FVF_XYZRHW_DIFFUSE_TEX1,
            stride: FVF_144_STRIDE,
            transform: None,
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        // O centro do triângulo (160,100) amostra UV≈(0.5,0.5): mistura dos
        // 4 texels com filtro LINEAR — cinza médio, nem branco nem preto.
        // Em BGRA8 na memória: [B, G, R, A].
        let w = 320usize;
        let i = (100 * w + 160) * 4;
        let (b, g, r) = (px[i], px[i + 1], px[i + 2]);
        assert!(
            (100..=160).contains(&r) && (100..=160).contains(&g) && (100..=160).contains(&b),
            "centro deveria ser cinza médio da mistura dos 4 texels, saiu BGR=({b},{g},{r})"
        );
        // Os cantos do triângulo carregam as cores dos texels (não-brancos).
        let nonwhite = px
            .chunks_exact(4)
            .filter(|p| {
                !(p[0] == 255 && p[1] == 255 && p[2] == 255)
                    && (p[0] != 0 || p[1] != 0 || p[2] != 0)
            })
            .count();
        assert!(
            nonwhite > 1000,
            "triângulo texturizado deveria ter pixels coloridos, só {nonwhite}"
        );
    }

    /// Quad FVF 0x102 (XYZ+TEX1, stride 20) com matriz identidade e uma
    /// textura 1×1 vermelha: o centro do quad amostra o texel vermelho.
    /// Valida o caminho 0x102 de ponta a ponta — expansão 20→28 bytes em
    /// `prepara_vertices` (posição transformada + difusa branca + UV),
    /// pipeline 0x144 reutilizado e FS texturizado sem o passe 2 do
    /// MODULATE (não há difusa para modular).
    #[test]
    fn draw_quad_fvf102_texturizado_pinta_texel() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();

        // Textura 1×1 vermelha (A8R8G8B8, BGRA8 na memória).
        let tex = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::A8R8G8B8,
                extent: Extent2D {
                    width: 1,
                    height: 1,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::Sampled,
                faces: 1,
                depth: 1,
            })
            .unwrap();
        gpu.submit(GpuCommand::UpdateTexture {
            texture: tex,
            mip: 0,
            offset: (0, 0),
            extent: Extent2D {
                width: 1,
                height: 1,
            },
            data: vec![0x00, 0x00, 0xFF, 0xFF], // vermelho
            row_pitch: 4,
            layer: 0,
            offset_z: 0,
            extent_depth: 1,
        })
        .unwrap();

        // Quad em NDC (matriz identidade): x,y ∈ [-0.5, 0.5] cobrem o
        // centro do alvo 320×200; z=0; UVs nos cantos da textura.
        const FVF_102_STRIDE: u32 = 20;
        let vb = gpu
            .create_buffer(BufferDesc {
                size: 4 * FVF_102_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y, u, v) in [
            (-0.5f32, -0.5f32, 0.0f32, 0.0f32),
            (0.5, -0.5, 1.0, 0.0),
            (0.5, 0.5, 1.0, 1.0),
            (-0.5, 0.5, 0.0, 1.0),
        ] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes()); // z (0 = near plane exato, clipado no Turnip)
            data.extend_from_slice(&u.to_le_bytes());
            data.extend_from_slice(&v.to_le_bytes());
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: Some(tex),
            vertex_count: 4,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleFan,
            fvf: FVF_XYZ_TEX1,
            stride: FVF_102_STRIDE,
            transform: Some([
                1.0, 0.0, 0.0, 0.0, //
                0.0, 1.0, 0.0, 0.0, //
                0.0, 0.0, 1.0, 0.0, //
                0.0, 0.0, 0.0, 1.0,
            ]),
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        // O centro do quad (160,100) amostra a textura 1×1: vermelho.
        // Em BGRA8 na memória: [B, G, R, A].
        let w = 320usize;
        let i = (100 * w + 160) * 4;
        let (b, g, r, a) = (px[i], px[i + 1], px[i + 2], px[i + 3]);
        assert_eq!(
            (b, g, r, a),
            (0, 0, 255, 255),
            "centro do quad 0x102 deveria ser o texel vermelho, saiu BGRA=({b},{g},{r},{a})"
        );
        let nonblack = px
            .chunks_exact(4)
            .filter(|p| p[0] != 0 || p[1] != 0 || p[2] != 0)
            .count();
        assert!(
            nonblack > 1000,
            "quad 0x102 deveria pintar pixels, só {nonblack} não-pretos"
        );
    }

    /// Quad FVF 0x104 (XYZRHW+TEX1, stride 24, sem difusa) com textura
    /// 1×1 vermelha: o centro do quad é o texel vermelho. Valida o
    /// caminho 0x104 de ponta a ponta — expansão 24→28 bytes em
    /// `prepara_vertices` (posição tela→NDC + difusa branca opaca
    /// + UV nos floats 4,5) e pipeline 0x144 reutilizado. Regressão
    /// do Bob Esponja: os 12 tiles do vídeo Bink usam este FVF e eram
    /// descartados com "FVF 0x0104 sem pipeline", deixando a tela
    /// preta apesar de draws>0. Ao contrário do 0x102, os vértices
    /// são pré-transformados (coordenadas de tela, sem matriz).
    #[test]
    fn draw_quad_fvf104_texturizado_pinta_texel() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();

        // Textura 1×1 vermelha (A8R8G8B8, BGRA8 na memória).
        let tex = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::A8R8G8B8,
                extent: Extent2D {
                    width: 1,
                    height: 1,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::Sampled,
                faces: 1,
                depth: 1,
            })
            .unwrap();
        gpu.submit(GpuCommand::UpdateTexture {
            texture: tex,
            mip: 0,
            offset: (0, 0),
            extent: Extent2D {
                width: 1,
                height: 1,
            },
            data: vec![0x00, 0x00, 0xFF, 0xFF], // vermelho
            row_pitch: 4,
            layer: 0,
            offset_z: 0,
            extent_depth: 1,
        })
        .unwrap();

        // Quad em coordenadas de tela (XYZRHW, sem matriz): cobre o
        // centro do alvo 320×200; z=0.5, rhw=1.0; UVs nos cantos.
        const FVF_104_STRIDE: u32 = 24;
        let vb = gpu
            .create_buffer(BufferDesc {
                size: 4 * FVF_104_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y, u, v) in [
            (80.0f32, 50.0f32, 0.0f32, 0.0f32),
            (240.0, 50.0, 1.0, 0.0),
            (240.0, 150.0, 1.0, 1.0),
            (80.0, 150.0, 0.0, 1.0),
        ] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes()); // z
            data.extend_from_slice(&1.0f32.to_le_bytes()); // rhw
            data.extend_from_slice(&u.to_le_bytes());
            data.extend_from_slice(&v.to_le_bytes());
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: Some(tex),
            vertex_count: 4,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleFan,
            fvf: FVF_XYZRHW_TEX1,
            stride: FVF_104_STRIDE,
            transform: None,
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        // O centro do quad (160,100) amostra a textura 1×1: vermelho.
        // Em BGRA8 na memória: [B, G, R, A].
        let w = 320usize;
        let i = (100 * w + 160) * 4;
        let (b, g, r, a) = (px[i], px[i + 1], px[i + 2], px[i + 3]);
        assert_eq!(
            (b, g, r, a),
            (0, 0, 255, 255),
            "centro do quad 0x104 deveria ser o texel vermelho, saiu BGRA=({b},{g},{r},{a})"
        );
        let nonblack = px
            .chunks_exact(4)
            .filter(|p| p[0] != 0 || p[1] != 0 || p[2] != 0)
            .count();
        assert!(
            nonblack > 1000,
            "quad 0x104 deveria pintar pixels, só {nonblack} não-pretos"
        );
    }

    /// `BlitToRenderTarget` com uma textura 2×2 (vermelho, verde, azul,
    /// branco) no retângulo central: o centro do alvo amostra o texel
    /// certo e o blit pinta o retângulo. Valida o caminho do blit do
    /// vídeo do Bob Esponja (`CopyRects` do frame Bink para o
    /// backbuffer) de ponta a ponta — anel de texturas temporárias,
    /// upload e quad 0x104 diferido em `pending_draws`.
    #[test]
    fn blit_to_render_target_pinta_retangulo() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();

        // Textura 2×2 via blit: y=0 (topo): vermelho, verde;
        // y=1: azul, branco. BGRA8 na memória.
        let tex_data: Vec<u8> = vec![
            0x00, 0x00, 0xFF, 0xFF, // vermelho (B=0,G=0,R=255)
            0x00, 0xFF, 0x00, 0xFF, // verde
            0xFF, 0x00, 0x00, 0xFF, // azul
            0xFF, 0xFF, 0xFF, 0xFF, // branco
        ];
        gpu.submit(GpuCommand::BlitToRenderTarget {
            data: tex_data,
            row_pitch: 8,
            extent: Extent2D {
                width: 2,
                height: 2,
            },
            dst_rect: (80, 50, 240, 150),
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let w = 320usize;
        // O retângulo (80,50)-(240,150) é a textura 2×2 esticada: o
        // quadrante superior-esquerdo (120,75) é o texel vermelho. O
        // sampler é LINEAR e o centro do pixel não cai exatamente no
        // centro do texel, então a amostra mistura ~1% dos vizinhos —
        // a asserção usa tolerância, não igualdade exata.
        let i = (75 * w + 120) * 4;
        let (b, g, r, a) = (px[i], px[i + 1], px[i + 2], px[i + 3]);
        assert!(
            r >= 240 && g <= 10 && b <= 10 && a == 255,
            "blit deveria pintar o texel vermelho em (120,75), saiu BGRA=({b},{g},{r},{a})"
        );
        // O quadrante inferior-direito (200,125) é o texel branco.
        let j = (125 * w + 200) * 4;
        let (b, g, r, a) = (px[j], px[j + 1], px[j + 2], px[j + 3]);
        assert!(
            r >= 240 && g >= 240 && b >= 240 && a == 255,
            "blit deveria pintar o texel branco em (200,125), saiu BGRA=({b},{g},{r},{a})"
        );
        // Fora do retângulo, fica a cor do clear (cinza escuro, não um
        // texel do blit).
        let k = (10 * w + 10) * 4;
        assert!(
            px[k] < 32 && px[k + 1] < 32 && px[k + 2] < 32,
            "fora do retângulo do blit não deveria haver texel, saiu RGB=({},{},{})",
            px[k + 2],
            px[k + 1],
            px[k]
        );
    }

    /// Render target real: Clear branco no RT não apaga o passe
    /// principal (azul) e o RT renderizado (vermelho) é amostrável no
    /// passe principal seguinte — o padrão shadow-map do Madagascar
    /// (principal -> RT -> principal sem Clear na volta).
    #[test]
    fn render_target_isola_clear_e_e_amostravel() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();
        let rt = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::A8R8G8B8,
                extent: Extent2D {
                    width: 64,
                    height: 64,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::RenderTarget,
                faces: 1,
                depth: 1,
            })
            .unwrap();
        let clear = |r: f32, g: f32, b: f32| GpuCommand::Clear {
            color: Some(ClearColor { r, g, b, a: 1.0 }),
            depth: Some(1.0),
            stencil: None,
            rect: None,
        };
        // Passe principal: azul. RT: vermelho. Volta sem Clear.
        gpu.submit(clear(0.0, 0.0, 1.0)).unwrap();
        gpu.submit(GpuCommand::SetRenderTarget(Some(rt))).unwrap();
        gpu.submit(clear(1.0, 0.0, 0.0)).unwrap();
        gpu.submit(GpuCommand::SetRenderTarget(None)).unwrap();
        // Quad central amostrando o RT (difusa branca).
        let vb = gpu
            .create_buffer(BufferDesc {
                size: 4 * 24,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y, u, v) in [
            (-0.5f32, -0.5f32, 0.0f32, 0.0f32),
            (0.5, -0.5, 1.0, 0.0),
            (0.5, 0.5, 1.0, 1.0),
            (-0.5, 0.5, 0.0, 1.0),
        ] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes());
            data.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
            data.extend_from_slice(&u.to_le_bytes());
            data.extend_from_slice(&v.to_le_bytes());
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: Some(rt),
            vertex_count: 4,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleFan,
            fvf: FVF_XYZ_DIFFUSE_TEX1,
            stride: 24,
            transform: Some([
                1.0, 0.0, 0.0, 0.0, //
                0.0, 1.0, 0.0, 0.0, //
                0.0, 0.0, 1.0, 0.0, //
                0.0, 0.0, 0.0, 1.0,
            ]),
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let w = 320usize;
        // Centro: vermelho do RT amostrado. Canto: azul do principal
        // preservado (o Clear do RT não vazou).
        let i = (100 * w + 160) * 4;
        assert_eq!(
            (px[i], px[i + 1], px[i + 2]),
            (0, 0, 255),
            "centro deveria amostrar o RT vermelho, saiu BGR=({},{},{})",
            px[i],
            px[i + 1],
            px[i + 2]
        );
        let k = (190 * w + 310) * 4;
        assert_eq!(
            (px[k], px[k + 1], px[k + 2]),
            (255, 0, 0),
            "canto deveria seguir azul do passe principal, saiu BGR=({},{},{})",
            px[k],
            px[k + 1],
            px[k + 2]
        );
    }

    /// Quad FVF 0x142 (XYZ+DIFFUSE+TEX1, stride 24) com matriz identidade,
    /// textura 1×1 branca e difusa verde: o centro do quad é verde
    /// (difusa × texel). Valida o caminho 0x142 de ponta a ponta —
    /// expansão 24→28 bytes em `prepara_vertices` (posição transformada
    /// + difusa REAL preservada + UV), pipeline 0x144 reutilizado e o
    /// passe 2 do MODULATE (a difusa do 0x142 é real, ao contrário da
    /// do 0x102, então o passe 2 roda). Regressão do Antz: os draws
    /// 0x142 (geometria 3D) eram descartados com "FVF 0x0000" porque o
    /// `emit_draw` usava o FVF de criação do VB (0) em vez do shader
    /// corrente, e o backend nem aceitava o 0x142.
    #[test]
    fn draw_quad_fvf142_texturizado_pinta_difusa_vezes_texel() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();

        // Textura 1×1 branca (A8R8G8B8, BGRA8 na memória).
        let tex = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::A8R8G8B8,
                extent: Extent2D {
                    width: 1,
                    height: 1,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::Sampled,
                faces: 1,
                depth: 1,
            })
            .unwrap();
        gpu.submit(GpuCommand::UpdateTexture {
            texture: tex,
            mip: 0,
            offset: (0, 0),
            extent: Extent2D {
                width: 1,
                height: 1,
            },
            data: vec![0xFF, 0xFF, 0xFF, 0xFF], // branco
            row_pitch: 4,
            layer: 0,
            offset_z: 0,
            extent_depth: 1,
        })
        .unwrap();

        // Quad em NDC (matriz identidade): x,y ∈ [-0.5, 0.5] cobrem o
        // centro do alvo 320×200; z=0; difusa verde (D3DCOLOR
        // 0xFF00FF00); UVs nos cantos da textura.
        const FVF_142_STRIDE: u32 = 24;
        let vb = gpu
            .create_buffer(BufferDesc {
                size: 4 * FVF_142_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y, u, v) in [
            (-0.5f32, -0.5f32, 0.0f32, 0.0f32),
            (0.5, -0.5, 1.0, 0.0),
            (0.5, 0.5, 1.0, 1.0),
            (-0.5, 0.5, 0.0, 1.0),
        ] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes()); // z (0 = near plane exato, clipado no Turnip)
            data.extend_from_slice(&0xFF00FF00u32.to_le_bytes()); // difusa verde
            data.extend_from_slice(&u.to_le_bytes());
            data.extend_from_slice(&v.to_le_bytes());
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: Some(tex),
            vertex_count: 4,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleFan,
            fvf: FVF_XYZ_DIFFUSE_TEX1,
            stride: FVF_142_STRIDE,
            transform: Some([
                1.0, 0.0, 0.0, 0.0, //
                0.0, 1.0, 0.0, 0.0, //
                0.0, 0.0, 1.0, 0.0, //
                0.0, 0.0, 0.0, 1.0,
            ]),
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        // O centro do quad (160,100) amostra a textura 1×1 (branca) e a
        // difusa verde: verde. Em BGRA8 na memória: [B, G, R, A].
        let w = 320usize;
        let i = (100 * w + 160) * 4;
        let (b, g, r, a) = (px[i], px[i + 1], px[i + 2], px[i + 3]);
        assert_eq!(
            (b, g, r, a),
            (0, 255, 0, 255),
            "centro do quad 0x142 deveria ser verde (difusa × texel branco), saiu BGRA=({b},{g},{r},{a})"
        );
        let nonblack = px
            .chunks_exact(4)
            .filter(|p| p[0] != 0 || p[1] != 0 || p[2] != 0)
            .count();
        assert!(
            nonblack > 1000,
            "quad 0x142 deveria pintar pixels, só {nonblack} não-pretos"
        );
    }

    /// Textura P8: índice 1 → cor da paleta corrente; trocar a paleta
    /// reconverte sem novo upload do jogo (dados retidos no backend).
    #[test]
    fn draw_p8_pinta_cor_da_paleta_e_reconverte() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();

        let mut pal = [0u32; 256];
        pal[1] = 0x0000_FF00; // G=255
        gpu.set_palette(pal);

        let tex = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::P8,
                extent: Extent2D {
                    width: 1,
                    height: 1,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::Sampled,
                faces: 1,
                depth: 1,
            })
            .unwrap();
        gpu.submit(GpuCommand::UpdateTexture {
            texture: tex,
            mip: 0,
            offset: (0, 0),
            extent: Extent2D {
                width: 1,
                height: 1,
            },
            data: vec![1u8],
            row_pitch: 1,
            layer: 0,
            offset_z: 0,
            extent_depth: 1,
        })
        .unwrap();

        let draw_quad = |gpu: &mut VulkanGpu| {
            const STRIDE: u32 = 20;
            let vb = gpu
                .create_buffer(BufferDesc {
                    size: 4 * STRIDE as u64,
                    usage: BufferUsage::Vertex,
                    dynamic: false,
                })
                .unwrap();
            let mut data = Vec::new();
            for (x, y, u, v) in [
                (-0.5f32, -0.5f32, 0.0f32, 0.0f32),
                (0.5, -0.5, 1.0, 0.0),
                (0.5, 0.5, 1.0, 1.0),
                (-0.5, 0.5, 0.0, 1.0),
            ] {
                data.extend_from_slice(&x.to_le_bytes());
                data.extend_from_slice(&y.to_le_bytes());
                data.extend_from_slice(&0.5f32.to_le_bytes()); // z=0.5 (longe do near plane)
                data.extend_from_slice(&u.to_le_bytes());
                data.extend_from_slice(&v.to_le_bytes());
            }
            gpu.submit(GpuCommand::UpdateBuffer {
                buffer: vb,
                offset: 0,
                data,
            })
            .unwrap();
            gpu.submit(GpuCommand::Draw {
                vertex_buffer: vb,
                index_buffer: None,
                texture: Some(tex),
                vertex_count: 4,
                first_vertex: 0,
                first_index: 0,
                vertex_offset: 0,
                index_format: 0,
                primitive: Primitive::TriangleFan,
                fvf: FVF_XYZ_TEX1,
                stride: STRIDE,
                transform: Some([
                    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
                ]),
                world_view: None,
                texcoord_index: 0,
                local_viewer: true,
                sampler_state: SAMPLER_STATE_DEFAULT,
                depth_state: DEPTH_STATE_DEFAULT,
                stage0_state: STAGE0_STATE_DEFAULT,
                alpha_test_state: 0,
                texture_factor: 0xffff_ffff,
                texture_transform: None,
                viewport: None,
            })
            .unwrap();
            gpu.submit(GpuCommand::Present).unwrap();
            let px = gpu.readback().unwrap();
            let i = (100 * 320 + 160) * 4;
            (px[i], px[i + 1], px[i + 2], px[i + 3])
        };

        assert_eq!(
            draw_quad(&mut gpu),
            (0, 255, 0, 255),
            "P8 índice 1 = verde da paleta"
        );
        // Troca a paleta (sem novo upload): o backend reconverte.
        let mut pal2 = [0u32; 256];
        pal2[1] = 0x0000_00FF; // R=255
        gpu.set_palette(pal2);
        assert_eq!(
            draw_quad(&mut gpu),
            (0, 0, 255, 255),
            "P8 reconvertido = vermelho"
        );
    }

    /// Textura cubo: direção (1,0,0) em todos os vértices amostra a face
    /// +X (vermelho), validando cadeia cubo (upload por face + VS/FS vec3).
    #[test]
    fn draw_cubo_amostra_face_positiva_x() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();

        let tex = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::A8R8G8B8,
                extent: Extent2D {
                    width: 1,
                    height: 1,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::Sampled,
                faces: 6,
                depth: 1,
            })
            .unwrap();
        // Faces +X,-X,+Y,-Y,+Z,-Z (BGRA8).
        let faces: [[u8; 4]; 6] = [
            [0, 0, 255, 255],
            [0, 255, 0, 255],
            [255, 0, 0, 255],
            [0, 255, 255, 255],
            [255, 0, 255, 255],
            [255, 255, 0, 255],
        ];
        for (face, px) in faces.iter().enumerate() {
            gpu.submit(GpuCommand::UpdateTexture {
                texture: tex,
                mip: 0,
                offset: (0, 0),
                extent: Extent2D {
                    width: 1,
                    height: 1,
                },
                data: px.to_vec(),
                row_pitch: 4,
                layer: face as u32,
                offset_z: 0,
                extent_depth: 1,
            })
            .unwrap();
        }

        const FVF_030102_STRIDE: u32 = 24; // XYZ + TEXCOORDSIZE3(0)
        let vb = gpu
            .create_buffer(BufferDesc {
                size: 4 * FVF_030102_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y) in [(-0.5f32, -0.5f32), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes()); // z=0.5 (longe do near plane)
            data.extend_from_slice(&1.0f32.to_le_bytes()); // direção +X
            data.extend_from_slice(&0.0f32.to_le_bytes());
            data.extend_from_slice(&0.0f32.to_le_bytes());
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: Some(tex),
            vertex_count: 4,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleFan,
            fvf: 0x30102,
            stride: FVF_030102_STRIDE,
            transform: Some([
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ]),
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let i = (100 * 320 + 160) * 4;
        assert_eq!(
            (px[i], px[i + 1], px[i + 2], px[i + 3]),
            (0, 0, 255, 255),
            "cubo direção +X deveria ser a face vermelha"
        );
    }

    /// Textura branca com alfa 128 + blend SRC_ALPHA/INV_SRC_ALPHA sobre
    /// preto: o triângulo sai cinza ≈ 127. Valida o pipeline de blend
    /// (`SetBlend` → pipeline com blend) de ponta a ponta.
    #[test]
    fn draw_texturizado_com_blend_alpha() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();

        let tex = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::A8R8G8B8,
                extent: Extent2D {
                    width: 1,
                    height: 1,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::Sampled,
                faces: 1,
                depth: 1,
            })
            .unwrap();
        gpu.submit(GpuCommand::UpdateTexture {
            texture: tex,
            mip: 0,
            offset: (0, 0),
            extent: Extent2D {
                width: 1,
                height: 1,
            },
            data: vec![0xFF, 0xFF, 0xFF, 0x80], // branco, alfa 128
            row_pitch: 4,
            layer: 0,
            offset_z: 0,
            extent_depth: 1,
        })
        .unwrap();
        gpu.submit(GpuCommand::SetBlend {
            enable: true,
            src: emu_api::gpu::Blend::SrcAlpha,
            dst: emu_api::gpu::Blend::InvSrcAlpha,
        })
        .unwrap();

        let vb = gpu
            .create_buffer(BufferDesc {
                size: 3 * FVF_144_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y) in [(10.0f32, 10.0f32), (310.0, 10.0), (160.0, 190.0)] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes());
            data.extend_from_slice(&1.0f32.to_le_bytes());
            data.extend_from_slice(&0xffff_ffffu32.to_le_bytes());
            data.extend_from_slice(&0.0f32.to_le_bytes());
            data.extend_from_slice(&0.0f32.to_le_bytes());
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: Some(tex),
            vertex_count: 3,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleList,
            fvf: FVF_XYZRHW_DIFFUSE_TEX1,
            stride: FVF_144_STRIDE,
            transform: None,
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        // Centro (160,100): FS devolve branco com alfa 128; o blend faz
        // `255 × (128/255) + 0 × (127/255)` ≈ 128 em cada canal.
        let w = 320usize;
        let i = (100 * w + 160) * 4;
        let (b, g, r) = (px[i], px[i + 1], px[i + 2]);
        assert!(
            (115..=140).contains(&r) && (115..=140).contains(&g) && (115..=140).contains(&b),
            "centro deveria ser cinza ≈ 128 (blend 128/255), saiu BGR=({b},{g},{r})"
        );
    }

    /// MODULATE em dois passes: triângulo com difusa vermelha e textura
    /// branca 1×1, blend do jogo desligado. Passe 1 grava o texel branco;
    /// passe 2 multiplica pela difusa via `DST_COLOR`. O centro deve sair
    /// vermelho — se o passe 2 faltasse, sairia branco (só o texel).
    #[test]
    fn draw_texturizado_modulate_difusa_vermelha() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();
        let tex = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::A8R8G8B8,
                extent: Extent2D {
                    width: 1,
                    height: 1,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::Sampled,
                faces: 1,
                depth: 1,
            })
            .unwrap();
        gpu.submit(GpuCommand::UpdateTexture {
            texture: tex,
            mip: 0,
            offset: (0, 0),
            extent: Extent2D {
                width: 1,
                height: 1,
            },
            data: vec![0xFF, 0xFF, 0xFF, 0xFF], // branco opaco
            row_pitch: 4,
            layer: 0,
            offset_z: 0,
            extent_depth: 1,
        })
        .unwrap();
        let vb = gpu
            .create_buffer(BufferDesc {
                size: 3 * FVF_144_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y) in [(10.0f32, 10.0f32), (310.0, 10.0), (160.0, 190.0)] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes());
            data.extend_from_slice(&1.0f32.to_le_bytes());
            // Difusa vermelha (A8R8G8B8 0xFFFF0000; bytes B,G,R,A).
            data.extend_from_slice(&0xffff_0000u32.to_le_bytes());
            data.extend_from_slice(&0.0f32.to_le_bytes());
            data.extend_from_slice(&0.0f32.to_le_bytes());
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: Some(tex),
            vertex_count: 3,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleList,
            fvf: FVF_XYZRHW_DIFFUSE_TEX1,
            stride: FVF_144_STRIDE,
            transform: None,
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let w = 320usize;
        let i = (100 * w + 160) * 4;
        let (b, g, r) = (px[i], px[i + 1], px[i + 2]);
        assert!(
            r > 200 && g < 50 && b < 50,
            "centro deveria ser vermelho (difusa × texel branco), saiu BGR=({b},{g},{r})"
        );
    }

    /// MODULATE em 1 passe (fora do llvmpipe): difusa vermelha × texel
    /// cinza (128) deve sair vermelho MEIO (r≈128, g≈b≈0) — o texel sozinho
    /// daria cinza (g≈128) e o `OpFMul` zerado do llvmpipe daria preto; o
    /// caminho antigo de 2 passes daria o mesmo resultado, logo o pixel é
    /// a prova de equivalência. No llvmpipe o teste sai cedo (o gate
    /// `use_modulate_fs` mantém os 2 passes, exercidos pelo teste acima).
    #[test]
    fn draw_modulate_um_passe_difusa_vermelha_texel_cinza() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();
        if !gpu.use_modulate_fs {
            return; // llvmpipe: 1 passe não se aplica (fallback de 2 passes)
        }
        let tex = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::A8R8G8B8,
                extent: Extent2D {
                    width: 1,
                    height: 1,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::Sampled,
                faces: 1,
                depth: 1,
            })
            .unwrap();
        gpu.submit(GpuCommand::UpdateTexture {
            texture: tex,
            mip: 0,
            offset: (0, 0),
            extent: Extent2D {
                width: 1,
                height: 1,
            },
            data: vec![128, 128, 128, 0xFF], // cinza meio opaco (B,G,R,A)
            row_pitch: 4,
            layer: 0,
            offset_z: 0,
            extent_depth: 1,
        })
        .unwrap();
        let vb = gpu
            .create_buffer(BufferDesc {
                size: 3 * FVF_144_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y) in [(10.0f32, 10.0f32), (310.0, 10.0), (160.0, 190.0)] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes());
            data.extend_from_slice(&1.0f32.to_le_bytes());
            data.extend_from_slice(&0xffff_0000u32.to_le_bytes()); // difusa vermelha
            data.extend_from_slice(&0.0f32.to_le_bytes());
            data.extend_from_slice(&0.0f32.to_le_bytes());
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: Some(tex),
            vertex_count: 3,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleList,
            fvf: FVF_XYZRHW_DIFFUSE_TEX1,
            stride: FVF_144_STRIDE,
            transform: None,
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let w = 320usize;
        let i = (100 * w + 160) * 4;
        let (b, g, r) = (px[i], px[i + 1], px[i + 2]);
        assert!(
            (100..=160).contains(&r) && g < 50 && b < 50,
            "centro deveria ser vermelho meio (128,0,0) via MODULATE 1 passe, saiu BGR=({b},{g},{r})"
        );
    }

    /// MODULATE em 1 passe COM blend do jogo ligado (fora do llvmpipe):
    /// texel cinza (128) × difusa vermelha opaca deve sair vermelho meio
    /// (r≈128, g≈b≈0) mesmo com `SrcAlpha`/`InvSrcAlpha` — sem o fix o FS
    /// devolvia só o texel (cinza, g≈128) e a difusa era ignorada. É o
    /// caso da fumaça e das folhas do Antz (draws com blend ligado). No
    /// llvmpipe o teste sai cedo (o gate `use_modulate_fs` mantém a
    /// aproximação antiga — o FS lá não faz o `OpFMul`).
    #[test]
    fn draw_modulate_um_passe_com_blend_respeita_difusa() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();
        if !gpu.use_modulate_fs {
            return; // llvmpipe: 1 passe com blend não se aplica
        }
        let tex = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::A8R8G8B8,
                extent: Extent2D {
                    width: 1,
                    height: 1,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::Sampled,
                faces: 1,
                depth: 1,
            })
            .unwrap();
        gpu.submit(GpuCommand::UpdateTexture {
            texture: tex,
            mip: 0,
            offset: (0, 0),
            extent: Extent2D {
                width: 1,
                height: 1,
            },
            data: vec![128, 128, 128, 0xFF], // cinza meio opaco (B,G,R,A)
            row_pitch: 4,
            layer: 0,
            offset_z: 0,
            extent_depth: 1,
        })
        .unwrap();
        gpu.submit(GpuCommand::SetBlend {
            enable: true,
            src: emu_api::gpu::Blend::SrcAlpha,
            dst: emu_api::gpu::Blend::InvSrcAlpha,
        })
        .unwrap();
        let vb = gpu
            .create_buffer(BufferDesc {
                size: 3 * FVF_144_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y) in [(10.0f32, 10.0f32), (310.0, 10.0), (160.0, 190.0)] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes());
            data.extend_from_slice(&1.0f32.to_le_bytes());
            data.extend_from_slice(&0xffff_0000u32.to_le_bytes()); // difusa vermelha opaca
            data.extend_from_slice(&0.0f32.to_le_bytes());
            data.extend_from_slice(&0.0f32.to_le_bytes());
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: Some(tex),
            vertex_count: 3,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleList,
            fvf: FVF_XYZRHW_DIFFUSE_TEX1,
            stride: FVF_144_STRIDE,
            transform: None,
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let w = 320usize;
        let i = (100 * w + 160) * 4;
        let (b, g, r) = (px[i], px[i + 1], px[i + 2]);
        assert!(
            (100..=160).contains(&r) && g < 50 && b < 50,
            "centro deveria ser vermelho meio (128,0,0) via MODULATE 1 passe com blend, saiu BGR=({b},{g},{r})"
        );
    }

    /// MODULATE em 1 passe COM blend: o ALFA da difusa também entra —
    /// texel branco opaco × difusa vermelha com alfa 128 deve sair
    /// vermelho meio (r≈128) sobre o fundo preto, não branco opaco. Sem
    /// o fix o FS devolvia o texel com alfa 255 e o blend cobria tudo
    /// de branco — é o caso da fumaça do Antz (difusa branca com alfa
    /// 0–127, texel X8 opaco). No llvmpipe sai cedo, como o teste acima.
    #[test]
    fn draw_modulate_um_passe_com_blend_respeita_alfa_difusa() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();
        if !gpu.use_modulate_fs {
            return; // llvmpipe: 1 passe com blend não se aplica
        }
        let tex = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::A8R8G8B8,
                extent: Extent2D {
                    width: 1,
                    height: 1,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::Sampled,
                faces: 1,
                depth: 1,
            })
            .unwrap();
        gpu.submit(GpuCommand::UpdateTexture {
            texture: tex,
            mip: 0,
            offset: (0, 0),
            extent: Extent2D {
                width: 1,
                height: 1,
            },
            data: vec![0xFF, 0xFF, 0xFF, 0xFF], // branco opaco (B,G,R,A)
            row_pitch: 4,
            layer: 0,
            offset_z: 0,
            extent_depth: 1,
        })
        .unwrap();
        gpu.submit(GpuCommand::SetBlend {
            enable: true,
            src: emu_api::gpu::Blend::SrcAlpha,
            dst: emu_api::gpu::Blend::InvSrcAlpha,
        })
        .unwrap();
        let vb = gpu
            .create_buffer(BufferDesc {
                size: 3 * FVF_144_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y) in [(10.0f32, 10.0f32), (310.0, 10.0), (160.0, 190.0)] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes());
            data.extend_from_slice(&1.0f32.to_le_bytes());
            data.extend_from_slice(&0x80ff_0000u32.to_le_bytes()); // vermelha, alfa 128
            data.extend_from_slice(&0.0f32.to_le_bytes());
            data.extend_from_slice(&0.0f32.to_le_bytes());
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: Some(tex),
            vertex_count: 3,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleList,
            fvf: FVF_XYZRHW_DIFFUSE_TEX1,
            stride: FVF_144_STRIDE,
            transform: None,
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let w = 320usize;
        let i = (100 * w + 160) * 4;
        let (b, g, r) = (px[i], px[i + 1], px[i + 2]);
        assert!(
            (115..=140).contains(&r) && g < 20 && b < 20,
            "centro deveria ser vermelho ≈128 (alfa difusa 128/255 sobre preto), saiu BGR=({b},{g},{r})"
        );
    }

    /// Decisão do MODULATE de 1 passe, sem GPU: com blend ligado só
    /// vale fora do llvmpipe; com blend desligado vale em todo device;
    /// FVF sem difusa (0x102/0x112) e `no_modulate` nunca valem.
    #[test]
    fn modulate_um_passe_elegivel_cobre_blend_ligado_fora_do_llvmpipe() {
        // blend ligado + FS modulado (Adreno): vale (o fix).
        assert!(modulate_one_pass_eligible(true, false, true, true, 0x144));
        assert!(modulate_one_pass_eligible(true, false, true, true, 0x142));
        // blend ligado + llvmpipe: não vale (aproximação antiga).
        assert!(!modulate_one_pass_eligible(true, false, true, false, 0x144));
        // blend desligado: vale nos dois (2 passes no llvmpipe).
        assert!(modulate_one_pass_eligible(true, false, false, false, 0x144));
        assert!(modulate_one_pass_eligible(true, false, false, true, 0x144));
        // sem textura, no_modulate ou FVF sem difusa: nunca vale.
        assert!(!modulate_one_pass_eligible(false, false, true, true, 0x144));
        assert!(!modulate_one_pass_eligible(true, true, true, true, 0x144));
        assert!(!modulate_one_pass_eligible(true, false, true, true, 0x102));
        assert!(!modulate_one_pass_eligible(true, false, true, true, 0x112));
        assert!(!modulate_one_pass_eligible(true, false, true, true, 0x104));
    }

    /// Tradução do stage 0 (Madagascar kingofny): céu MODULATE2X com
    /// alfa SELECTARG2 (difusa) + alpha test GREATER ref 2; sombra
    /// SELECTARG1 TFACTOR com alfa MODULATE.
    #[test]
    fn translate_stage0_ceu_e_sombra_do_madagascar() {
        // tss0=[5,2,0, 3,2,0] empacotado como no HLE.
        let sky = 5 | (2 << 4) | (3 << 10) | (2 << 14);
        let atest = 1 | (2 << 1) | (5 << 9);
        let s = translate_stage0(
            sky,
            atest,
            0xcccc_cccc,
            true,
            false,
            (true, Blend::SrcAlpha, Blend::InvSrcAlpha),
            false,
            0x142,
        );
        assert_eq!(s.rgb_mode, spirv::FS_MODE_TEX); // llvmpipe: sem FMul
        assert_eq!(s.alpha_mode, spirv::FS_MODE_DIF);
        assert_eq!(s.atest_func, 5);
        assert_eq!(s.aref, 2);
        assert!(s.diffuse_override.is_none());
        assert_eq!(s.modulate_scale, 2); // MODULATE2X: passe 2 ×2
                                         // Fora do llvmpipe o MODULATE2X vai para o FS.
        let s = translate_stage0(
            sky,
            atest,
            0xcccc_cccc,
            true,
            true,
            (true, Blend::SrcAlpha, Blend::InvSrcAlpha),
            false,
            0x142,
        );
        assert_eq!(s.rgb_mode, spirv::FS_MODE_MODULATE2X);
        // Sombra: tss0=[2,3,1, 4,2,3], tfactor=0x99000000.
        let shadow = 2 | (3 << 4) | (1 << 7) | (4 << 10) | (2 << 14) | (3 << 17);
        let s = translate_stage0(
            shadow,
            0,
            0x9900_0000,
            true,
            false,
            (true, Blend::SrcAlpha, Blend::InvSrcAlpha),
            false,
            0x142,
        );
        assert_eq!(s.rgb_mode, spirv::FS_MODE_DIF);
        // Override funde RGB (cor TFACTOR) + alfa (arg do MODULATE).
        assert_eq!(s.diffuse_override, Some((0x9900_0000, 0xffff_ffff)));
        assert_eq!(s.alpha_mode, spirv::FS_MODE_TEX); // MODULATE aprox. llvmpipe
                                                      // MODULATE clássico blend desligado no llvmpipe: passe 2.
        let classic = 4 | (2 << 4) | (1 << 7) | (2 << 10) | (2 << 14) | (1 << 17);
        let s = translate_stage0(
            classic,
            0,
            0xffff_ffff,
            true,
            false,
            (false, Blend::One, Blend::Zero),
            false,
            0x144,
        );
        assert_eq!(s.modulate_scale, 1);
        assert_eq!(s.rgb_mode, spirv::FS_MODE_TEX);
        assert_eq!(s.alpha_mode, spirv::FS_MODE_TEX);
    }

    /// Pipeline cache persistente: com `pipeline_cache_path`, o `Drop`
    /// serializa o cache (se foi usado) e o init seguinte o carrega sem
    /// erro — inclusive um arquivo lixo, que o driver pode rejeitar e o
    /// backend deve ignorar (cache vazio), nunca falhar o init.
    #[test]
    fn pipeline_cache_persistente_salva_recarga_e_tolera_lixo() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let path = std::env::temp_dir()
            .join(format!("mdg-emu-pipeline-cache-{}.bin", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&path);
        // Arquivo lixo pré-existente: load deve degradar para cache vazio.
        std::fs::write(&path, b"lixo-que-nao-eh-cache").unwrap();
        let draw_once = |path: &str| {
            let mut gpu = VulkanGpu::new(VulkanConfig {
                surface: SurfaceKind::Headless,
                width: 320,
                height: 200,
                driver_path: None,
                pipeline_cache_path: Some(path.to_string()),
            })
            .unwrap();
            gpu.init().unwrap();
            let vb = gpu
                .create_buffer(BufferDesc {
                    size: 3 * FVF_144_STRIDE as u64,
                    usage: BufferUsage::Vertex,
                    dynamic: false,
                })
                .unwrap();
            let mut data = Vec::new();
            for (x, y) in [(10.0f32, 10.0f32), (310.0, 10.0), (160.0, 190.0)] {
                data.extend_from_slice(&x.to_le_bytes());
                data.extend_from_slice(&y.to_le_bytes());
                data.extend_from_slice(&0.5f32.to_le_bytes());
                data.extend_from_slice(&1.0f32.to_le_bytes());
                data.extend_from_slice(&0xffff_ffffu32.to_le_bytes());
                data.extend_from_slice(&0.0f32.to_le_bytes());
                data.extend_from_slice(&0.0f32.to_le_bytes());
            }
            gpu.submit(GpuCommand::UpdateBuffer {
                buffer: vb,
                offset: 0,
                data,
            })
            .unwrap();
            gpu.submit(GpuCommand::Draw {
                vertex_buffer: vb,
                index_buffer: None,
                texture: None,
                vertex_count: 3,
                first_vertex: 0,
                first_index: 0,
                vertex_offset: 0,
                index_format: 0,
                primitive: Primitive::TriangleList,
                fvf: FVF_XYZRHW_DIFFUSE_TEX1,
                stride: FVF_144_STRIDE,
                transform: None,
                world_view: None,
                texcoord_index: 0,
                local_viewer: true,
                sampler_state: SAMPLER_STATE_DEFAULT,
                depth_state: DEPTH_STATE_DEFAULT,
                stage0_state: STAGE0_STATE_DEFAULT,
                alpha_test_state: 0,
                texture_factor: 0xffff_ffff,
                texture_transform: None,
                viewport: None,
            })
            .unwrap();
            gpu.submit(GpuCommand::Present).unwrap();
            assert!(gpu.pipeline_cache_used, "o draw devia ter usado o cache");
            drop(gpu);
        };
        draw_once(&path); // lixo no disco -> cache vazio -> salva cache real
        let saved = std::fs::read(&path).unwrap();
        assert!(
            saved.len() > 16 && saved != b"lixo-que-nao-eh-cache",
            "Drop devia ter serializado o cache real ({} bytes)",
            saved.len()
        );
        draw_once(&path); // recarga do cache válido: init e draw sem erro
        let _ = std::fs::remove_file(&path);
    }

    /// Regressão (Antz, texto do copyright): um Draw usa os vértices do
    /// VB **no momento do Draw**. O jogo (RenderWare) reutiliza o mesmo
    /// VB dinâmico: escreve a linha N, dá o Draw, escreve a linha N+1
    /// por cima e dá o Draw — o backend transformava os vértices só no
    /// Present, lendo o VB já sobrescrito, e TODOS os draws 2D saíam
    /// com os vértices (UVs) da última escrita: as 6 linhas do copyright
    /// mostravam o conteúdo das linhas 4/5/6 repetido, e os riscos
    /// triangulares brancos eram triângulos com vértices errados. O fix
    /// é o snapshot do VB no `submit(Draw)` (`PendingDraw::vb_snapshot`).
    /// O teste desenha o triângulo A (canto superior esquerdo), SOBRESCREVE
    /// o VB com o triângulo B (canto inferior direito) e dá o Present:
    /// sem o fix, o draw usa B (canto inferior direito pintado, superior
    /// preto); com o fix, usa A (superior pintado, inferior preto).
    #[test]
    fn draw_usa_vertices_do_momento_do_draw_apos_sobrescrever_vb() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();

        let vb = gpu
            .create_buffer(BufferDesc {
                size: 3 * FVF_144_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: true,
            })
            .unwrap();
        // Triângulo A (canto superior esquerdo) e B (canto inferior
        // direito); FVF 0x144, difusa branca opaca, u=v=0.
        let tri = |verts: [(f32, f32); 3]| {
            let mut data = Vec::new();
            for (x, y) in verts {
                data.extend_from_slice(&x.to_le_bytes());
                data.extend_from_slice(&y.to_le_bytes());
                data.extend_from_slice(&0.5f32.to_le_bytes()); // z (0 = near plane exato, clipado no Turnip)
                data.extend_from_slice(&1.0f32.to_le_bytes()); // rhw
                data.extend_from_slice(&0xffff_ffffu32.to_le_bytes()); // difusa
                data.extend_from_slice(&0.0f32.to_le_bytes()); // u
                data.extend_from_slice(&0.0f32.to_le_bytes()); // v
            }
            data
        };
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data: tri([(10.0, 10.0), (100.0, 10.0), (10.0, 100.0)]),
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: None,
            vertex_count: 3,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleList,
            fvf: FVF_XYZRHW_DIFFUSE_TEX1,
            stride: FVF_144_STRIDE,
            transform: None,
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        // O jogo sobrescreve o VB dinâmico DEPOIS do Draw e ANTES do
        // Present (padrão Lock(DISCARD) do RenderWare).
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data: tri([(220.0, 110.0), (310.0, 110.0), (220.0, 190.0)]),
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let w = 320usize;
        let h = 200usize;
        let nonblack = |x0: usize, y0: usize, x1: usize, y1: usize| {
            let mut n = 0usize;
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y * w + x) * 4;
                    if px[i] != 0 || px[i + 1] != 0 || px[i + 2] != 0 {
                        n += 1;
                    }
                }
            }
            n
        };
        let _ = h;
        let top_left = nonblack(0, 0, 160, 100);
        let bottom_right = nonblack(160, 100, 320, 200);
        assert!(
            top_left > 1000,
            "o draw deveria usar o triângulo A (superior esquerdo), só {top_left} px não-pretos lá"
        );
        assert_eq!(
            bottom_right, 0,
            "o triângulo B (sobrescrito após o Draw) não deveria ser desenhado, mas {bottom_right} px não-pretos no canto inferior direito"
        );
    }

    /// Regressão (device lost no Adreno): o `A4R4G4B4` não pode virar
    /// `A4R4G4B4_UNORM_PACK16` — esse formato é Vulkan 1.3 (o app usa
    /// 1.1) e o Adreno não o aceita; criar a imagem com ele é uso
    /// inválido (validation error) e derruba o device. Ele vira BGRA8
    /// na CPU, com cada nibble expandido para 8 bits (v * 17).
    #[test]
    fn a4r4g4b4_vira_bgra8_na_cpu() {
        use emu_api::gpu::TextureFormat;
        let (vk_format, converte) = texture_vk_format(TextureFormat::A4R4G4B4);
        assert_eq!(vk_format, Some(vk::Format::B8G8R8A8_UNORM));
        assert!(converte);
        // 2x1: px0 = A=F R=8 G=4 B=0 (0xF840); px1 = A=0 R=0 G=0 B=F (0x000F).
        let data = [0x40u8, 0xF8, 0x0F, 0x00];
        let (out, pitch) = convert_texture_bytes(TextureFormat::A4R4G4B4, &data, 4, 2, 1, None);
        assert_eq!(pitch, 8);
        assert_eq!(out, vec![0x00, 0x44, 0x88, 0xFF, 0xFF, 0x00, 0x00, 0x00]);
    }

    /// DXT1 → ASTC 4×4 em device sem BCn (Mali/Turnip): cria textura DXT1
    /// vermelha sólida, confere que a imagem nasceu `ASTC_4X4_UNORM_BLOCK`
    /// e que o FS amostra vermelho. Pula (sem falhar) em device com BCn
    /// — lá o caminho continua o decode BGRA histórico.
    #[test]
    fn dxt1_astc_amostra_vermelho() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();
        if !gpu.bc_use_astc() {
            eprintln!(
                "[astc-test] device com BCn ou sem ASTC4x4 — caminho ASTC não exercitado: {}",
                gpu.driver_status()
            );
            return;
        }
        let tex = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::Dxt1,
                extent: Extent2D {
                    width: 4,
                    height: 4,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::Sampled,
                faces: 1,
                depth: 1,
            })
            .unwrap();
        assert_eq!(
            gpu.textures[&tex].vk_format,
            vk::Format::ASTC_4X4_UNORM_BLOCK,
            "DXT1 deveria ter virado imagem ASTC 4x4"
        );
        // Bloco DXT1 vermelho sólido (c0=c1=0xF800, índices 0).
        let mut blk = vec![0u8; 8];
        blk[0..2].copy_from_slice(&0xF800u16.to_le_bytes());
        blk[2..4].copy_from_slice(&0xF800u16.to_le_bytes());
        gpu.submit(GpuCommand::UpdateTexture {
            texture: tex,
            mip: 0,
            offset: (0, 0),
            extent: Extent2D {
                width: 4,
                height: 4,
            },
            data: blk,
            row_pitch: 8,
            layer: 0,
            offset_z: 0,
            extent_depth: 1,
        })
        .unwrap();

        let vb = gpu
            .create_buffer(BufferDesc {
                size: 3 * FVF_144_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y, u, v) in [
            (10.0f32, 10.0f32, 0.0f32, 0.0f32),
            (310.0, 10.0, 1.0, 0.0),
            (160.0, 190.0, 0.5, 1.0),
        ] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes());
            data.extend_from_slice(&1.0f32.to_le_bytes());
            data.extend_from_slice(&0xffff_ffffu32.to_le_bytes());
            data.extend_from_slice(&u.to_le_bytes());
            data.extend_from_slice(&v.to_le_bytes());
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: Some(tex),
            vertex_count: 3,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleList,
            fvf: FVF_XYZRHW_DIFFUSE_TEX1,
            stride: FVF_144_STRIDE,
            transform: None,
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let w = 320usize;
        let i = (100 * w + 160) * 4;
        let (b, g, r) = (px[i], px[i + 1], px[i + 2]);
        assert!(
            r > 200 && g < 80 && b < 80,
            "centro ASTC deveria ser vermelho, saiu BGR=({b},{g},{r})"
        );
    }

    /// Idem DXT1, mas DXT5 (CEM 12 / endpoints RGBA com range trit 0..191):
    /// verde sólido com alfa constante 128 vira bloco ASTC RGBA e o FS
    /// amostra verde. Valida em hardware o packing trit + desquantização.
    #[test]
    fn dxt5_astc_amostra_verde() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();
        if !gpu.bc_use_astc() {
            eprintln!("[astc-test] caminho ASTC não exercitado");
            return;
        }
        let tex = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::Dxt5,
                extent: Extent2D {
                    width: 4,
                    height: 4,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::Sampled,
                faces: 1,
                depth: 1,
            })
            .unwrap();
        assert_eq!(
            gpu.textures[&tex].vk_format,
            vk::Format::ASTC_4X4_UNORM_BLOCK
        );
        // DXT5: alfa constante 128 (a0=a1, índices 0), cor verde 565.
        let mut blk = vec![0u8; 16];
        blk[0] = 128;
        blk[1] = 128;
        blk[8..10].copy_from_slice(&0x07E0u16.to_le_bytes());
        blk[10..12].copy_from_slice(&0x07E0u16.to_le_bytes());
        gpu.submit(GpuCommand::UpdateTexture {
            texture: tex,
            mip: 0,
            offset: (0, 0),
            extent: Extent2D {
                width: 4,
                height: 4,
            },
            data: blk,
            row_pitch: 16,
            layer: 0,
            offset_z: 0,
            extent_depth: 1,
        })
        .unwrap();
        let vb = gpu
            .create_buffer(BufferDesc {
                size: 3 * FVF_144_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y, u, v) in [
            (10.0f32, 10.0f32, 0.0f32, 0.0f32),
            (310.0, 10.0, 1.0, 0.0),
            (160.0, 190.0, 0.5, 1.0),
        ] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes());
            data.extend_from_slice(&1.0f32.to_le_bytes());
            data.extend_from_slice(&0xffff_ffffu32.to_le_bytes());
            data.extend_from_slice(&u.to_le_bytes());
            data.extend_from_slice(&v.to_le_bytes());
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: Some(tex),
            vertex_count: 3,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleList,
            fvf: FVF_XYZRHW_DIFFUSE_TEX1,
            stride: FVF_144_STRIDE,
            transform: None,
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let i = (100 * 320 + 160) * 4;
        let (b, g, r) = (px[i], px[i + 1], px[i + 2]);
        assert!(
            g > 200 && r < 80 && b < 80,
            "centro ASTC DXT5 deveria ser verde, saiu BGR=({b},{g},{r})"
        );
    }

    #[test]
    fn dxt1_decodifica_endpoint_e_transparente() {
        use emu_api::gpu::TextureFormat;
        // Bloco único: c0 = vermelho puro, c1 = preto, índices todos 0.
        let mut blk = vec![0u8; 8];
        blk[0..2].copy_from_slice(&0xF800u16.to_le_bytes());
        let (out, pitch) = convert_texture_bytes(TextureFormat::Dxt1, &blk, 8, 4, 4, None);
        assert_eq!(pitch, 16);
        assert_eq!(&out[0..4], &[0, 0, 255, 255]); // BGRA: vermelho opaco
                                                   // c0 <= c1 com índice 3 → transparente (BC1 1-bit alpha).
        let mut blk2 = vec![0u8; 8];
        blk2[0..2].copy_from_slice(&0x0000u16.to_le_bytes());
        blk2[2..4].copy_from_slice(&0xFFFFu16.to_le_bytes());
        blk2[4..8].fill(0xFF); // todos os índices = 3
        let (out2, _) = convert_texture_bytes(TextureFormat::Dxt1, &blk2, 8, 4, 4, None);
        assert_eq!(&out2[0..4], &[0, 0, 0, 0]);
    }

    #[test]
    fn dxt3_dxt5_alpha() {
        use emu_api::gpu::TextureFormat;
        // DXT3: nibble do texel 0 = 8 → alfa 136; cor c0 vermeho.
        let mut blk = vec![0u8; 16];
        blk[0] = 0x08; // texel0 (baixo) = 8, texel1 (alto) = 0
        blk[8..10].copy_from_slice(&0xF800u16.to_le_bytes());
        let (out, _) = convert_texture_bytes(TextureFormat::Dxt3, &blk, 16, 4, 4, None);
        assert_eq!(out[3], 136);
        assert_eq!(out[7], 0);
        // DXT5: a0=255, a1=0 → índice 2 => (5*255+0)/7 = 182.
        let mut blk5 = vec![0u8; 16];
        blk5[0] = 255;
        blk5[1] = 0;
        blk5[2] = 0b00_010_010; // texel0=2 (bits0-2), texel1=2 (bits3-5)
        blk5[8..10].copy_from_slice(&0xF800u16.to_le_bytes());
        let (out5, _) = convert_texture_bytes(TextureFormat::Dxt5, &blk5, 16, 4, 4, None);
        assert_eq!(out5[3], 182);
        assert_eq!(out5[7], 182);
    }

    #[test]
    fn p8_converte_indices_com_paleta() {
        use emu_api::gpu::TextureFormat;
        let mut pal = [0u32; 256];
        pal[1] = 0x0000_FF00; // G=255 (PALETTEENTRY: R|G<<8|B<<16)
        pal[2] = 0x00FF_0000; // B=255
        let data = [1u8, 2u8];
        let (out, pitch) = convert_texture_bytes(TextureFormat::P8, &data, 2, 2, 1, Some(pal));
        assert_eq!(pitch, 8);
        assert_eq!(&out[0..4], &[0, 255, 0, 255]); // BGRA do índice 1 (verde)
        assert_eq!(&out[4..8], &[255, 0, 0, 255]); // BGRA do índice 2 (azul)
                                                   // Sem paleta: cinza pelo índice.
        let (out2, _) = convert_texture_bytes(TextureFormat::P8, &data, 2, 2, 1, None);
        assert_eq!(&out2[0..4], &[1, 1, 1, 255]);
    }

    /// Lote 5 (progress map round 3): `Clear(ZBUFFER, z)` usa `z` como
    /// valor de limpeza do depth buffer no próximo render pass. Um
    /// triângulo 3D (FVF 0x142, z=0.7) NÃO aparece quando o depth foi
    /// limpo para 0.5 (0.7 > 0.5, teste Z LESS_OR_EQUAL reprova) e
    /// aparece quando não houve clear de depth (padrão 1.0). Também
    /// confere que o `Present` consome o valor pendente.
    #[test]
    fn clear_zbuffer_valor_decide_se_triangulo_3d_aparece() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();

        // Triângulo 0x142 (XYZ+DIFFUSE+TEX1, stride 24), difusa
        // vermelha opaca (0xFFFF0000 = ARGB), z=0.7. Transform
        // identidade: clip = (x, y, z, 1), NDC = (x, -y, z) — o
        // triângulo cobre o centro do alvo 320x200.
        let vb = gpu
            .create_buffer(BufferDesc {
                size: 3 * 24,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y) in [(-0.5f32, -0.5f32), (0.5, -0.5), (0.0, 0.5)] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.9f32.to_le_bytes());
            data.extend_from_slice(&0xffff_0000u32.to_le_bytes());
            data.extend_from_slice(&0.0f32.to_le_bytes());
            data.extend_from_slice(&0.0f32.to_le_bytes());
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        let identity: [f32; 16] = [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        let draw = || GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: None,
            vertex_count: 3,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleList,
            fvf: FVF_XYZ_DIFFUSE_TEX1,
            stride: 24,
            transform: Some(identity),
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        };
        let black = ClearColor {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        };
        let centro = |px: &[u8]| -> [u8; 3] {
            let i = (100 * 320 + 160) * 4;
            [px[i], px[i + 1], px[i + 2]]
        };
        let nao_pretos = |px: &[u8]| -> usize {
            px.chunks_exact(4)
                .filter(|p| p[0] != 0 || p[1] != 0 || p[2] != 0)
                .count()
        };

        // Frame A: depth limpo para 0.5 — o triângulo (z=0.9) reprova
        // no teste Z e não aparece (centro preto; o overlay de FPS é a
        // única coisa pintada, fora do centro).
        gpu.submit(GpuCommand::Clear {
            color: Some(black),
            depth: Some(0.5),
            stencil: None,
            rect: None,
        })
        .unwrap();
        assert_eq!(gpu.depth_clear_pending, Some(0.5));
        gpu.submit(draw()).unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        assert_eq!(
            gpu.depth_clear_pending, None,
            "Present consome o depth pendente"
        );
        let px = gpu.readback().unwrap();
        assert_eq!(
            centro(&px),
            [0, 0, 0],
            "triângulo z=0.9 não deveria aparecer com depth limpo para 0.5"
        );
        // Fora da caixa do overlay (canto superior esquerdo), nada pintado.
        let fora_overlay = px
            .chunks_exact(4)
            .enumerate()
            .filter(|(idx, p)| {
                let (x, y) = ((idx % 320) as i32, (idx / 320) as i32);
                !(x < 200 && y < 60) && (p[0] != 0 || p[1] != 0 || p[2] != 0)
            })
            .count();
        assert_eq!(
            fora_overlay, 0,
            "nenhum pixel fora do overlay deveria ser pintado com depth limpo para 0.5"
        );

        // Frame B: sem clear de depth (padrão 1.0) — o triângulo passa
        // no teste Z e aparece (centro não-preto).
        gpu.submit(GpuCommand::Clear {
            color: Some(black),
            depth: None,
            stencil: None,
            rect: None,
        })
        .unwrap();
        gpu.submit(draw()).unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        assert_ne!(
            centro(&px),
            [0, 0, 0],
            "triângulo z=0.9 deveria aparecer sem clear de depth"
        );
        assert!(
            nao_pretos(&px) > 1000,
            "triângulo deveria pintar pixels, só {} não-pretos",
            nao_pretos(&px)
        );
    }
    // --- Cubo/volume (D3D8 cube/volume) ---

    #[test]
    fn tci_reflexao_vetor_casos() {
        // Superfície de frente para o olho, vértice a z=5 em espaço de
        // câmera: E = (0,0,-1), N = (0,0,1) → R = (0,0,-1).
        assert_eq!(
            reflection_vector([0.0, 0.0, 1.0], [0.0, 0.0, 5.0], true),
            [0.0, 0.0, -1.0]
        );
        // Normal lateral: N·E = 0 → R = -E = (0,0,1) (face +Z).
        assert_eq!(
            reflection_vector([1.0, 0.0, 0.0], [0.0, 0.0, 5.0], true),
            [0.0, 0.0, 1.0]
        );
        // Sem LOCALVIEWER, E = (0,0,1) sempre.
        assert_eq!(
            reflection_vector([0.0, 0.0, -1.0], [0.0, 0.0, 5.0], false),
            [0.0, 0.0, 1.0]
        );
        // Normal zero → fallback (0,0,1), sem NaN.
        assert_eq!(
            reflection_vector([0.0, 0.0, 0.0], [0.0, 0.0, 5.0], true),
            [0.0, 0.0, 1.0]
        );
        // Vértice no olho com LOCALVIEWER → E = (0,0,1).
        assert_eq!(
            reflection_vector([0.0, 0.0, -1.0], [0.0, 0.0, 0.0], true),
            [0.0, 0.0, 1.0]
        );
    }

    /// Regressão (revisão cube/volume, M1): `tex_dim()` é 3 sempre
    /// que a textura é cubo/volume — inclusive com SPHEREMAP, cujo
    /// `gen_texcoord` já devolve `[u, v, 0.0]`. Antes do fix o
    /// SPHEREMAP devolvia 2 e o pipeline `vec3` lia 4 bytes além do
    /// buffer de 28 bytes no último vértice (o `z` era o `x` do
    /// vértice seguinte).
    #[test]
    fn letterbox_mantem_aspecto() {
        // 4:3 em superfície 20:9 (celular): altura manda, sobram laterais.
        assert_eq!(
            VulkanGpu::letterbox_rect(1024, 768, 2400, 1080),
            (480, 0, 1440, 1080)
        );
        // 4:3 em superfície mais alta (retrato): largura manda.
        assert_eq!(
            VulkanGpu::letterbox_rect(1024, 768, 800, 1200),
            (0, 300, 800, 600)
        );
        // Mesmo aspecto: tela inteira.
        assert_eq!(
            VulkanGpu::letterbox_rect(640, 480, 1280, 960),
            (0, 0, 1280, 960)
        );
        // Fonte degenerada: destino inteiro (blit antigo).
        assert_eq!(VulkanGpu::letterbox_rect(0, 0, 800, 600), (0, 0, 800, 600));
    }

    #[test]
    fn tex_dim_cubo_volume_tres_mesmo_com_spheremap() {
        let base = TexGen {
            kind: TextureKind::TwoD,
            tci: 0,
            world_view: None,
            local_viewer: true,
        };
        assert_eq!(base.tex_dim(), 2);
        assert_eq!(TexGen { tci: 4, ..base }.tex_dim(), 2);
        assert_eq!(
            TexGen {
                kind: TextureKind::Cube,
                ..base
            }
            .tex_dim(),
            3
        );
        assert_eq!(
            TexGen {
                kind: TextureKind::Cube,
                tci: 4,
                ..base
            }
            .tex_dim(),
            3
        );
        assert_eq!(
            TexGen {
                kind: TextureKind::Volume,
                tci: 4,
                ..base
            }
            .tex_dim(),
            3
        );
    }

    #[test]
    fn depth_compare_op_casos() {
        // Empacotamento: bit0 ZENABLE, bit1 ZWRITEENABLE, bits2-5 ZFUNC.
        assert_eq!(
            depth_compare_op(1 | 2 | (4 << 2)),
            vk::CompareOp::LESS_OR_EQUAL
        );
        assert_eq!(depth_compare_op(1 | (2 << 2)), vk::CompareOp::LESS);
        assert_eq!(depth_compare_op(1 | (8 << 2)), vk::CompareOp::ALWAYS);
        assert_eq!(depth_compare_op(0), vk::CompareOp::LESS_OR_EQUAL);
    }

    #[test]
    fn fvf_texcoord_layout_casos() {
        assert_eq!(fvf_texcoord_layout(0x102), (None, None, 3, 2));
        assert_eq!(fvf_texcoord_layout(0x142), (None, Some(3), 4, 2));
        assert_eq!(fvf_texcoord_layout(0x152), (Some(3), Some(6), 7, 2));
        assert_eq!(fvf_texcoord_layout(0x112), (Some(3), None, 6, 2));
        assert_eq!(fvf_texcoord_layout(0x10102), (None, None, 3, 3));
        assert_eq!(fvf_texcoord_layout(0x144), (None, Some(4), 5, 2));
        assert_eq!(fvf_texcoord_layout(0x104), (None, None, 4, 2));
    }

    #[test]
    fn gen_texcoord_casos() {
        let ident: [f32; 16] = [
            1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 0.0, 0.0, 1.0,
        ];
        // Passthrough usa a UV do vértice (w=0 quando só há 2).
        assert_eq!(
            gen_texcoord(0, None, [0.0, 0.0, 0.0], &[0.25, 0.75], None, true),
            [0.25, 0.75, 0.0]
        );
        // Normal em espaço de câmera com world×view identidade.
        assert_eq!(
            gen_texcoord(
                1,
                Some([0.0, 0.0, -1.0]),
                [0.0, 0.0, 5.0],
                &[],
                Some(&ident),
                true
            ),
            [0.0, 0.0, -1.0]
        );
        // Posição em espaço de câmera.
        assert_eq!(
            gen_texcoord(2, None, [1.0, 2.0, 3.0], &[], Some(&ident), true),
            [1.0, 2.0, 3.0]
        );
        // Reflexão: normal (0,0,-1), vértice a z=5 → (0,0,-1).
        assert_eq!(
            gen_texcoord(
                3,
                Some([0.0, 0.0, -1.0]),
                [0.0, 0.0, 5.0],
                &[],
                Some(&ident),
                true
            ),
            [0.0, 0.0, -1.0]
        );
        // Spheremap: normal (0,0,1) → centro da esfera.
        assert_eq!(
            gen_texcoord(
                4,
                Some([0.0, 0.0, 1.0]),
                [0.0, 0.0, 5.0],
                &[],
                Some(&ident),
                true
            ),
            [0.5, 0.5, 0.0]
        );
        // Sem world_view, o modo normal cai para passthrough.
        assert_eq!(
            gen_texcoord(
                1,
                Some([0.0, 0.0, -1.0]),
                [0.0, 0.0, 5.0],
                &[0.1, 0.2],
                None,
                true
            ),
            [0.1, 0.2, 0.0]
        );
    }

    /// Cubo 1×1 por face com cores distintas + quad FVF 0x152 com
    /// `D3DTSS_TCI_CAMERASPACEREFLECTIONVECTOR`: o centro do quad tem
    /// normal (0,0,-1) e está a z=5 em espaço de câmera, então o vetor
    /// de reflexão é (0,0,-1) → face NEGATIVE_Z (ciano). Valida o
    /// caminho cubo de ponta a ponta: imagem CUBE_COMPATIBLE, upload
    /// por face (layer), VS com UV vec3, FS `cube_fs`.
    #[test]
    fn draw_cubo_com_vetor_reflexao_amostra_face_negativa_z() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();
        let tex = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::A8R8G8B8,
                extent: Extent2D {
                    width: 1,
                    height: 1,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::Sampled,
                faces: 6,
                depth: 1,
            })
            .unwrap();
        // Cores por face (BGRA na memória): +X vermelho, -X verde, +Y
        // azul, -Y amarelo, +Z magenta, -Z ciano.
        let face_colors: [[u8; 4]; 6] = [
            [0x00, 0x00, 0xFF, 0xFF],
            [0x00, 0xFF, 0x00, 0xFF],
            [0xFF, 0x00, 0x00, 0xFF],
            [0x00, 0xFF, 0xFF, 0xFF],
            [0xFF, 0x00, 0xFF, 0xFF],
            [0xFF, 0xFF, 0x00, 0xFF],
        ];
        for (face, color) in face_colors.iter().enumerate() {
            gpu.submit(GpuCommand::UpdateTexture {
                texture: tex,
                mip: 0,
                offset: (0, 0),
                extent: Extent2D {
                    width: 1,
                    height: 1,
                },
                data: color.to_vec(),
                row_pitch: 4,
                layer: face as u32,
                offset_z: 0,
                extent_depth: 1,
            })
            .unwrap();
        }
        // Quad 0x152 (XYZ+NORMAL+DIFFUSE+TEX1, stride 36) em NDC
        // (matriz identidade): x,y ∈ [-0.5, 0.5], z=5; normal
        // (0,0,-1); difusa branca opaca; UV (0,0) — ignorada pelo TCI.
        const FVF_152_STRIDE: u32 = 36;
        let vb = gpu
            .create_buffer(BufferDesc {
                size: 4 * FVF_152_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y) in [(-0.5f32, -0.5f32), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes()); // z
            data.extend_from_slice(&0.0f32.to_le_bytes()); // nx
            data.extend_from_slice(&0.0f32.to_le_bytes()); // ny
            data.extend_from_slice(&(-1.0f32).to_le_bytes()); // nz
            data.extend_from_slice(&0xffff_ffffu32.to_le_bytes()); // difusa
            data.extend_from_slice(&0.0f32.to_le_bytes()); // u
            data.extend_from_slice(&0.0f32.to_le_bytes()); // v
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: Some(tex),
            vertex_count: 4,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleFan,
            fvf: FVF_XYZ_NORMAL_DIFFUSE_TEX1,
            stride: FVF_152_STRIDE,
            transform: Some([
                1.0, 0.0, 0.0, 0.0, //
                0.0, 1.0, 0.0, 0.0, //
                0.0, 0.0, 1.0, 0.0, //
                0.0, 0.0, 0.0, 1.0,
            ]),
            world_view: Some([
                1.0, 0.0, 0.0, 0.0, //
                0.0, 1.0, 0.0, 0.0, //
                0.0, 0.0, 1.0, 0.0, //
                0.0, 0.0, 0.0, 1.0,
            ]),
            texcoord_index: 0x0003_0000, // CAMERASPACEREFLECTIONVECTOR | 0
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let w = 320usize;
        let i = (100 * w + 160) * 4;
        let (b, g, r, a) = (px[i], px[i + 1], px[i + 2], px[i + 3]);
        // Tolerância de filtro: a direção cai no centro da face −Z, mas a
        // derivada implícita mistura texels vizinhos (visto 253,254,2).
        assert!(
            b >= 247 && g >= 247 && r <= 8 && a == 255,
            "centro do quad deveria ser ciano (face NEGATIVE_Z), saiu BGRA=({b},{g},{r},{a})"
        );
    }

    /// Cubo + SPHEREMAP (revisão cube/volume, M1): quad 0x152 com
    /// normal (-1, 0, 0) → SPHEREMAP (u, v) = (0, 0.5) e w = 0 — a
    /// direção (0, 0.5, 0) é o centro exato da face POSITIVE_Y, então
    /// o pixel tem de ser azul puro (sem mistura de faces vizinhas:
    /// o filtro linear do llvmpipe mistura a face vizinha perto da
    /// borda, por isso a direção é o centro da face). Antes do fix o
    /// `tex_dim()` era 2 com SPHEREMAP e o atributo UV `vec3` lia o
    /// `z` do `x` do vértice seguinte: no pixel (296, 185) o `z`
    /// lixo é ±0.87 (o quad é grande, x ∈ [-0.9, 0.9]), dominante
    /// sobre 0.5, e o pixel saía magenta/ciano (face ±Z). O pixel
    /// (296, 185) é o ponto de entrada (0.85, -0.85) do quad — longe
    /// do centro (onde o `z` lixo se cancela) para discriminar o bug.
    #[test]
    fn draw_cubo_spheremap_amostra_face_positiva_y() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();
        let tex = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::A8R8G8B8,
                extent: Extent2D {
                    width: 1,
                    height: 1,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::Sampled,
                faces: 6,
                depth: 1,
            })
            .unwrap();
        // Cores por face (BGRA na memória): +X vermelho, -X verde, +Y
        // azul, -Y amarelo, +Z magenta, -Z ciano.
        let face_colors: [[u8; 4]; 6] = [
            [0x00, 0x00, 0xFF, 0xFF],
            [0x00, 0xFF, 0x00, 0xFF],
            [0xFF, 0x00, 0x00, 0xFF],
            [0x00, 0xFF, 0xFF, 0xFF],
            [0xFF, 0x00, 0xFF, 0xFF],
            [0xFF, 0xFF, 0x00, 0xFF],
        ];
        for (face, color) in face_colors.iter().enumerate() {
            gpu.submit(GpuCommand::UpdateTexture {
                texture: tex,
                mip: 0,
                offset: (0, 0),
                extent: Extent2D {
                    width: 1,
                    height: 1,
                },
                data: color.to_vec(),
                row_pitch: 4,
                layer: face as u32,
                offset_z: 0,
                extent_depth: 1,
            })
            .unwrap();
        }
        // Quad 0x152 (XYZ+NORMAL+DIFFUSE+TEX1, stride 36) em NDC
        // (matriz identidade): x,y ∈ [-0.9, 0.9], z=5; normal
        // (-1, 0, 0); difusa branca opaca; UV (0,0) — ignorada pelo
        // TCI. O quad é grande de propósito: o `z` lixo do bug (o `x`
        // do vértice seguinte, até 0.9) precisa dominar o 0.5 da
        // direção correta.
        const FVF_152_STRIDE: u32 = 36;
        let vb = gpu
            .create_buffer(BufferDesc {
                size: 4 * FVF_152_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y) in [(-0.9f32, -0.9f32), (0.9, -0.9), (0.9, 0.9), (-0.9, 0.9)] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes()); // z
            data.extend_from_slice(&(-1.0f32).to_le_bytes()); // nx
            data.extend_from_slice(&0.0f32.to_le_bytes()); // ny
            data.extend_from_slice(&0.0f32.to_le_bytes()); // nz
            data.extend_from_slice(&0xffff_ffffu32.to_le_bytes()); // difusa
            data.extend_from_slice(&0.0f32.to_le_bytes()); // u
            data.extend_from_slice(&0.0f32.to_le_bytes()); // v
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: Some(tex),
            vertex_count: 4,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleFan,
            fvf: FVF_XYZ_NORMAL_DIFFUSE_TEX1,
            stride: FVF_152_STRIDE,
            transform: Some([
                1.0, 0.0, 0.0, 0.0, //
                0.0, 1.0, 0.0, 0.0, //
                0.0, 0.0, 1.0, 0.0, //
                0.0, 0.0, 0.0, 1.0,
            ]),
            world_view: Some([
                1.0, 0.0, 0.0, 0.0, //
                0.0, 1.0, 0.0, 0.0, //
                0.0, 0.0, 1.0, 0.0, //
                0.0, 0.0, 0.0, 1.0,
            ]),
            texcoord_index: 0x0004_0000, // SPHEREMAP | 0
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let w = 320usize;
        // Ponto de entrada (0.85, -0.85) → pixel (296, 185).
        let i = (185 * w + 296) * 4;
        let (b, g, r, a) = (px[i], px[i + 1], px[i + 2], px[i + 3]);
        assert_eq!(
            (b, g, r, a),
            (255, 0, 0, 255),
            "pixel (296,185) do quad SPHEREMAP deveria ser azul (face POSITIVE_Y), saiu BGRA=({b},{g},{r},{a})"
        );
    }

    /// Volume 1×1×4 com fatias de cores distintas + quad FVF 0x10102
    /// (XYZ+TEX1+TEXCOORDSIZE3, stride 24) com texcoord (0.5, 0.5,
    /// 0.625) — o centro do texel da fatia 2 (azul). Valida o caminho
    /// volume de ponta a ponta: imagem TYPE_3D, upload multi-fatia,
    /// VS com UV vec3, FS `volume_fs`.
    #[test]
    fn draw_volume_com_texcoord_3d_amostra_fatia() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();
        let tex = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::A8R8G8B8,
                extent: Extent2D {
                    width: 1,
                    height: 1,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::Sampled,
                faces: 1,
                depth: 4,
            })
            .unwrap();
        // Fatias (BGRA): 0 vermelho, 1 verde, 2 azul, 3 branco.
        let vol_data: Vec<u8> = vec![
            0x00, 0x00, 0xFF, 0xFF, //
            0x00, 0xFF, 0x00, 0xFF, //
            0xFF, 0x00, 0x00, 0xFF, //
            0xFF, 0xFF, 0xFF, 0xFF, //
        ];
        gpu.submit(GpuCommand::UpdateTexture {
            texture: tex,
            mip: 0,
            offset: (0, 0),
            extent: Extent2D {
                width: 1,
                height: 1,
            },
            data: vol_data,
            row_pitch: 4,
            layer: 0,
            offset_z: 0,
            extent_depth: 4,
        })
        .unwrap();
        // Quad 0x10102 (XYZ+TEX1+TEXCOORDSIZE3, stride 24) em NDC
        // (matriz identidade): x,y ∈ [-0.5, 0.5], z=0; texcoord
        // (0.5, 0.5, 0.625) — centro do texel da fatia 2.
        const FVF_102_SIZE3_STRIDE: u32 = 24;
        let vb = gpu
            .create_buffer(BufferDesc {
                size: 4 * FVF_102_SIZE3_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y) in [(-0.5f32, -0.5f32), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes()); // z (0 = near plane exato, clipado no Turnip)
            data.extend_from_slice(&0.5f32.to_le_bytes()); // u
            data.extend_from_slice(&0.5f32.to_le_bytes()); // v
            data.extend_from_slice(&0.625f32.to_le_bytes()); // w
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: Some(tex),
            vertex_count: 4,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleFan,
            fvf: FVF_XYZ_TEX1 | 0x0001_0000, // TEXCOORDSIZE3(0)
            stride: FVF_102_SIZE3_STRIDE,
            transform: Some([
                1.0, 0.0, 0.0, 0.0, //
                0.0, 1.0, 0.0, 0.0, //
                0.0, 0.0, 1.0, 0.0, //
                0.0, 0.0, 0.0, 1.0,
            ]),
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let w = 320usize;
        let i = (100 * w + 160) * 4;
        let (b, g, r, a) = (px[i], px[i + 1], px[i + 2], px[i + 3]);
        assert_eq!(
            (b, g, r, a),
            (255, 0, 0, 255),
            "centro do quad deveria ser azul (fatia 2 do volume), saiu BGRA=({b},{g},{r},{a})"
        );
    }

    /// Regressão (memleak): a arena de scratch aposentada no meio de um
    /// frame é destruída no início do frame seguinte — não acumulada até
    /// o `Drop`. Sem o dreno, cada refil de 64 MB da arena vazava um
    /// buffer de 64 MB até o fim do processo (Antz: fim de corrida,
    /// ~45 MB/s, OOM em ~130 s — 48 fatias de 64 MB no memfd do
    /// lavapipe aos 600M de instruções).
    #[test]
    fn retired_scratch_e_drenado_no_proximo_frame() {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();

        // Força 1 aposentadoria: a arena nasce com 128 MB (70 MB →
        // next_power_of_two de max(70 MB, 64 MB)); o 2º alloc de 70 MB
        // não cabe no resto (70+70 > 128) e aposenta a arena.
        let mb = 1024 * 1024u64;
        let (_b1, _m1, _o1) = gpu.scratch_alloc(70 * mb).unwrap();
        assert!(
            gpu.retired_scratch.is_empty(),
            "nada aposentado antes do refil"
        );
        let (_b2, _m2, _o2) = gpu.scratch_alloc(70 * mb).unwrap();
        assert_eq!(
            gpu.retired_scratch.len(),
            1,
            "o refil deveria aposentar 1 arena"
        );
        assert_eq!(gpu.retired_scratch[0].size, 128 * mb);

        // O próximo frame drena: a aposentadoria some.
        gpu.record_and_submit_frame(
            PassSegment {
                target: None,
                clear: None,
                depth_clear: None,
                stencil_clear: None,
                clear_rects: Vec::new(),
                draws: Vec::new(),
            },
            Some(ClearColor {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            }),
            Some(1.0),
            0,
            true,
        )
        .unwrap();
        assert!(
            gpu.retired_scratch.is_empty(),
            "retired_scratch deveria estar vazio após o frame"
        );

        // A arena corrente continua utilizável depois do dreno.
        let (_b3, _m3, _o3) = gpu.scratch_alloc(1024).unwrap();
    }

    #[test]
    fn free_list_split_align_coalesce() {
        let mut a = FreeListAllocator::new(1024);
        assert_eq!(a.capacity(), 1024);
        assert_eq!(a.free_bytes(), 1024);
        let x = a.alloc(100, 16).unwrap();
        assert_eq!(x % 16, 0);
        let y = a.alloc(50, 256).unwrap();
        assert_eq!(y % 256, 0);
        assert!(y >= x + 100);
        // Split: o resto continua alocável (first-fit cai no buraco de
        // alinhamento entre x e y, que o split preservou como bloco livre).
        let z = a.alloc(10, 1).unwrap();
        assert!(
            z >= x + 100 && z < y,
            "z no buraco de alinhamento: z={z} x={x} y={y}"
        );
        assert!(a.free(z));
        // Coalesce: liberar x+y vizinhos funde num bloco só.
        assert!(a.free(x));
        assert!(a.free(y));
        let big = a.alloc(200, 16).unwrap();
        assert_eq!(big, x, "coalescência deveria fundir x+y (e a cabeça)");
        // Free inválido/duplo não corrompe.
        assert!(!a.free(9999));
        assert!(a.free(big));
        assert!(!a.free(big));
        // Falha quando não cabe; alinhamento não-potência-de-2 recusado.
        assert!(a.alloc(2048, 16).is_none());
        assert!(a.alloc(16, 3).is_none());
        assert!(a.alloc(0, 16).is_none());
        assert_eq!(a.free_bytes(), 1024);
    }

    fn headless_gpu() -> Option<VulkanGpu> {
        if std::env::var("EMU_TEST_VULKAN").is_err() {
            return None;
        }
        let mut gpu = VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: 320,
            height: 200,
            driver_path: None,
            pipeline_cache_path: None,
        })
        .unwrap();
        gpu.init().unwrap();
        Some(gpu)
    }

    /// Anel de staging: N uploads reusam UM buffer (1 `vkAllocateMemory`),
    /// a cadeia mip de uma textura nova sobe em 1 submit, e amostrar com
    /// minificação (nível > 0) devolve a cor gerada — não o branco do clear.
    #[test]
    fn anel_reusa_sem_realocar_e_mip_gerado_amostra_cor() {
        let Some(mut gpu) = headless_gpu() else {
            return;
        };
        let solid = |w: u32, h: u32, bgra: [u8; 4]| -> Vec<u8> {
            let mut v = Vec::with_capacity((w * h * 4) as usize);
            for _ in 0..(w * h) {
                v.extend_from_slice(&bgra);
            }
            v
        };
        let submits0 = gpu.staging_submits;
        let tex = gpu
            .create_texture(TextureDesc {
                format: emu_api::gpu::TextureFormat::A8R8G8B8,
                extent: Extent2D {
                    width: 64,
                    height: 64,
                },
                levels: 1,
                usage: emu_api::gpu::TextureUsage::Sampled,
                faces: 1,
                depth: 1,
            })
            .unwrap();
        gpu.submit(GpuCommand::UpdateTexture {
            texture: tex,
            mip: 0,
            offset: (0, 0),
            extent: Extent2D {
                width: 64,
                height: 64,
            },
            data: solid(64, 64, [0, 0, 255, 255]), // vermelho BGRA
            row_pitch: 256,
            layer: 0,
            offset_z: 0,
            extent_depth: 1,
        })
        .unwrap();
        assert_eq!(gpu.staging_ring_allocs, 1, "anel criado uma vez");
        assert_eq!(
            gpu.staging_submits - submits0,
            1,
            "cadeia mip inteira (64²→1) num submit só"
        );
        assert_eq!(gpu.textures[&tex].levels, 7);
        // Mais uploads: sem realocar o anel.
        for _ in 0..16 {
            let t = gpu
                .create_texture(TextureDesc {
                    format: emu_api::gpu::TextureFormat::A8R8G8B8,
                    extent: Extent2D {
                        width: 32,
                        height: 32,
                    },
                    levels: 1,
                    usage: emu_api::gpu::TextureUsage::Sampled,
                    faces: 1,
                    depth: 1,
                })
                .unwrap();
            gpu.submit(GpuCommand::UpdateTexture {
                texture: t,
                mip: 0,
                offset: (0, 0),
                extent: Extent2D {
                    width: 32,
                    height: 32,
                },
                data: solid(32, 32, [0, 255, 0, 255]),
                row_pitch: 128,
                layer: 0,
                offset_z: 0,
                extent_depth: 1,
            })
            .unwrap();
            gpu.destroy(t).unwrap();
        }
        assert_eq!(gpu.staging_ring_allocs, 1, "N uploads sem realocar o anel");
        assert!(gpu.staging_uploads_via_ring >= 17);
        assert_eq!(
            gpu.descriptor_pools.len(),
            1,
            "sets liberados no destroy reusam o pool"
        );

        // Triângulo minúsculo UV 0..1 sobre a textura 64² vermelha:
        // minificação ~3x => LOD>0 amostrando a cadeia gerada.
        let vb = gpu
            .create_buffer(BufferDesc {
                size: 3 * FVF_144_STRIDE as u64,
                usage: BufferUsage::Vertex,
                dynamic: false,
            })
            .unwrap();
        let mut data = Vec::new();
        for (x, y, u, v) in [
            (150.0f32, 95.0f32, 0.0f32, 0.0f32),
            (170.0, 95.0, 1.0, 0.0),
            (160.0, 105.0, 0.5, 1.0),
        ] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&0.5f32.to_le_bytes());
            data.extend_from_slice(&1.0f32.to_le_bytes());
            data.extend_from_slice(&0xffff_ffffu32.to_le_bytes());
            data.extend_from_slice(&u.to_le_bytes());
            data.extend_from_slice(&v.to_le_bytes());
        }
        gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        })
        .unwrap();
        gpu.submit(GpuCommand::Draw {
            vertex_buffer: vb,
            index_buffer: None,
            texture: Some(tex),
            vertex_count: 3,
            first_vertex: 0,
            first_index: 0,
            vertex_offset: 0,
            index_format: 0,
            primitive: Primitive::TriangleList,
            fvf: FVF_XYZRHW_DIFFUSE_TEX1,
            stride: FVF_144_STRIDE,
            transform: None,
            world_view: None,
            texcoord_index: 0,
            local_viewer: true,
            sampler_state: SAMPLER_STATE_DEFAULT,
            depth_state: DEPTH_STATE_DEFAULT,
            stage0_state: STAGE0_STATE_DEFAULT,
            alpha_test_state: 0,
            texture_factor: 0xffff_ffff,
            texture_transform: None,
            viewport: None,
        })
        .unwrap();
        gpu.submit(GpuCommand::Present).unwrap();
        let px = gpu.readback().unwrap();
        let i = (98 * 320 + 160) * 4;
        let (b, g, r) = (px[i], px[i + 1], px[i + 2]);
        assert!(
            r > 200 && g < 80 && b < 80,
            "minificado (mip>0) deveria ser o vermelho da cadeia gerada, saiu BGR=({b},{g},{r})"
        );
    }
}
